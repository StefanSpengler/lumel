//! Every pass's pipeline, as `gpu12/pipelines.rs` lists them ([`Pso`]:
//! the same shaders, culling, depth tests, blending and target formats), and
//! the compute shaders' by entry point. A pipeline's descriptor set layout
//! is exactly what its shaders bind (`reflect.rs`): constant buffers as
//! dynamic uniform buffers, s0 the one immutable sampler (trilinear,
//! wrapping, as Direct3D's static sampler). Pipelines with the same bindings
//! share one set layout and pipeline layout, so passes switching between
//! them keep their descriptor set. Made on first use and kept.
//!
//! Direct3D's conventions hold without touching the shaders: the viewport
//! is flipped (negative height), so clip space points up as on Direct3D and
//! counter-clockwise triangles stay the front; depth runs 0 to 1 on both.

use super::context::Gpu;
use super::reflect::{Binding, Reflected};
use super::spirv;
use crate::sys::vulkan::*;
use std::sync::Arc;

/// Every pass's pipeline (the same list as `gpu12`'s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pso {
    SunZone,
    SpotTile,
    SunCells,
    SpotCells,
    Prepass,
    Mask,
    Lit,
    Textured,
    /// After the prepass: only the depth it wrote passes.
    LitEqual,
    TexturedEqual,
    Debug,
    Sky,
    SeeLitInside,
    SeeLit,
    SeeTexturedInside,
    SeeTextured,
    Particles,
    Tone,
    Fxaa,
    Copy,
    /// Ambient occlusion and contact shadows (`ao.rs`): raw, blurred, multiplied into the mask, the views'.
    Ao,
    AoBlur,
    Contact,
    ContactView,
    /// A debug view after the prepass (the `ao` and `contact` views).
    DebugEqual,
    /// Cutouts (`cutout.rs`): the same passes through their alpha test.
    SunZoneCut,
    SpotTileCut,
    PrepassCut,
    TexturedCut,
    TexturedCutEqual,
    DebugCut,
    /// The same after the prepass (the `ao` and `contact` views).
    DebugCutEqual,
    /// Temporal anti-aliasing (`taa.rs`): the light into a history target, then back.
    TaaResolve,
    TaaSharpen,
    /// Depth of field (`dof.rs`): half resolution, tiles, the gather into two layers, blended back.
    DofFocus,
    DofSetup,
    DofTiles,
    DofGather,
    DofCombine,
}

pub const PSO_COUNT: usize = Pso::DofCombine as usize + 1;
/// Depth of field's focus distance, metres: one texel.
pub const FOCUS_FORMAT: u32 = FORMAT_R32_SFLOAT;
pub const LIGHT_FORMAT: u32 = FORMAT_R16G16B16A16_FLOAT;
pub const COLOR_FORMAT: u32 = FORMAT_R8G8B8A8_UNORM;
pub const MASK_FORMAT: u32 = FORMAT_R8_UNORM;
pub const DEPTH_FORMAT: u32 = FORMAT_D32_SFLOAT;
/// Bytes per mesh vertex (position, normal), per UV pair, per instance number, per corner.
pub const VERTEX_STRIDE: u32 = 24;
pub const UV_STRIDE: u32 = 8;
pub const INSTANCE_STRIDE: u32 = crate::gpu::instances::INSTANCE_STRIDE;
pub const CORNER_STRIDE: u32 = 8;
pub const SPRITE_STRIDE: u32 = std::mem::size_of::<crate::render::particles::Sprite>() as u32;

