//! Each pixel's normal, roughness and motion on the card, beside the depth:
//! what later passes (ray traced reflections, ambient occlusion, a denoiser,
//! temporal anti-aliasing) start from. The lit pass writes them only when
//! something wants them (today the `normals`, `roughness` and `motion`
//! views, [`wanted`]), so a frame that doesn't pays nothing: it then draws
//! with `vs_scene_motion` / `vs_textured_motion` and `ps_lit_gbuffer` /
//! `ps_textured_gbuffer` into three targets at once:
//! - the light (RGBA16F, as always);
//! - normal and roughness, R10G10B10A2 (t61): the surface's normal (the
//!   normal map's where it has one) folded onto an octahedron, 10 + 10 bits;
//!   the roughness the light used, 10 bits; 2 bits: 3 where a surface was
//!   drawn, 0 where nothing was (cleared);
//! - motion, RG16F (t62): where the pixel's surface was on screen the frame
//!   before minus where it is, in pixels (the convention of FSR, XeSS and NRD).
//!
//! The frame before is the frame this renderer drew before ([`Motion`]):
//! each object's placement then (a per-instance stream, slot 3, the rows of
//! `constants::placement`), each posed mesh's vertices before its last pose
//! (slot 4, `meshes.rs`), and each pane's camera then (b7). The CPU's
//! `render::gbuffer` works out the same numbers. Nothing here reads a clock:
//! a frame's motion follows from the two frames' scenes and cameras alone.
//! The first frame that wants them, an object whose mesh changed, and a
//! mesh's first pose (no pose before it) move by nothing, on both renderers.
//!
//! The views draw the stored numbers as colors (`ps_show_gbuffer`, the CPU's
//! `gbuffer::color`) where the tone map would go.

use super::constants::{bytes_of, flat, placement};
use super::instances::Batch;
use super::pipeline::{element, SCENE_STRIDE};
use super::targets::texture;
use super::GpuRenderer;
use crate::math::Mat4;
use crate::render::View;
use crate::scene::Scene;
use crate::sys::d3d11::*;

/// The shader resource slot of the normal picture (the motion picture's is the next).
pub const NORMAL_SLOT: u32 = 61;
/// The constant buffer slot of the camera the frame before (`Motion` in `shaders.hlsl`).
const CONSTANTS_SLOT: u32 = 7;
/// The vertex buffer slots of the placements and of the vertices the frame before.
const BEFORE_SLOT: u32 = 3;
const BEFORE_POSITION_SLOT: u32 = 4;
/// Bytes per instance in the placements the frame before: three float4 rows.
const BEFORE_STRIDE: u32 = 48;

/// Whether a frame in `view` writes the per-pixel outputs.
pub fn wanted(view: View) -> bool {
    matches!(view, View::Normals | View::Roughness | View::Motion)
}

/// The output passes' shaders, layout and constants, made the first time they draw.
pub struct OutputPipeline {
    vs_scene: VertexShader,
    vs_textured: VertexShader,
    ps_lit: PixelShader,
    ps_textured: PixelShader,
    ps_show: PixelShader,
    layout: InputLayout,
    constants: Buffer,
}

