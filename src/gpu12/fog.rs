//! The fog's light volume on Direct3D 12, as `gpu::fog` has it on Direct3D
//! 11: the same two compute shaders on the same registers (the segments
//! written through u7 and read at t75, the volume written through u7 and
//! read at t74), built per pane after the sun's zones (drawn for it even
//! when the sun's shadow is traced: the volume reads the maps) and before
//! the lit pass. Its two buffers keep their own states: readable by every
//! shader, storage only while a pass writes them. They hold the whole
//! picture's grid: a resize or another quality makes them again, smaller
//! as well as bigger, and a frame whose fog needs no volume lets them go;
//! the old pair is retired until the card is done with it.

use super::descriptors::{Binds, Descriptors};
use super::frames::Frames;
use super::meshes::transition;
use super::pipelines::Pipelines;
use crate::sys::d3d12::*;
use crate::sys::dxgi::FORMAT_R32G32B32A32_FLOAT;

const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;
/// The volume's register for every shader, the segments' for `cs_fog_sum`, both passes' output.
const SLOT: usize = crate::gpu::fog::SLOT as usize;
const SEGMENTS: usize = crate::gpu::fog::SEGMENTS_SLOT as usize;
const OUT: usize = crate::gpu::fog::OUT_SLOT as usize;
/// `cs_fog_light`'s group (`FOG_GROUP_X`, `FOG_GROUP_Y`): columns side by
/// side, all but the two at the ends its own (they only feed the gather), and rows.
const LIGHT_GROUP: (u32, u32) = (32, 4);

/// A buffer of float4s: the resource, its shader view, its storage view.
struct Table(Resource, CpuHandle, CpuHandle);

fn table(device: &Device, d: &mut Descriptors, texels: usize) -> Result<Table, String> {
    let desc = ResourceDesc::buffer(texels as u64 * 16, RESOURCE_ALLOW_UNORDERED_ACCESS);
    let r = device.resource(HEAP_DEFAULT, &desc, READ, None)?;
    let (read, write) = (d.views.take()?, d.views.take()?);
    device.shader_view(Some(&r), &SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, 0, texels as u32), read);
    let uav = UavDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        dimension: UAV_BUFFER,
        count: texels as u32,
        ..UavDesc::default()
    };
    device.unordered_view(Some(&r), &uav, write);
    Ok(Table(r, read, write))
}

#[derive(Default)]
pub struct Fog {
    /// The segments, the volume, and how many texels each holds.
    tables: Option<(Table, Table, usize)>,
}

/// The sun's zones when the sun's shadow is traced and only the fog reads
/// them: the volume's columns are 8 to 16 pixels wide, so one zone out to
/// the fog's reach at no more than 1024 texels shadows it as well as the
/// scene's full set does (the cottage's shafts view: mean 1.07 levels off)
/// at a fraction of the drawing (its maps 0.44 ms to 0.18 on an RTX 3060 Ti).
/// Maps already `held` that are big enough take the zone as they are: see-through
/// objects coming and going would otherwise remake them every time.
pub fn shadow_zones(
    env: &crate::scene::Environment,
    camera: &crate::camera::Camera,
    aspect: f32,
    held: Option<usize>,
) -> crate::render::cascades::Zones {
    let env = crate::scene::Environment {
        shadow_distance: env.shadow_distance.min(env.fog.distance),
        shadow_cascades: 1,
        shadow_resolution: env.shadow_resolution.min(1024),
        ..*env
    };
    let mut zones = crate::render::cascades::Zones::plan(&env, camera, aspect);
    zones.size = held.filter(|&h| h >= zones.size).unwrap_or(zones.size);
    zones
}

/// The root constants the light pass reads: the frame's, the sun's zones', the spot tiles'.
pub struct FogConstants {
    pub frame: u64,
    pub sun: Option<u64>,
    pub spots: Option<u64>,
}