/// A pipeline and what binding it needs.
#[derive(Clone)]
pub struct Pipe {
    pub pipeline: Handle,
    pub layout: Handle,
    pub set_layout: Handle,
    /// Its bindings in binding order (constant buffers as dynamic uniform buffers).
    pub bindings: Arc<Vec<Binding>>,
    /// `BIND_GRAPHICS` or `BIND_COMPUTE`.
    pub point: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Depth {
    Off,
    Write,
    Equal,
    Test,
    Empty,
}

#[derive(Clone, Copy, PartialEq)]
enum Blend {
    None,
    Over,
    Premultiplied,
    /// `dst * src`: contact shadows into the mask.
    Multiply,
    /// `src + dst * a`: depth of field's layers over the light it keeps.
    Keep,
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    None,
    Scene,
    Particles,
}

struct Fixed {
    vs: &'static str,
    ps: Option<&'static str>,
    layout: Layout,
    cull: u32,
    depth: Depth,
    blend: Blend,
    target: Option<u32>,
}

fn fixed(p: Pso) -> Fixed {
    let f = |vs, ps, layout, cull, depth, blend, target| Fixed { vs, ps, layout, cull, depth, blend, target };
    let (light, color, scene) = (Some(LIGHT_FORMAT), Some(COLOR_FORMAT), Layout::Scene);
    let mask = Some(MASK_FORMAT);
    let (none, back, front) = (CULL_NONE, CULL_BACK, CULL_FRONT);
    match p {
        Pso::SunZone => f("vs_sun_shadow", None, scene, none, Depth::Write, Blend::None, None),
        Pso::SpotTile => f("vs_shadow", None, scene, none, Depth::Write, Blend::None, None),
        Pso::SunCells => f("vs_sun_shadow", Some("ps_shadow_cells"), scene, none, Depth::Write, Blend::None, None),
        Pso::SpotCells => f("vs_shadow", Some("ps_shadow_cells"), scene, none, Depth::Write, Blend::None, None),
        Pso::Prepass => f("vs_depth", None, scene, back, Depth::Write, Blend::None, None),
        Pso::Mask => f("vs_scene", Some("ps_shadow_mask"), scene, back, Depth::Equal, Blend::None, Some(MASK_FORMAT)),
        Pso::Lit => f("vs_scene", Some("ps_lit"), scene, back, Depth::Write, Blend::None, light),
        Pso::Textured => f("vs_textured", Some("ps_textured"), scene, back, Depth::Write, Blend::None, light),
        Pso::LitEqual => f("vs_scene", Some("ps_lit"), scene, back, Depth::Equal, Blend::None, light),
        Pso::TexturedEqual => f("vs_textured", Some("ps_textured"), scene, back, Depth::Equal, Blend::None, light),
        Pso::Debug => f("vs_scene", Some("ps_debug"), scene, back, Depth::Write, Blend::None, color),
        Pso::Sky => f("vs_full", Some("ps_sky"), Layout::None, none, Depth::Empty, Blend::None, light),
        Pso::SeeLitInside => f("vs_scene", Some("ps_lit_see"), scene, front, Depth::Test, Blend::Over, light),
        Pso::SeeLit => f("vs_scene", Some("ps_lit_see"), scene, back, Depth::Test, Blend::Over, light),
        Pso::SeeTexturedInside => {
            f("vs_textured", Some("ps_textured_see"), scene, front, Depth::Test, Blend::Over, light)
        }
        Pso::SeeTextured => f("vs_textured", Some("ps_textured_see"), scene, back, Depth::Test, Blend::Over, light),
        Pso::Particles => {
            f("vs_particle", Some("ps_particle"), Layout::Particles, none, Depth::Off, Blend::Premultiplied, light)
        }
        Pso::Tone => f("vs_full", Some("ps_tone"), Layout::None, none, Depth::Off, Blend::None, color),
        Pso::Fxaa => f("vs_full", Some("ps_fxaa"), Layout::None, none, Depth::Off, Blend::None, color),
        Pso::Copy => f("vs_full", Some("ps_copy"), Layout::None, none, Depth::Off, Blend::None, color),
        Pso::Ao => f("vs_full", Some("ps_ao"), Layout::None, none, Depth::Off, Blend::None, mask),
        Pso::AoBlur => f("vs_full", Some("ps_ao_blur"), Layout::None, none, Depth::Off, Blend::None, mask),
        Pso::Contact => f("vs_full", Some("ps_contact"), Layout::None, none, Depth::Off, Blend::Multiply, mask),
        Pso::ContactView => f("vs_full", Some("ps_contact"), Layout::None, none, Depth::Off, Blend::None, mask),
        Pso::DebugEqual => f("vs_scene", Some("ps_debug"), scene, back, Depth::Equal, Blend::None, color),
        Pso::SunZoneCut => f("vs_sun_shadow_cut", Some("ps_shadow_cut"), scene, none, Depth::Write, Blend::None, None),
        Pso::SpotTileCut => f("vs_shadow_cut", Some("ps_shadow_cut"), scene, none, Depth::Write, Blend::None, None),
        Pso::PrepassCut => f("vs_textured", Some("ps_cut"), scene, back, Depth::Write, Blend::None, None),
        Pso::TexturedCut => f("vs_textured", Some("ps_textured_cut"), scene, back, Depth::Write, Blend::None, light),
        Pso::TexturedCutEqual => {
            f("vs_textured", Some("ps_textured_cut"), scene, back, Depth::Equal, Blend::None, light)
        }
        Pso::DebugCut => f("vs_textured", Some("ps_debug_cut"), scene, back, Depth::Write, Blend::None, color),
        Pso::DebugCutEqual => f("vs_textured", Some("ps_debug_cut"), scene, back, Depth::Equal, Blend::None, color),
        Pso::TaaResolve => f("vs_full", Some("ps_taa_resolve"), Layout::None, none, Depth::Off, Blend::None, light),
        Pso::TaaSharpen => f("vs_full", Some("ps_taa_sharpen"), Layout::None, none, Depth::Off, Blend::None, light),
        Pso::DofFocus => {
            let focus = Some(FOCUS_FORMAT);
            f("vs_full", Some("ps_dof_focus"), Layout::None, none, Depth::Off, Blend::None, focus)
        }
        Pso::DofSetup => f("vs_full", Some("ps_dof_setup"), Layout::None, none, Depth::Off, Blend::None, light),
        Pso::DofTiles => f("vs_full", Some("ps_dof_tiles"), Layout::None, none, Depth::Off, Blend::None, light),
        // Two targets of the light's format (`graphics`).
        Pso::DofGather => f("vs_full", Some("ps_dof_gather"), Layout::None, none, Depth::Off, Blend::None, light),
        Pso::DofCombine => f("vs_full", Some("ps_dof_combine"), Layout::None, none, Depth::Off, Blend::Keep, light),
    }
}

/// Every shader entry point the passes use (compiled together up front: `spirv::prepare`).
pub const ENTRIES: [&str; 53] = [
    "ps_taa_resolve",
    "ps_taa_sharpen",
    "ps_dof_focus",
    "ps_dof_setup",
    "ps_dof_tiles",
    "ps_dof_gather",
    "ps_dof_combine",
    "vs_sun_shadow_cut",
    "vs_shadow_cut",
    "ps_shadow_cut",
    "ps_cut",
    "ps_textured_cut",
    "ps_debug_cut",
    "ps_ao",
    "ps_ao_blur",
    "ps_contact",
    "vs_sun_shadow",
    "vs_shadow",
    "ps_shadow_cells",
    "vs_depth",
    "vs_scene",
    "ps_shadow_mask",
    "ps_lit",
    "vs_textured",
    "ps_textured",
    "ps_debug",
    "vs_full",
    "ps_sky",
    "ps_lit_see",
    "ps_textured_see",
    "vs_particle",
    "ps_particle",
    "ps_tone",
    "ps_fxaa",
    "ps_copy",
    "cs_meter",
    "cs_adapt",
    "cs_sky_view",
    "cs_aerial",
    "cs_bloom_down",
    "cs_bloom_up",
    "cs_bloom_last",
    "cs_scatter",
    "cs_spin",
    "cs_cull_mark",
    "cs_cull_blocks",
    "cs_cull_write",
    "cs_cull_args",
    "cs_ray_shadow",
    "cs_fog_light",
    "cs_fog_sum",
    "cs_bounce_atlas",
    "cs_bounce_rays",
];

/// A set layout and pipeline layout, by the bindings they serve.
struct Shared {
    key: Vec<(Binding, u32)>,
    set_layout: Handle,
    layout: Handle,
    bindings: Arc<Vec<Binding>>,
}

pub struct Pipelines {
    sampler: Handle,
    shared: Vec<Shared>,
    made: Vec<Option<Pipe>>,
    computes: Vec<(&'static str, Pipe)>,
    /// The shaders that read bounce light's distance tiles blend them by hand (`spirv::load`).
    manual: bool,
}

impl Pipelines {
    /// `manual`: the card can't filter 32-bit float images, or a check forces the same path.
    pub fn new(gpu: &Gpu, manual: bool) -> Result<Pipelines, String> {
        let info = SamplerCreateInfo {
            s_type: ST_SAMPLER_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            mag_filter: FILTER_LINEAR,
            min_filter: FILTER_LINEAR,
            mipmap_mode: MIPMAP_LINEAR,
            address: [ADDRESS_REPEAT; 3],
            mip_lod_bias: 0.0,
            anisotropy_enable: FALSE,
            max_anisotropy: 1.0,
            compare_enable: FALSE,
            compare_op: COMPARE_NEVER,
            min_lod: 0.0,
            max_lod: 1000.0,
            border_color: 0,
            unnormalized: FALSE,
        };
        let sampler = gpu.device.sampler(&info)?;
        Ok(Pipelines { sampler, shared: Vec::new(), made: vec![None; PSO_COUNT], computes: Vec::new(), manual })
    }