impl OutputPipeline {
    fn new(device: &Device) -> Result<Self, String> {
        let code = super::pipeline::bytecode;
        let instance = |name: &'static [u8], index, slot, offset| InputElementDesc {
            input_slot_class: INPUT_PER_INSTANCE,
            instance_data_step_rate: 1,
            ..element(name, index, FORMAT_R32G32B32A32_FLOAT, slot, offset)
        };
        // The scene's layout (`pipeline.rs`), then the frame before's placements and vertices.
        let elements = [
            element(b"POSITION\0", 0, FORMAT_R32G32B32_FLOAT, 0, 0),
            element(b"NORMAL\0", 0, FORMAT_R32G32B32_FLOAT, 0, 12),
            element(b"TEXCOORD\0", 0, FORMAT_R32G32_FLOAT, super::pipeline::UV_SLOT, 0),
            super::pipeline::object_element(),
            instance(b"BEFORE\0", 0, BEFORE_SLOT, 0),
            instance(b"BEFORE\0", 1, BEFORE_SLOT, 16),
            instance(b"BEFORE\0", 2, BEFORE_SLOT, 32),
            element(b"BEFOREPOS\0", 0, FORMAT_R32G32B32_FLOAT, BEFORE_POSITION_SLOT, 0),
        ];
        Ok(OutputPipeline {
            vs_scene: device.vertex_shader(code("vs_scene_motion"))?,
            vs_textured: device.vertex_shader(code("vs_textured_motion"))?,
            ps_lit: device.pixel_shader(code("ps_lit_gbuffer"))?,
            ps_textured: device.pixel_shader(code("ps_textured_gbuffer"))?,
            ps_show: device.pixel_shader(code("ps_show_gbuffer"))?,
            // vs_textured_motion reads every element.
            layout: device.input_layout(&elements, code("vs_textured_motion"))?,
            constants: super::pipeline::constant_buffer(device, 64)?,
        })
    }
}

/// The normal and motion pictures, the size of the scene targets.
pub struct Outputs {
    size: (u32, u32),
    normal: RenderView,
    normal_view: ShaderView,
    motion: RenderView,
    motion_view: ShaderView,
    _textures: [Texture2d; 2],
}

impl Outputs {
    fn new(device: &Device, (width, height): (u32, u32)) -> Result<Self, String> {
        let bind = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
        let normal = device.texture2d(&texture(width, height, FORMAT_R10G10B10A2_UNORM, bind), None)?;
        let motion = device.texture2d(&texture(width, height, FORMAT_R16G16_FLOAT, bind), None)?;
        Ok(Outputs {
            size: (width, height),
            normal: device.render_view(&normal.0)?,
            normal_view: device.shader_view(&normal.0, None)?,
            motion: device.render_view(&motion.0)?,
            motion_view: device.shader_view(&motion.0, None)?,
            _textures: [normal, motion],
        })
    }
}

/// One object's placement rows the frame before, and its mesh then.
type Placed = ([[f32; 4]; 3], usize);

/// The frame before, as this renderer drew it (see the module notes).
#[derive(Default)]
pub struct Motion {
    /// Every object's placement and mesh in the last frame drawn with outputs.
    last: Vec<Placed>,
    /// This frame's, becoming `last` when it ends.
    now: Vec<Placed>,
    /// Each object's placement the frame before, for this frame.
    before: Vec<[[f32; 4]; 3]>,
    /// Each pane's camera (view and projection) in the last frame, and in this one.
    last_cameras: Vec<Option<Mat4>>,
    cameras: Vec<Option<Mat4>>,
    /// The frame before's placements by scene instance, and its capacity in instances.
    buffer: Option<(Buffer, usize)>,
    /// The bytes written into it, kept between frames.
    bytes: Vec<u8>,
    /// The last frame was drawn with outputs, and this one follows it: only
    /// then do posed meshes move (their vertices before the pose, `meshes.rs`).
    tracked: bool,
    continued: bool,
    /// Something was placed differently than the frame before, or a mesh is posed (motion blur's quick check).
    moved: bool,
}

