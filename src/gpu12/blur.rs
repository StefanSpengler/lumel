//! Motion blur on Direct3D 12 (the method and the CPU's same steps:
//! `render::blur`, `blur_apply`). After depth of field, before bloom and the
//! tone map, with `blur.hlsl`'s shaders and [`BlurConstants`] (b11):
//!
//! 0. When something moved in the world: the objects' motion drawn over the
//!    light's depth (`vs_scene_motion` with the frame before's placements and
//!    posed vertices, `ps_blur_object`, nothing written to the depth), into
//!    a two-number picture cleared to zero. Cutouts are left out.
//! 1. Velocity (RGBA16F, half vector and linear depth), 2. tiles across,
//!    down and around (two numbers each), 3. the gather into a picture of its
//!    own, then copied back into the light.
//!
//! A frame with a still camera and nothing moved draws none of it. The
//! targets are the window's size, made the first time a camera has motion
//! blur and again at a new window size; every pane uses them from its corner.
//! The frame before's placements are tracked while any pane has motion blur
//! and read by object number (t101), so the card's culling still picks the
//! instances of a big world.

use super::frame::PaneInstances;
use super::outputs::{BEFORE_SLOT, MOTION_B};
use super::pipelines::{build, Blend, Depth, Desc, Pso, LIGHT_FORMAT, PAIR_FORMAT};
use super::targets::{color, Target};
use super::usage::passes::Target as Role;
use super::usage::Use;
use super::D3d12Renderer;
use crate::camera::Camera;
use crate::gpu::constants::flat;
use crate::gpu::pipeline::{element, object_element, UV_SLOT};
use crate::render::blur::{Plan, Source, TILE};
use crate::render::blur_apply::tile_count;
use crate::sys::d3d11 as d11;
use crate::sys::d3d12::*;

/// The constant buffer slot of [`BlurConstants`].
pub(crate) const SLOT: u32 = 11;

/// `cbuffer Blur` in `blur.hlsl`, byte for byte.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct BlurConstants {
    reproject: [f32; 16],
    reproject_sky: [f32; 16],
    origin: [f32; 2],
    size: [f32; 2],
    tile_count: [f32; 2],
    pad: [f32; 2],
    scale: f32,
    radius: f32,
    samples: f32,
    reach: f32,
    near: f32,
    far: f32,
    has_camera: f32,
    source: f32,
    has_objects: f32,
    pad2: [f32; 3],
}

impl BlurConstants {
    pub(crate) fn new(plan: &Plan, [x, y, w, h]: [u32; 4]) -> Self {
        let (tw, th) = tile_count((w as usize, h as usize));
        let [scene, sky] = plan.reproject.as_ref().map(|[a, b]| [flat(a), flat(b)]).unwrap_or_default();
        BlurConstants {
            reproject: scene,
            reproject_sky: sky,
            origin: [x as f32, y as f32],
            size: [w as f32, h as f32],
            tile_count: [tw as f32, th as f32],
            pad: [0.0; 2],
            scale: plan.scale,
            radius: plan.radius,
            samples: plan.samples as f32,
            reach: plan.reach as f32,
            near: plan.near,
            far: plan.far,
            has_camera: plan.reproject.is_some() as u32 as f32,
            source: plan.source as u32 as f32,
            has_objects: plan.objects as u32 as f32,
            pad2: [0.0; 3],
        }
    }
}

/// The window-sized targets: the objects' motion, the velocity, the tiles across, the tiles, the
/// tile vectors around them, and the gather's picture.
pub struct BlurTargets {
    size: (u32, u32),
    made: [Target; 6],
}

/// Motion blur's state: the targets, the objects' pipeline and each pane's camera the frame before.
#[derive(Default)]
pub struct State {
    targets: Option<BlurTargets>,
    objects: Option<PipelineState>,
    eyes: Vec<Option<Camera>>,
    /// A view onto the ring's copy of every object's placement the frame before (t101), written again each frame.
    rows: Option<CpuHandle>,
}

/// The scene's inputs and each vertex's place the frame before (what `vs_blur_object` reads; the
/// placement then comes from the object's number).
fn objects_input() -> [d11::InputElementDesc; 5] {
    let f3 = d11::FORMAT_R32G32B32_FLOAT;
    [
        element(b"POSITION\0", 0, f3, 0, 0),
        element(b"NORMAL\0", 0, f3, 0, 12),
        element(b"TEXCOORD\0", 0, d11::FORMAT_R32G32_FLOAT, UV_SLOT, 0),
        object_element(),
        element(b"BEFOREPOS\0", 0, f3, BEFORE_SLOT, 0),
    ]
}