    /// The layouts for shaders binding `bindings` (each with its stages), made once per distinct set.
    fn layouts(&mut self, gpu: &Gpu, mut key: Vec<(Binding, u32)>) -> Result<&Shared, String> {
        key.sort_by_key(|k| k.0.binding);
        for k in &mut key {
            if k.0.kind == DESCRIPTOR_UNIFORM_BUFFER {
                k.0.kind = DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC;
            }
            if k.0.count != 1 {
                return Err(format!(
                    "binding {} is an array of {}; only single registers are bound",
                    k.0.binding, k.0.count
                ));
            }
        }
        if let Some(i) = self.shared.iter().position(|s| s.key == key) {
            return Ok(&self.shared[i]);
        }
        let d = &gpu.device;
        let raw: Vec<DescriptorSetLayoutBinding> = key
            .iter()
            .map(|(b, stages)| DescriptorSetLayoutBinding {
                binding: b.binding,
                descriptor_type: b.kind,
                count: 1,
                stages: *stages,
                immutable_samplers: if b.kind == DESCRIPTOR_SAMPLER { &self.sampler } else { std::ptr::null() },
            })
            .collect();
        let info = DescriptorSetLayoutCreateInfo {
            s_type: ST_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            binding_count: raw.len() as u32,
            bindings: raw.as_ptr(),
        };
        // SAFETY: the bindings and the sampler live for the call.
        let set_layout = d.create(Kind::SetLayout, "vkCreateDescriptorSetLayout", |h| unsafe {
            (d.fns.vkCreateDescriptorSetLayout)(d.handle, &info, std::ptr::null(), h)
        })?;
        let info = PipelineLayoutCreateInfo {
            s_type: ST_PIPELINE_LAYOUT_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            set_layout_count: 1,
            set_layouts: &set_layout,
            push_range_count: 0,
            push_ranges: std::ptr::null(),
        };
        // SAFETY: one set layout, made above.
        let layout = d.create(Kind::PipelineLayout, "vkCreatePipelineLayout", |h| unsafe {
            (d.fns.vkCreatePipelineLayout)(d.handle, &info, std::ptr::null(), h)
        });
        let layout = layout.inspect_err(|_| d.destroy(Kind::SetLayout, set_layout))?;
        let bindings = Arc::new(key.iter().map(|k| k.0).collect());
        self.shared.push(Shared { key, set_layout, layout, bindings });
        Ok(self.shared.last().expect("pushed above"))
    }