impl Motion {
    /// Starts a frame of `scene` at `time`: each object's placement now and
    /// the frame before. Without outputs, forgets the frame before.
    pub fn begin(&mut self, scene: &Scene, time: f32, on: bool) {
        self.moved = false;
        if !on {
            self.last.clear();
            self.last_cameras.clear();
            self.tracked = false;
            return;
        }
        self.continued = self.tracked;
        self.now.clear();
        self.now.extend(scene.objects.iter().map(|o| {
            let rows = placement(o, time);
            ([rows[0], rows[1], rows[2]], o.mesh.index())
        }));
        // Another number of objects: which is which isn't known, so none moved.
        let same = self.last.len() == self.now.len();
        self.before.clear();
        self.before.extend(self.now.iter().enumerate().map(|(i, now)| match self.last.get(i) {
            Some(last) if same && last.1 == now.1 => last.0,
            _ => now.0,
        }));
        self.moved = self.now.iter().zip(&self.before).any(|(now, then)| now.0 != *then)
            || scene.revisions().iter().any(|r| r[1] != r[0]);
        self.cameras.clear();
        // Room for every object, however many are in view, so later frames allocate nothing.
        self.bytes.clear();
        self.bytes.reserve(self.now.len() * BEFORE_STRIDE as usize);
    }

    /// Ends the frame: it becomes the frame before.
    pub fn end(&mut self, on: bool) {
        if on {
            // Copied, not swapped: each list keeps its room, so the second frame allocates nothing either.
            self.last.clear();
            self.last.extend_from_slice(&self.now);
            self.last_cameras.clear();
            self.last_cameras.extend_from_slice(&self.cameras);
            self.tracked = true;
        }
    }

    /// The placements the frame before of `objects` (the scene pass's instances, in
    /// order), as the bytes of the per-instance stream (three float4 rows each).
    pub(crate) fn before_bytes(&mut self, objects: &[u32]) -> &[u8] {
        self.bytes.clear();
        for &object in objects {
            let rows = self.before.get(object as usize).copied().unwrap_or_default();
            self.bytes.extend(rows.iter().flatten().flat_map(|f| f.to_le_bytes()));
        }
        &self.bytes
    }

    /// The placements the frame before of every object, by object number (three float4 rows each): for
    /// shaders that find an instance's by its number (`vs_blur_object`), whatever order the instances are in.
    pub(crate) fn before_rows(&mut self) -> &[u8] {
        self.bytes.clear();
        for rows in &self.before {
            self.bytes.extend(rows.iter().flatten().flat_map(|f| f.to_le_bytes()));
        }
        &self.bytes
    }

    /// Whether anything moved since the frame before (see the field).
    pub(crate) fn moved(&self) -> bool {
        self.moved
    }

    /// The last frame was drawn with outputs and this one follows it (posed meshes move).
    pub(crate) fn continued(&self) -> bool {
        self.continued
    }

    /// Pane `index`'s camera the frame before (its own now in the first
    /// frame), and remembers `now` for the next.
    pub(crate) fn camera(&mut self, index: usize, now: Mat4) -> Mat4 {
        if self.cameras.len() <= index {
            self.cameras.resize(index + 1, None);
        }
        self.cameras[index] = Some(now);
        self.last_cameras.get(index).copied().flatten().unwrap_or(now)
    }
}

/// What a pane's passes need of the outputs: whether they are on, and its place in the frame.
pub struct PaneOutputs {
    pub index: usize,
    pub view_proj: Mat4,
}