impl D3d12Renderer {
    /// Pane `index`'s plan for this frame of `camera` (without jitter) on a `size` pane, `None` without motion blur
    /// to draw; remembers the camera for the next frame.
    pub(super) fn blur_plan(&mut self, index: usize, camera: &Camera, size: (usize, usize)) -> Option<Plan> {
        let eyes = &mut self.blur.eyes;
        if eyes.len() <= index {
            eyes.resize(index + 1, None);
        }
        let on = camera.film.blur.shutter > 0.0;
        let then = std::mem::replace(&mut eyes[index], on.then_some(*camera));
        on.then(|| Plan::of(camera, then.as_ref(), self.outputs.motion.moved(), size)).flatten()
    }

    fn blur_targets(&mut self) -> Result<(), String> {
        let window = (self.width() as u32, self.height() as u32);
        if self.blur.targets.as_ref().is_some_and(|t| t.size == window) {
            return Ok(());
        }
        if let Some(old) = self.blur.targets.take() {
            for t in old.made {
                self.descriptors.rtvs.give(t.draw);
                self.descriptors.views.give(t.read);
                self.states.remove(t.id, &mut self.frames);
            }
        }
        let tiles = tile_count((window.0 as usize, window.1 as usize));
        let (tiles, wide) = ((tiles.0 as u32, tiles.1 as u32), (window.0.div_ceil(TILE as u32), window.1));
        let (device, s, d) = (&self.device, &mut self.states, &mut self.descriptors);
        let made = [
            color(device, s, d, window, (PAIR_FORMAT, 0))?,
            color(device, s, d, window, (LIGHT_FORMAT, 0))?,
            color(device, s, d, wide, (PAIR_FORMAT, 0))?,
            color(device, s, d, tiles, (PAIR_FORMAT, 0))?,
            color(device, s, d, tiles, (PAIR_FORMAT, 0))?,
            color(device, s, d, window, (LIGHT_FORMAT, 0))?,
        ];
        self.blur.targets = Some(BlurTargets { size: window, made });
        Ok(())
    }

    /// Step 0: what moved in the world, over `area`, drawn against the light's depth.
    pub(super) fn blur_objects(
        &mut self,
        instances: &PaneInstances,
        plan: &Plan,
        area: [u32; 4],
    ) -> Result<(), String> {
        self.blur_targets()?;
        if self.blur.objects.is_none() {
            let input = objects_input();
            let desc = Desc {
                vs: "vs_blur_object",
                ps: Some("ps_blur_object"),
                input: &input,
                cull: d11::CULL_BACK,
                depth: Depth::Visible,
                blend: Blend::None,
                targets: &[PAIR_FORMAT],
            };
            self.blur.objects = Some(build(&self.device, &self.pipes.root, &desc)?);
        }
        let objects = self.blur.targets.as_ref().expect("made above").made[0].id;
        let draw = self.blur.targets.as_ref().expect("made above").made[0].draw;
        let was = self.ring.constants(&self.device, &mut self.frames, &flat(&plan.was))?;
        // Every object's placement the frame before, found by object number: the card's culling may
        // pick the instances in any order.
        let bytes = self.outputs.motion.before_rows();
        let (count, empty) = (bytes.len() / 16, [0u8; 48]);
        let w = self.ring.write(&self.device, &mut self.frames, if bytes.is_empty() { &empty } else { bytes }, 16)?;
        let view = match self.blur.rows {
            Some(v) => v,
            None => *self.blur.rows.insert(self.descriptors.views.take()?),
        };
        let desc = SrvDesc::buffer(d11::FORMAT_R32G32B32A32_FLOAT, w.offset / 16, count.max(3) as u32);
        self.device.shader_view(Some(self.ring.buffer()), &desc, view);
        self.binds.changed();
        self.binds.srv(&self.descriptors, 101, Some(view));
        self.declare(&[(Role::Depth, Use::DepthRead)], false, false);
        self.states.need(&self.frames.list, &[(objects, Use::ColorTarget)]);
        let depth = self.targets().depth_read_only;
        let list = &self.frames.list;
        list.render_targets(&[draw], Some(depth));
        list.clear_target(draw, [0.0; 4]);
        list.viewport(area[0], area[1], area[2], area[3]);
        list.graphics_constants(MOTION_B, was);
        self.flush()?;
        self.frames.list.pipeline(self.blur.objects.as_ref().expect("made above"));
        let (frame, continued) = (self.meshes.frame, self.outputs.motion.continued());
        for i in 0..self.instances.scene.len() {
            let b = self.instances.scene[i];
            if b.cutout {
                continue;
            }
            let m = self.meshes.meshes[b.mesh].as_ref().expect("only meshes with triangles are batched");
            let then = if continued { m.before(frame) } else { &m.vertices };
            let then = VertexBufferView {
                location: then.address,
                size: then.bytes as u32,
                stride: super::meshes::VERTEX_STRIDE,
            };
            self.frames.list.vertex_buffers(BEFORE_SLOT, &[then]);
            self.draw_batch(instances, &b);
        }
        self.binds.srv(&self.descriptors, 101, None);
        Ok(())
    }