    /// Compute shader `entry`'s pipeline.
    pub fn compute(&mut self, gpu: &Gpu, entry: &'static str) -> Result<Pipe, String> {
        if let Some((_, p)) = self.computes.iter().find(|(e, _)| *e == entry) {
            return Ok(p.clone());
        }
        let cs = spirv::load(entry, self.manual)?;
        let key = cs.bindings.iter().map(|b| (*b, STAGE_COMPUTE)).collect();
        let (set_layout, layout, bindings) = {
            let s = self.layouts(gpu, key)?;
            (s.set_layout, s.layout, s.bindings.clone())
        };
        let d = &gpu.device;
        let module = d.shader_module(&cs.words)?;
        let info = ComputePipelineCreateInfo {
            s_type: ST_COMPUTE_PIPELINE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            stage: PipelineShaderStageCreateInfo::new(STAGE_COMPUTE, module, c"main"),
            layout,
            base_pipeline: NULL,
            base_index: -1,
        };
        // SAFETY: the module and layout are alive for the call.
        let pipeline = d.create(Kind::Pipeline, "vkCreateComputePipelines", |h| unsafe {
            (d.fns.vkCreateComputePipelines)(d.handle, NULL, 1, &info, std::ptr::null(), h)
        });
        d.destroy(Kind::ShaderModule, module);
        let pipe = Pipe {
            pipeline: pipeline.map_err(|e| format!("{e} ({entry})"))?,
            layout,
            set_layout,
            bindings,
            point: BIND_COMPUTE,
        };
        self.computes.push((entry, pipe.clone()));
        Ok(pipe)
    }

