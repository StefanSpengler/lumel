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
use super::pipelines::{SRV_TABLE, UAV_TABLE};
use crate::sys::d3d11::FORMAT_R32G32B32A32_FLOAT;
use crate::sys::d3d12::*;

const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;
/// The volume's register for every shader, the segments' for `cs_fog_sum`, both passes' output.
const SLOT: usize = crate::gpu::fog::SLOT as usize;
const SEGMENTS: usize = SLOT + 1;
const OUT: usize = 7;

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
    /// `cs_fog_light` and `cs_fog_sum`.
    passes: Option<(PipelineState, PipelineState)>,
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
        root: &RootSignature,
        ((cols, rows, slices), whole): ((usize, usize, usize), usize),
        c: FogConstants,
    ) -> Result<(), String> {
        if self.passes.is_none() {
            let bytecode = crate::gpu::pipeline::bytecode;
            let light = device.compute_pipeline(root, bytecode("cs_fog_light"))?;
            self.passes = Some((light, device.compute_pipeline(root, bytecode("cs_fog_sum"))?));
        }
        // The whole picture's grid (every pane's fits): made again only when that changes.
        let texels = whole.max(cols * rows * (slices + 1));
        if self.held() != texels {
            self.release(frames, d);
            self.tables = Some((table(device, d, texels)?, table(device, d, texels)?, texels));
        }
        let (segments, volume, _) = self.tables.as_ref().expect("made above");
        let (light, sum) = self.passes.as_ref().expect("made above");
        let groups = ((cols as u32).div_ceil(8), (rows as u32).div_ceil(8));
        // The light pass: every slice's own light into the segments.
        binds.srv(d, SLOT, None);
        binds.srv(d, SEGMENTS, None);
        binds.uav(d, OUT, Some(segments.2));
        let (srv, uav) = binds.tables(device, d)?;
        let list = &frames.list;
        list.barriers(&[transition(&segments.0, READ, STATE_UNORDERED_ACCESS)]);
        list.pipeline(light);
        list.compute_constants(super::frame::FRAME_B, c.frame);
        if let Some(sun) = c.sun {
            list.compute_constants(super::frame::SUN_B, sun);
        }
        if let Some(spots) = c.spots {
            list.compute_constants(super::frame::SPOTS_B, spots);
        }
        list.compute_table(SRV_TABLE, srv);
        list.compute_table(UAV_TABLE, uav);
        list.dispatch(groups.0, groups.1, slices as u32);
        // The sum: each column front to back into the volume.
        list.barriers(&[
            transition(&segments.0, STATE_UNORDERED_ACCESS, READ),
            transition(&volume.0, READ, STATE_UNORDERED_ACCESS),
        ]);
        binds.srv(d, SEGMENTS, Some(segments.1));
        binds.uav(d, OUT, Some(volume.2));
        let (srv, uav) = binds.tables(device, d)?;
        let list = &frames.list;
        list.pipeline(sum);
        list.compute_table(SRV_TABLE, srv);
        list.compute_table(UAV_TABLE, uav);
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