impl GpuRenderer {
    /// Binds the light, normal and motion targets (cleared; the light is
    /// cleared by the caller) for the scene pass, and uploads the frame
    /// before's placements and camera for pane `pane`.
    pub(super) fn bind_outputs(&mut self, pane: &PaneOutputs) -> Result<(), String> {
        let size = (self.scene_targets.width, self.scene_targets.height);
        if self.found.outputs_pipe.is_none() {
            self.found.outputs_pipe = Some(OutputPipeline::new(&self.device)?);
        }
        if !matches!(&self.found.outputs, Some(o) if o.size == size) {
            self.found.outputs = None;
            self.found.outputs = Some(Outputs::new(&self.device, size)?);
        }
        let motion = &mut self.found.motion;
        let before = motion.camera(pane.index, pane.view_proj);
        // The placements the frame before, in the scene pass's instance order.
        let count = self.instances.scene_objects.len();
        motion.before_bytes(&self.instances.scene_objects);
        if count > 0 {
            if !matches!(&motion.buffer, Some((_, capacity)) if *capacity >= count) {
                let capacity = count.max(motion.now.len()).next_power_of_two().max(1024);
                let desc = BufferDesc {
                    byte_width: capacity as u32 * BEFORE_STRIDE,
                    usage: USAGE_DYNAMIC,
                    bind_flags: BIND_VERTEX_BUFFER,
                    cpu_access_flags: CPU_ACCESS_WRITE,
                    ..Default::default()
                };
                motion.buffer = Some((self.device.buffer(&desc, None)?, capacity));
            }
            let (buffer, _) = motion.buffer.as_ref().expect("made above");
            self.ctx.write_buffer(buffer, &motion.bytes)?;
            self.ctx.vertex_buffer(BEFORE_SLOT, buffer, BEFORE_STRIDE);
        }
        let (ctx, pipe) = (&self.ctx, self.found.outputs_pipe.as_ref().expect("made above"));
        ctx.write_buffer(&pipe.constants, bytes_of(&flat(&before)))?;
        ctx.vs_constant_buffers(CONSTANTS_SLOT, &[&pipe.constants]);
        let outputs = self.found.outputs.as_ref().expect("made above");
        ctx.ps_shader_views(NORMAL_SLOT, &[None, None]);
        let t = &self.scene_targets;
        ctx.render_targets(&[&t.light_target, &outputs.normal, &outputs.motion], Some(&t.depth));
        ctx.clear_target(&outputs.normal, [0.0; 4]);
        ctx.clear_target(&outputs.motion, [0.0; 4]);
        Ok(())
    }

    /// The scene pass's groups with the outputs: the shaders that write them,
    /// each mesh with its vertices the frame before.
    pub(super) fn draw_with_outputs(&self) {
        let (ctx, pipe) = (&self.ctx, self.found.outputs_pipe.as_ref().expect("bound by bind_outputs"));
        ctx.input_layout(Some(&pipe.layout));
        let mut textured = None;
        for b in &self.instances.scene {
            if textured != Some(b.textured) {
                textured = Some(b.textured);
                let (vs, ps) = match b.textured {
                    true => (&pipe.vs_textured, &pipe.ps_textured),
                    false => (&pipe.vs_scene, &pipe.ps_lit),
                };
                ctx.vs_shader(vs);
                ctx.ps_shader(Some(ps));
            }
            self.draw_moved(b);
        }
        ctx.input_layout(Some(&self.pipe.scene_layout));
    }

    fn draw_moved(&self, batch: &Batch) {
        let mesh = self.meshes.meshes[batch.mesh].as_ref().expect("only meshes with triangles are batched");
        let before = match self.found.motion.continued {
            true => mesh.before(self.meshes.frame),
            false => &mesh.vertices,
        };
        self.ctx.vertex_buffer(BEFORE_POSITION_SLOT, before, SCENE_STRIDE);
        self.draw_batch(batch);
    }

    /// A view of the outputs over `area` (x, y, width, height): their numbers
    /// as colors into the 8-bit picture, where the tone map would go.
    pub(super) fn show_outputs(&self, area: [u32; 4]) {
        let [x, y, w, h] = area;
        let (ctx, t) = (&self.ctx, &self.scene_targets);
        let (Some(pipe), Some(outputs)) = (&self.found.outputs_pipe, &self.found.outputs) else { return };
        ctx.render_targets(&[&t.color_target], None);
        ctx.viewport_at(x, y, w, h);
        ctx.ps_shader_views(NORMAL_SLOT, &[Some(&outputs.normal_view), Some(&outputs.motion_view)]);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.input_layout(None);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_full);
        ctx.ps_shader(Some(&pipe.ps_show));
        ctx.draw(3, 0);
        ctx.ps_shader_views(NORMAL_SLOT, &[None, None]);
    }
}
