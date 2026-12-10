//! Each pixel's normal, roughness and motion on Direct3D 12, as
//! `gpu::gbuffer` makes them on 11: when a view wants them (`normals`,
//! `roughness`, `motion`), the scene pass draws with `vs_scene_motion` /
//! `vs_textured_motion` and `ps_lit_gbuffer` / `ps_textured_gbuffer` into the
//! light, the normal picture (R10G10B10A2, t61) and the motion picture (RG16F,
//! t62) at once, and `ps_show_gbuffer` draws their numbers where the tone map
//! would go. The frame before is the shared CPU side's (`gbuffer::Motion`):
//! each object's placement then (a per-instance stream in slot 3, written
//! into the ring), each pane's camera then (b7), and each posed mesh's
//! vertices before its last pose (slot 4, `meshes.rs` keeps them while on).

use super::frame::PaneInstances;
use super::pipelines::{build, Blend, Depth, Desc, COLOR_FORMAT, LIGHT_FORMAT};
use super::targets::Target;
use super::usage::passes;
use super::usage::Use;
use super::D3d12Renderer;
use crate::gpu::constants::flat;
use crate::gpu::gbuffer::Motion;
use crate::gpu::pipeline::{element, object_element, UV_SLOT};
use crate::math::Mat4;
use crate::sys::d3d11::{self as d11, InputElementDesc};
use crate::sys::d3d12::*;

const NORMAL_FORMAT: u32 = d11::FORMAT_R10G10B10A2_UNORM;
const MOTION_FORMAT: u32 = d11::FORMAT_R16G16_FLOAT;
const NORMAL_SLOT: usize = 61;
pub(super) const MOTION_B: u32 = 7;
/// Vertex slots of the placements the frame before (three float4 rows) and of the vertices then.
pub(super) const BEFORE_SLOT: u32 = 3;
pub(super) const BEFORE_STRIDE: u32 = 48;

/// The scene's inputs and, per instance, its placement the frame before and each vertex's place then
/// (what `vs_scene_motion` reads).
pub(super) fn before_input() -> [InputElementDesc; 8] {
    let instance = |name: &'static [u8], index, slot, offset| InputElementDesc {
        input_slot_class: d11::INPUT_PER_INSTANCE,
        instance_data_step_rate: 1,
        ..element(name, index, d11::FORMAT_R32G32B32A32_FLOAT, slot, offset)
    };
    let f3 = d11::FORMAT_R32G32B32_FLOAT;
    [
        element(b"POSITION\0", 0, f3, 0, 0),
        element(b"NORMAL\0", 0, f3, 0, 12),
        element(b"TEXCOORD\0", 0, d11::FORMAT_R32G32_FLOAT, UV_SLOT, 0),
        object_element(),
        instance(b"BEFORE\0", 0, BEFORE_SLOT, 0),
        instance(b"BEFORE\0", 1, BEFORE_SLOT, 16),
        instance(b"BEFORE\0", 2, BEFORE_SLOT, 32),
        element(b"BEFOREPOS\0", 0, f3, BEFORE_SLOT + 1, 0),
    ]
}

#[derive(Default)]
pub struct Outputs {
    pub motion: Motion,
    /// The normal and motion pictures, and their size.
    pictures: Option<((u32, u32), Target, Target)>,
    /// Pipeline states: plain, textured, the views' colors.
    made: [Option<PipelineState>; 3],
}

impl D3d12Renderer {
    fn outputs_pso(&mut self, k: usize) -> Result<(), String> {
        if self.outputs.made[k].is_none() {
            let scene = before_input();
            let three = [LIGHT_FORMAT, NORMAL_FORMAT, MOTION_FORMAT];
            let d = |vs, ps| Desc {
                vs,
                ps: Some(ps),
                input: &scene,
                cull: d11::CULL_BACK,
                depth: Depth::Write,
                blend: Blend::None,
                targets: &three,
            };
            let desc = match k {
                0 => d("vs_scene_motion", "ps_lit_gbuffer"),
                1 => d("vs_textured_motion", "ps_textured_gbuffer"),
                _ => Desc {
                    vs: "vs_full",
                    ps: Some("ps_show_gbuffer"),
                    input: &[],
                    cull: d11::CULL_NONE,
                    depth: Depth::Off,
                    blend: Blend::None,
                    targets: &[COLOR_FORMAT],
                },
            };
            self.outputs.made[k] = Some(build(&self.device, &self.pipes.root, &desc)?);
        }
        self.frames.list.pipeline(self.outputs.made[k].as_ref().expect("made above"));
        Ok(())
    }