    /// Steps 1 to 3 over `area` for `plan`: the velocity, the tiles, the gather, and the picture back into the light.
    pub(super) fn blur(&mut self, plan: &Plan, area: [u32; 4]) -> Result<(), String> {
        self.blur_targets()?;
        let [x, y, w, h] = area;
        let constants = self.ring.constants(&self.device, &mut self.frames, &BlurConstants::new(plan, area))?;
        let (tw, th) = tile_count((w as usize, h as usize));
        let (tw, th) = (tw as u32, th as u32);
        let m = &self.blur.targets.as_ref().expect("made above").made;
        let [objects, vel, across, tiles, near, out] = [0, 1, 2, 3, 4, 5].map(|i| (m[i].id, m[i].draw, m[i].read));
        let t = self.targets();
        let (light, depth) = ((t.light.id, t.light.draw, t.light.read), t.depth.read);
        // 1. Velocity: the depth (t2) and the objects' motion (t3).
        self.declare(&[(Role::Light, Use::ShaderRead), (Role::Depth, Use::DepthRead)], false, false);
        self.states.need(&self.frames.list, &[(objects.0, Use::ShaderRead), (vel.0, Use::ColorTarget)]);
        self.frames.list.graphics_constants(SLOT, constants);
        self.binds.srv(&self.descriptors, 2, Some(depth));
        self.binds.srv(&self.descriptors, 3, Some(objects.2));
        self.blur_pass(Pso::BlurVelocity, vel.1, [0, 0, w, h])?;
        // 2. Tiles: across (t3 the velocity), down, then around.
        self.states.need(&self.frames.list, &[(vel.0, Use::ShaderRead), (across.0, Use::ColorTarget)]);
        self.binds.srv(&self.descriptors, 3, Some(vel.2));
        self.blur_pass(Pso::BlurTilesX, across.1, [0, 0, tw, h])?;
        self.states.need(&self.frames.list, &[(across.0, Use::ShaderRead), (tiles.0, Use::ColorTarget)]);
        self.binds.srv(&self.descriptors, 3, Some(across.2));
        self.blur_pass(Pso::BlurTilesY, tiles.1, [0, 0, tw, th])?;
        self.states.need(&self.frames.list, &[(tiles.0, Use::ShaderRead), (near.0, Use::ColorTarget)]);
        self.binds.srv(&self.descriptors, 3, Some(tiles.2));
        self.blur_pass(Pso::BlurNear, near.1, [0, 0, tw, th])?;
        // 3. Gather: the light (t0), the velocity (t3) and the tile vectors (t4) into the picture of its own.
        self.states.need(&self.frames.list, &[(vel.0, Use::ShaderRead), (near.0, Use::ShaderRead)]);
        self.states.need(&self.frames.list, &[(out.0, Use::ColorTarget)]);
        self.binds.srv(&self.descriptors, 0, Some(light.2));
        self.binds.srv(&self.descriptors, 3, Some(vel.2));
        self.binds.srv(&self.descriptors, 4, Some(near.2));
        self.blur_pass(Pso::BlurGather, out.1, [0, 0, w, h])?;
        // Back into the light.
        self.binds.srv(&self.descriptors, 0, None);
        self.declare(&[(Role::Light, Use::ColorTarget), (Role::Depth, Use::DepthRead)], false, false);
        self.states.need(&self.frames.list, &[(out.0, Use::ShaderRead)]);
        self.binds.srv(&self.descriptors, 3, Some(out.2));
        self.blur_pass(Pso::BlurCopy, light.1, [x, y, w, h])?;
        for slot in [0, 2, 3, 4] {
            self.binds.srv(&self.descriptors, slot, None);
        }
        Ok(())
    }

    /// One screen-sized triangle of `pso` into `target` over `area`.
    fn blur_pass(&mut self, pso: Pso, target: CpuHandle, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.frames.list.render_targets(&[target], None);
        self.frames.list.viewport(x, y, w, h);
        self.flush()?;
        self.pso(pso)?;
        self.frames.list.draw(3, 1, 0, 0);
        Ok(())
    }

    /// Whether `source` draws the objects' motion.
    pub(super) fn blur_wants_objects(plan: &Plan) -> bool {
        plan.objects && plan.source != Source::Camera
    }
}