    /// Pass `p`'s pipeline.
    pub fn get(&mut self, gpu: &Gpu, p: Pso) -> Result<Pipe, String> {
        if let Some(pipe) = &self.made[p as usize] {
            return Ok(pipe.clone());
        }
        let pipe = self.make(gpu, p).map_err(|e| format!("{e} (pass {p:?})"))?;
        self.made[p as usize] = Some(pipe.clone());
        Ok(pipe)
    }

    fn make(&mut self, gpu: &Gpu, p: Pso) -> Result<Pipe, String> {
        let f = fixed(p);
        let vs = spirv::load(f.vs, self.manual)?;
        let ps = f.ps.map(|ps| spirv::load(ps, self.manual)).transpose()?;
        let mut key: Vec<(Binding, u32)> = vs.bindings.iter().map(|b| (*b, STAGE_VERTEX)).collect();
        for b in ps.iter().flat_map(|ps| ps.bindings.iter()) {
            match key.iter_mut().find(|k| k.0.binding == b.binding) {
                Some(k) if k.0.kind == b.kind => k.1 |= STAGE_FRAGMENT,
                Some(_) => return Err(format!("binding {} has two kinds", b.binding)),
                None => key.push((*b, STAGE_FRAGMENT)),
            }
        }
        let (set_layout, layout, bindings) = {
            let s = self.layouts(gpu, key)?;
            (s.set_layout, s.layout, s.bindings.clone())
        };
        let d = &gpu.device;
        let vs_module = d.shader_module(&vs.words)?;
        let ps_module = match &ps {
            Some(ps) => Some(d.shader_module(&ps.words).inspect_err(|_| d.destroy(Kind::ShaderModule, vs_module))?),
            None => None,
        };
        // Depth of field's gather writes its far and near layers at once.
        let targets = if p == Pso::DofGather { 2 } else { f.target.is_some() as u32 };
        let made = graphics(gpu, &f, targets, (&vs, vs_module, ps_module), layout);
        d.destroy(Kind::ShaderModule, vs_module);
        if let Some(m) = ps_module {
            d.destroy(Kind::ShaderModule, m);
        }
        Ok(Pipe { pipeline: made?, layout, set_layout, bindings, point: BIND_GRAPHICS })
    }