    /// The normal and motion pictures at the picture's size, made again when it changed.
    fn pictures(&mut self) -> Result<(Target, Target), String> {
        let size = (self.width() as u32, self.height() as u32);
        if !matches!(&self.outputs.pictures, Some((s, ..)) if *s == size) {
            if let Some((_, a, b)) = self.outputs.pictures.take() {
                for t in [a, b] {
                    self.descriptors.rtvs.give(t.draw);
                    self.descriptors.views.give(t.read);
                    self.states.remove(t.id, &mut self.frames);
                }
            }
            let mut made = Vec::with_capacity(2);
            for format in [NORMAL_FORMAT, MOTION_FORMAT] {
                let desc = ResourceDesc::texture(size.0, size.1, 1, 1, format, RESOURCE_ALLOW_RENDER_TARGET);
                let clear = ClearValue { format, color: [0.0; 4] };
                let r = self.device.resource(HEAP_DEFAULT, &desc, STATE_RENDER_TARGET, Some(&clear))?;
                let (draw, read) = (self.descriptors.rtvs.take()?, self.descriptors.views.take()?);
                self.device.render_view(&r, draw);
                self.device.shader_view(Some(&r), &SrvDesc::texture(format), read);
                made.push(Target { id: self.states.add(r, STATE_RENDER_TARGET), draw, read });
            }
            let motion = made.pop().expect("two made");
            let normal = made.pop().expect("two made");
            self.outputs.pictures = Some((size, normal, motion));
        }
        let (_, n, m) = self.outputs.pictures.as_ref().expect("made above");
        Ok((Target { ..*n }, Target { ..*m }))
    }

    /// The scene pass with its outputs over `area`, for pane `index` seen through `view_proj`
    /// (the depth was cleared by the pass before; the light is cleared here).
    pub(super) fn draw_outputs(
        &mut self,
        instances: &PaneInstances,
        (index, view_proj): (usize, Mat4),
        area: [u32; 4],
    ) -> Result<(), String> {
        let (normal, motion) = self.pictures()?;
        let before = self.outputs.motion.camera(index, view_proj);
        let camera = self.ring.constants(&self.device, &mut self.frames, &flat(&before))?;
        let bytes = self.outputs.motion.before_bytes(&self.instances.scene_objects);
        let w = self.ring.write(&self.device, &mut self.frames, bytes, 16)?;
        let placements = VertexBufferView { location: w.address, size: w.bytes.max(1) as u32, stride: BEFORE_STRIDE };
        self.declare(passes::LIT, true, false);
        self.states.need(&self.frames.list, &[(normal.id, Use::ColorTarget), (motion.id, Use::ColorTarget)]);
        let t = self.targets();
        let (light, depth) = (t.light.draw, t.depth.draw);
        let list = &self.frames.list;
        list.render_targets(&[light, normal.draw, motion.draw], Some(depth));
        list.clear_target(light, [0.0, 0.0, 0.0, 1.0]);
        list.clear_target(normal.draw, [0.0; 4]);
        list.clear_target(motion.draw, [0.0; 4]);
        list.viewport(area[0], area[1], area[2], area[3]);
        list.graphics_constants(MOTION_B, camera);
        self.flush()?;
        let (frame, continued) = (self.meshes.frame, self.outputs.motion.continued());
        let mut current = None;
        for i in 0..self.instances.scene.len() {
            let b = self.instances.scene[i];
            if current != Some(b.textured) {
                self.outputs_pso(b.textured as usize)?;
                current = Some(b.textured);
            }
            let m = self.meshes.meshes[b.mesh].as_ref().expect("only meshes with triangles are batched");
            let then = if continued { m.before(frame) } else { &m.vertices };
            let then = VertexBufferView {
                location: then.address,
                size: then.bytes as u32,
                stride: super::meshes::VERTEX_STRIDE,
            };
            self.frames.list.vertex_buffers(BEFORE_SLOT, &[placements, then]);
            self.draw_batch(instances, &b);
        }
        Ok(())
    }

    /// The outputs' numbers as colors over `area`, where the tone map would go.
    pub(super) fn show_outputs(&mut self, area: [u32; 4]) -> Result<(), String> {
        let Some((_, n, m)) = self.outputs.pictures.as_ref() else { return Ok(()) };
        let (normal, motion) = ((n.id, n.read), (m.id, m.read));
        let colors = (self.targets().colors.id, self.targets().colors.draw);
        let needs = [(normal.0, Use::ShaderRead), (motion.0, Use::ShaderRead), (colors.0, Use::ColorTarget)];
        self.states.need(&self.frames.list, &needs);
        let list = &self.frames.list;
        list.render_targets(&[colors.1], None);
        list.viewport(area[0], area[1], area[2], area[3]);
        self.binds.srv(&self.descriptors, NORMAL_SLOT, Some(normal.1));
        self.binds.srv(&self.descriptors, NORMAL_SLOT + 1, Some(motion.1));
        self.flush()?;
        self.outputs_pso(2)?;
        self.frames.list.draw(3, 1, 0, 0);
        self.binds.srv(&self.descriptors, NORMAL_SLOT, None);
        self.binds.srv(&self.descriptors, NORMAL_SLOT + 1, None);
        Ok(())
    }
}