impl Fog {
    /// Builds a `cols` x `rows` x `slices` volume (every register the light
    /// pass reads is bound but the output) and binds it at t74 for every shader after.
    pub fn build(
        &mut self,
        device: &Device,
        (frames, d, binds): (&mut Frames, &mut Descriptors, &mut Binds),
        pipes: &mut Pipelines,
        ((cols, rows, slices), whole): ((usize, usize, usize), usize),
        c: FogConstants,
    ) -> Result<(), String> {
        // The whole picture's grid (every pane's fits): made again only when that changes.
        let texels = whole.max(cols * rows * (slices + 1));
        if self.held() != texels {
            self.release(frames, d);
            self.tables = Some((table(device, d, texels)?, table(device, d, texels)?, texels));
        }
        let (segments, volume, _) = self.tables.as_ref().expect("made above");
        let groups = ((cols as u32).div_ceil(8), (rows as u32).div_ceil(8));
        // The light pass: every slice's own share hidden and its light gathered over the
        // three columns around it in its row, into the segments.
        binds.srv(d, SLOT, None);
        binds.srv(d, SEGMENTS, None);
        binds.uav(d, OUT, Some(segments.2));
        let tables = binds.tables(device, d, frames)?;
        let list = &frames.list;
        list.barriers(&[transition(&segments.0, READ, STATE_UNORDERED_ACCESS)]);
        list.pipeline(pipes.compute(device, "cs_fog_light")?);
        list.compute_constants(super::frame::FRAME_B, c.frame);
        if let Some(sun) = c.sun {
            list.compute_constants(super::frame::SUN_B, sun);
        }
        if let Some(spots) = c.spots {
            list.compute_constants(super::frame::SPOTS_B, spots);
        }
        tables.compute(list);
        let (x, y) = LIGHT_GROUP;
        list.dispatch((cols as u32).div_ceil(x - 2), (rows as u32).div_ceil(y), slices as u32);
        // The sum: each column front to back into the volume.
        list.barriers(&[
            transition(&segments.0, STATE_UNORDERED_ACCESS, READ),
            transition(&volume.0, READ, STATE_UNORDERED_ACCESS),
        ]);
        binds.srv(d, SEGMENTS, Some(segments.1));
        binds.uav(d, OUT, Some(volume.2));
        let tables = binds.tables(device, d, frames)?;
        let list = &frames.list;
        list.pipeline(pipes.compute(device, "cs_fog_sum")?);
        tables.compute(list);
        list.dispatch(groups.0, groups.1, 1);
        list.barriers(&[transition(&volume.0, STATE_UNORDERED_ACCESS, READ)]);
        binds.srv(d, SEGMENTS, None);
        binds.uav(d, OUT, None);
        binds.srv(d, SLOT, Some(volume.1));
        Ok(())
    }

    /// How many texels each of the two buffers holds (0: none made).
    pub fn held(&self) -> usize {
        self.tables.as_ref().map_or(0, |t| t.2)
    }

    /// The volume's buffer, once made.
    pub fn volume(&self) -> Option<&Resource> {
        self.tables.as_ref().map(|t| &t.1 .0)
    }

    /// Hands the buffers to the retire list and their views back.
    pub fn release(&mut self, frames: &mut Frames, d: &mut Descriptors) {
        if let Some((a, b, _)) = self.tables.take() {
            for t in [a, b] {
                d.views.give(t.1);
                d.views.give(t.2);
                frames.retire(t.0 .0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::math::Vec3;
    use crate::scene::{Light, Scene};

    /// The demo in a thick, uneven, lit ground fog, with a shadowed spot and a point light.
    fn foggy_demo() -> Scene {
        let mut scene = crate::demo::World::Demo.build(None);
        scene.env.fog_density = 0.06;
        scene.env.fog.light = 2.0;
        scene.env.fog.falloff = 0.2;
        scene.env.fog.noise = 0.5;
        scene.env.fog.noise_size = 3.0;
        scene.env.fog.distance = 30.0;
        let spot = Light::spot(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, -0.2));
        scene.lights.push(Light { brightness: 40.0, range: 12.0, cone: [20.0, 30.0], shadows: true, ..spot });
        scene.lights.push(Light {
            brightness: 8.0,
            range: 6.0,
            volumetric: 3.0,
            ..Light::point(Vec3::new(-3.0, 1.5, 1.0))
        });
        scene
    }

    #[test]
    fn the_card_builds_the_same_light_volume_as_the_cpu() {
        // 96x54: 10 columns, inside one light group. 650x370: 65 columns by
        // 37 rows, three groups across (the last with 5 of its 30) and ten
        // down (the last with 1 of its 4), so every seam the gather crosses
        // between groups is compared.
        for (w, h) in [(96, 54), (650, 370)] {
            let settings = crate::render::RenderSettings { threads: 4, ..Default::default() };
            // A Direct3D 12 device on the card: kept apart from the Vulkan tests (the driver hangs).
            let _apart = crate::gpuvk::tests::apart(true);
            let mut gpu = super::super::D3d12Renderer::headless(w, h, settings, false).expect("a device");
            let mut cpu = crate::render::Renderer::with_settings(w, h, settings);
            let scene = foggy_demo();
            let camera = crate::demo::World::Demo.default_camera();
            cpu.render(&scene, &camera, 1.0);
            gpu.render(&scene, &camera, 1.0).unwrap();
            let v = cpu.fog_volume();
            assert!(!v.texels.is_empty(), "the CPU built a volume");
            let card = gpu.fog_texels(v.texels.len()).unwrap();
            assert_eq!(card.len(), v.texels.len(), "the card built as big a volume");
            let (mut worst, mut at) = (0.0f32, 0);
            for (i, (a, b)) in v.texels.iter().zip(&card).enumerate() {
                for k in 0..4 {
                    let d = (a[k] - b[k]).abs() / a[k].abs().max(0.05);
                    if d > worst {
                        (worst, at) = (d, i);
                    }
                }
            }
            println!("{w}x{h}: worst texel {worst}");
            // Measured: under 1% (exp and the shadow lookups' rounding).
            assert!(worst < 0.02, "{w}x{h}: texel {at} off by {worst}: cpu {:?} card {:?}", v.texels[at], card[at]);
        }
    }
}