    /// Everything made, destroyed once the card is past it.
    pub fn release(&mut self, gpu: &mut Gpu) {
        for p in self.made.drain(..).flatten().chain(self.computes.drain(..).map(|c| c.1)) {
            gpu.retire(Kind::Pipeline, p.pipeline);
        }
        for s in self.shared.drain(..) {
            gpu.retire(Kind::PipelineLayout, s.layout);
            gpu.retire(Kind::SetLayout, s.set_layout);
        }
        gpu.retire(Kind::Sampler, std::mem::replace(&mut self.sampler, NULL));
    }
}

/// The vertex streams of a layout: (binding, stride, per instance) and (semantic, binding, format, offset).
type Streams = (Vec<(u32, u32, bool)>, Vec<(&'static str, u32, u32, u32)>);

fn streams(layout: Layout) -> Streams {
    let v4 = FORMAT_R32G32B32A32_SFLOAT;
    match layout {
        Layout::None => (vec![], vec![]),
        // Slot 0 the mesh's vertices, slot 1 each instance's object number, slot 2 UVs (as `gpu::pipeline`).
        Layout::Scene => (
            vec![(0, VERTEX_STRIDE, false), (1, INSTANCE_STRIDE, true), (2, UV_STRIDE, false)],
            vec![
                ("POSITION", 0, FORMAT_R32G32B32_SFLOAT, 0),
                ("NORMAL", 0, FORMAT_R32G32B32_SFLOAT, 12),
                ("OBJECT", 1, FORMAT_R32_UINT, 0),
                ("TEXCOORD", 2, FORMAT_R32G32_SFLOAT, 0),
            ],
        ),
        // Slot 0 a corner, slot 1 one sprite per instance.
        Layout::Particles => (
            vec![(0, CORNER_STRIDE, false), (1, SPRITE_STRIDE, true)],
            vec![
                ("CORNER", 0, FORMAT_R32G32_SFLOAT, 0),
                ("PLACE", 1, v4, 0),
                ("AXES", 1, v4, 16),
                ("COLOR", 1, v4, 32),
                ("SOFT", 1, v4, 48),
            ],
        ),
    }
}

fn graphics(
    gpu: &Gpu,
    f: &Fixed,
    targets: u32,
    (vs, vs_module, ps_module): (&Reflected, Handle, Option<Handle>),
    layout: Handle,
) -> Result<Handle, String> {
    let (slots, elements) = streams(f.layout);
    let bindings: Vec<VertexInputBindingDescription> = slots
        .iter()
        .map(|&(binding, stride, instance)| VertexInputBindingDescription {
            binding,
            stride,
            input_rate: if instance { INPUT_RATE_INSTANCE } else { INPUT_RATE_VERTEX },
        })
        .collect();
    // Only the inputs the vertex shader reads get an attribute; each it reads must have one.
    let mut attributes = Vec::new();
    for (semantic, location) in &vs.inputs {
        let e = elements
            .iter()
            .find(|e| e.0 == semantic)
            .ok_or_else(|| format!("{} reads {semantic}, which no stream has", f.vs))?;
        attributes.push(VertexInputAttributeDescription {
            location: *location,
            binding: e.1,
            format: e.2,
            offset: e.3,
        });
    }
    let vertex_input = PipelineVertexInputStateCreateInfo {
        s_type: ST_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        binding_count: bindings.len() as u32,
        bindings: bindings.as_ptr(),
        attribute_count: attributes.len() as u32,
        attributes: attributes.as_ptr(),
    };
    let input_assembly = PipelineInputAssemblyStateCreateInfo {
        s_type: ST_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        topology: TOPOLOGY_TRIANGLE_LIST,
        primitive_restart: FALSE,
    };
    let viewport = PipelineViewportStateCreateInfo {
        s_type: ST_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        viewport_count: 1,
        viewports: std::ptr::null(),
        scissor_count: 1,
        scissors: std::ptr::null(),
    };
    let rasterization = PipelineRasterizationStateCreateInfo {
        s_type: ST_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        depth_clamp: FALSE,
        discard: FALSE,
        polygon_mode: 0,
        cull_mode: f.cull,
        front_face: FRONT_COUNTER_CLOCKWISE,
        depth_bias: FALSE,
        depth_bias_constant: 0.0,
        depth_bias_clamp: 0.0,
        depth_bias_slope: 0.0,
        line_width: 1.0,
    };
    let multisample = PipelineMultisampleStateCreateInfo {
        s_type: ST_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        samples: SAMPLES_1,
        sample_shading: FALSE,
        min_sample_shading: 0.0,
        sample_mask: std::ptr::null(),
        alpha_to_coverage: FALSE,
        alpha_to_one: FALSE,
    };
    let (test, write, compare) = match f.depth {
        Depth::Off => (FALSE, FALSE, COMPARE_ALWAYS),
        Depth::Write => (TRUE, TRUE, COMPARE_LESS),
        Depth::Equal => (TRUE, FALSE, COMPARE_EQUAL),
        Depth::Test => (TRUE, FALSE, COMPARE_LESS),
        Depth::Empty => (TRUE, FALSE, COMPARE_LESS_OR_EQUAL),
    };
    let depth_stencil = PipelineDepthStencilStateCreateInfo {
        s_type: ST_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        depth_test: test,
        depth_write: write,
        compare,
        bounds_test: FALSE,
        stencil_test: FALSE,
        front: StencilOpState::default(),
        back: StencilOpState::default(),
        min_bounds: 0.0,
        max_bounds: 1.0,
    };
    let (src_color, dst_color, src_alpha, dst_alpha) = match f.blend {
        Blend::None => (BLEND_ONE, BLEND_ZERO, BLEND_ONE, BLEND_ZERO),
        Blend::Over => (BLEND_SRC_ALPHA, BLEND_ONE_MINUS_SRC_ALPHA, BLEND_ZERO, BLEND_ONE),
        Blend::Premultiplied => (BLEND_ONE, BLEND_ONE_MINUS_SRC_ALPHA, BLEND_ZERO, BLEND_ONE),
        Blend::Multiply => (BLEND_ZERO, BLEND_SRC_COLOR, BLEND_ZERO, BLEND_ONE),
        Blend::Keep => (BLEND_ONE, BLEND_SRC_ALPHA, BLEND_ZERO, BLEND_ONE),
    };
    // One state per target (the gather's two are alike).
    let attachments = [(); 2].map(|_| PipelineColorBlendAttachmentState {
        enable: (f.blend != Blend::None) as u32,
        src_color,
        dst_color,
        color_op: BLEND_OP_ADD,
        src_alpha,
        dst_alpha,
        alpha_op: BLEND_OP_ADD,
        write_mask: COLOR_WRITE_ALL,
    });
    let color_blend = PipelineColorBlendStateCreateInfo {
        s_type: ST_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        logic_op_enable: FALSE,
        logic_op: 0,
        attachment_count: targets,
        attachments: attachments.as_ptr(),
        constants: [0.0; 4],
    };
    let dynamic_states = [DYNAMIC_VIEWPORT, DYNAMIC_SCISSOR, DYNAMIC_VERTEX_INPUT_BINDING_STRIDE];
    let dynamic = PipelineDynamicStateCreateInfo {
        s_type: ST_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        count: if bindings.is_empty() { 2 } else { 3 },
        states: dynamic_states.as_ptr(),
    };
    let target = [f.target.unwrap_or(FORMAT_UNDEFINED); 2];
    let rendering = PipelineRenderingCreateInfo {
        s_type: ST_PIPELINE_RENDERING_CREATE_INFO,
        next: std::ptr::null(),
        view_mask: 0,
        color_count: targets,
        color_formats: target.as_ptr(),
        depth_format: if f.depth == Depth::Off { FORMAT_UNDEFINED } else { DEPTH_FORMAT },
        stencil_format: FORMAT_UNDEFINED,
    };
    let mut stages = vec![PipelineShaderStageCreateInfo::new(STAGE_VERTEX, vs_module, c"main")];
    if let Some(m) = ps_module {
        stages.push(PipelineShaderStageCreateInfo::new(STAGE_FRAGMENT, m, c"main"));
    }
    let info = GraphicsPipelineCreateInfo {
        s_type: ST_GRAPHICS_PIPELINE_CREATE_INFO,
        next: &rendering as *const _ as *const std::ffi::c_void,
        flags: 0,
        stage_count: stages.len() as u32,
        stages: stages.as_ptr(),
        vertex_input: &vertex_input,
        input_assembly: &input_assembly,
        tessellation: std::ptr::null(),
        viewport: &viewport,
        rasterization: &rasterization,
        multisample: &multisample,
        depth_stencil: &depth_stencil,
        color_blend: &color_blend,
        dynamic: &dynamic,
        layout,
        render_pass: NULL,
        subpass: 0,
        base_pipeline: NULL,
        base_index: -1,
    };
    let d = &gpu.device;
    // SAFETY: every state struct above lives to the end of the call.
    d.create(Kind::Pipeline, "vkCreateGraphicsPipelines", |h| unsafe {
        (d.fns.vkCreateGraphicsPipelines)(d.handle, NULL, 1, &info, std::ptr::null(), h)
    })
}
