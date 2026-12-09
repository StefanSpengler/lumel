//! The root signature and the pipeline states. One root signature serves
//! every pass, graphics and compute: the shaders are the Direct3D 11 ones
//! (shader model 5.0 DXBC from `build.rs`), which name registers b0..b13,
//! t0..t100, u0..u7 and s0 in space 0, so one layout fits all of them:
//! b0..b13 as root constant views (an address in the upload ring each, no
//! descriptor), t0..t100 as two descriptor tables (the UI's few registers
//! apart) and u0..u7 as one, s0 a static sampler (trilinear, wrapping:
//! `gpu::textures`). 31 of the 64 root words.
//!
//! A pipeline state is every fixed setting of a draw: its shaders, vertex
//! layout, culling, depth test, blending and target formats. Each pass has
//! its own ([`Pso`]), as has each compute shader ([`Pipelines::compute`]);
//! all of them are made up front, on several threads at once (`warm.rs`),
//! and one a frame asks for before that (or that failed there) is made then.

use crate::gpu::pipeline::{bytecode, element, object_element, UV_SLOT};
use crate::sys::d3d11::{self as d11, InputElementDesc};
use crate::sys::d3d12::*;

/// Constant buffers b0..b13: the root parameter of b`i` is `i`; then the two tables.
pub const CONSTANT_BUFFERS: u32 = 14;
pub const SRV_TABLE: u32 = CONSTANT_BUFFERS;
pub const UAV_TABLE: u32 = CONSTANT_BUFFERS + 1;
/// The UI's shader views (`descriptors::UI_SRVS`), a table of their own.
pub const UI_TABLE: u32 = CONSTANT_BUFFERS + 2;
/// The root parameter of the sky's constants (b10, `gpu::atmosphere`).
pub const SKY_ROOT: u32 = 10;
pub const LIGHT_FORMAT: u32 = d11::FORMAT_R16G16B16A16_FLOAT;
/// Depth of field's focus distance, metres, as the CPU keeps it (`dof.rs`).
pub const FOCUS_FORMAT: u32 = d11::FORMAT_R32_FLOAT;
pub const COLOR_FORMAT: u32 = d11::FORMAT_R8G8B8A8_UNORM;
pub const MASK_FORMAT: u32 = d11::FORMAT_R8_UNORM;
pub const DEPTH_FORMAT: u32 = d11::FORMAT_D32_FLOAT;

/// `image_sampler` (s0): trilinear, wrapping.
pub fn image_sampler() -> StaticSampler {
    StaticSampler {
        filter: d11::FILTER_TRILINEAR,
        address_u: d11::ADDRESS_WRAP,
        address_v: d11::ADDRESS_WRAP,
        address_w: d11::ADDRESS_WRAP,
        max_anisotropy: 1,
        comparison: d11::COMPARISON_NEVER,
        max_lod: f32::MAX,
        ..Default::default()
    }
}

pub fn root_signature(device: &Device) -> Result<RootSignature, String> {
    let uav_count = super::descriptors::UAVS as u32;
    let (srvs, ui) = (super::descriptors::srv_ranges(false), super::descriptors::srv_ranges(true));
    let uavs = [DescriptorRange { kind: RANGE_UAV, count: uav_count, base_register: 0, space: 0, offset: 0 }];
    let mut params: Vec<RootParameter> = (0..CONSTANT_BUFFERS).map(RootParameter::constants).collect();
    params.push(RootParameter::table(&srvs));
    params.push(RootParameter::table(&uavs));
    params.push(RootParameter::table(&ui));
    let sampler = image_sampler();
    let desc = RootSignatureDesc {
        parameter_count: params.len() as u32,
        parameters: params.as_ptr(),
        sampler_count: 1,
        samplers: &sampler,
        flags: ROOT_ALLOW_INPUT_LAYOUT,
    };
    device.root_signature(&desc)
}

/// Every pass's pipeline state.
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
    /// Ambient occlusion and contact shadows (`gpu::ao`): raw, blurred, multiplied into the mask, the views'.
    Ao,
    AoBlur,
    Contact,
    ContactView,
    /// Which surfaces cast shadows, after the prepass, into the raw occlusion's picture.
    Casters,
    /// A debug view after the prepass (the `ao` and `contact` views).
    DebugEqual,
    /// Cutouts (`gpu/cutout.rs`): the same passes through their alpha test.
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

pub const PSO_COUNT: usize = 40;

impl Pso {
    /// Every pass, in order (`warm.rs` makes them all).
    pub const ALL: [Pso; PSO_COUNT] = {
        use Pso::*;
        [
            SunZone,
            SpotTile,
            SunCells,
            SpotCells,
            Prepass,
            Mask,
            Lit,
            Textured,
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
            Ao,
            AoBlur,
            Contact,
            ContactView,
            Casters,
            DebugEqual,
            SunZoneCut,
            SpotTileCut,
            PrepassCut,
            TexturedCut,
            TexturedCutEqual,
            DebugCut,
            DebugCutEqual,
            TaaResolve,
            TaaSharpen,
            DofFocus,
            DofSetup,
            DofTiles,
            DofGather,
            DofCombine,
        ]
    };
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Depth {
    Off,
    Write,
    Equal,
    /// Nearer passes, nothing written.
    Test,
    /// Only where nothing was drawn (the sky at the far plane).
    Empty,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Blend {
    None,
    /// `src * a + dst * (1 - a)`, the target's alpha kept.
    Over,
    /// `src + dst * (1 - a)`: premultiplied light (particles).
    Premultiplied,
    /// `dst * src`: contact shadows into the mask.
    Multiply,
    /// `src + dst * a`: depth of field's layers over the light it keeps.
    Keep,
    /// `src * a + dst * (1 - a)`, the target's alpha replaced by the source's (the UI's).
    Ui,
    /// `src + dst` (text coverage added up).
    Add,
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
    use d11::{CULL_BACK as BACK, CULL_FRONT as FRONT, CULL_NONE as NONE};
    let f = |vs, ps, layout, cull, depth, blend, target| Fixed { vs, ps, layout, cull, depth, blend, target };
    let (light, color) = (Some(LIGHT_FORMAT), Some(COLOR_FORMAT));
    match p {
        Pso::SunZone => f("vs_sun_shadow", None, Layout::Scene, NONE, Depth::Write, Blend::None, None),
        Pso::SpotTile => f("vs_shadow", None, Layout::Scene, NONE, Depth::Write, Blend::None, None),
        Pso::SunCells => {
            f("vs_sun_shadow", Some("ps_shadow_cells"), Layout::Scene, NONE, Depth::Write, Blend::None, None)
        }
        Pso::SpotCells => f("vs_shadow", Some("ps_shadow_cells"), Layout::Scene, NONE, Depth::Write, Blend::None, None),
        Pso::Prepass => f("vs_depth", None, Layout::Scene, BACK, Depth::Write, Blend::None, None),
        Pso::Mask => {
            f("vs_scene", Some("ps_shadow_mask"), Layout::Scene, BACK, Depth::Equal, Blend::None, Some(MASK_FORMAT))
        }
        Pso::Lit => f("vs_scene", Some("ps_lit"), Layout::Scene, BACK, Depth::Write, Blend::None, light),
        Pso::Textured => f("vs_textured", Some("ps_textured"), Layout::Scene, BACK, Depth::Write, Blend::None, light),
        Pso::LitEqual => f("vs_scene", Some("ps_lit"), Layout::Scene, BACK, Depth::Equal, Blend::None, light),
        Pso::TexturedEqual => {
            f("vs_textured", Some("ps_textured"), Layout::Scene, BACK, Depth::Equal, Blend::None, light)
        }
        Pso::Debug => f("vs_scene", Some("ps_debug"), Layout::Scene, BACK, Depth::Write, Blend::None, color),
        Pso::Sky => f("vs_full", Some("ps_sky"), Layout::None, NONE, Depth::Empty, Blend::None, light),
        Pso::SeeLitInside => f("vs_scene", Some("ps_lit_see"), Layout::Scene, FRONT, Depth::Test, Blend::Over, light),
        Pso::SeeLit => f("vs_scene", Some("ps_lit_see"), Layout::Scene, BACK, Depth::Test, Blend::Over, light),
        Pso::SeeTexturedInside => {
            f("vs_textured", Some("ps_textured_see"), Layout::Scene, FRONT, Depth::Test, Blend::Over, light)
        }
        Pso::SeeTextured => {
            f("vs_textured", Some("ps_textured_see"), Layout::Scene, BACK, Depth::Test, Blend::Over, light)
        }
        Pso::Particles => {
            f("vs_particle", Some("ps_particle"), Layout::Particles, NONE, Depth::Off, Blend::Premultiplied, light)
        }
        Pso::Tone => f("vs_full", Some("ps_tone"), Layout::None, NONE, Depth::Off, Blend::None, color),
        Pso::Fxaa => f("vs_full", Some("ps_fxaa"), Layout::None, NONE, Depth::Off, Blend::None, color),
        Pso::Copy => f("vs_full", Some("ps_copy"), Layout::None, NONE, Depth::Off, Blend::None, color),
        Pso::Ao => f("vs_full", Some("ps_ao"), Layout::None, NONE, Depth::Off, Blend::None, Some(MASK_FORMAT)),
        Pso::AoBlur => f("vs_full", Some("ps_ao_blur"), Layout::None, NONE, Depth::Off, Blend::None, Some(MASK_FORMAT)),
        Pso::Contact => {
            f("vs_full", Some("ps_contact"), Layout::None, NONE, Depth::Off, Blend::Multiply, Some(MASK_FORMAT))
        }
        Pso::ContactView => {
            f("vs_full", Some("ps_contact"), Layout::None, NONE, Depth::Off, Blend::None, Some(MASK_FORMAT))
        }
        Pso::Casters => {
            f("vs_casters", Some("ps_casters"), Layout::Scene, BACK, Depth::Equal, Blend::None, Some(MASK_FORMAT))
        }
        Pso::DebugEqual => f("vs_scene", Some("ps_debug"), Layout::Scene, BACK, Depth::Equal, Blend::None, color),
        Pso::SunZoneCut => {
            f("vs_sun_shadow_cut", Some("ps_shadow_cut"), Layout::Scene, NONE, Depth::Write, Blend::None, None)
        }
        Pso::SpotTileCut => {
            f("vs_shadow_cut", Some("ps_shadow_cut"), Layout::Scene, NONE, Depth::Write, Blend::None, None)
        }
        Pso::PrepassCut => f("vs_textured", Some("ps_cut"), Layout::Scene, BACK, Depth::Write, Blend::None, None),
        Pso::TexturedCut => {
            f("vs_textured", Some("ps_textured_cut"), Layout::Scene, BACK, Depth::Write, Blend::None, light)
        }
        Pso::TexturedCutEqual => {
            f("vs_textured", Some("ps_textured_cut"), Layout::Scene, BACK, Depth::Equal, Blend::None, light)
        }
        Pso::DebugCut => f("vs_textured", Some("ps_debug_cut"), Layout::Scene, BACK, Depth::Write, Blend::None, color),
        Pso::DebugCutEqual => {
            f("vs_textured", Some("ps_debug_cut"), Layout::Scene, BACK, Depth::Equal, Blend::None, color)
        }
        Pso::TaaResolve => f("vs_full", Some("ps_taa_resolve"), Layout::None, NONE, Depth::Off, Blend::None, light),
        Pso::TaaSharpen => f("vs_full", Some("ps_taa_sharpen"), Layout::None, NONE, Depth::Off, Blend::None, light),
        // One texel: the frame's focus distance.
        Pso::DofFocus => {
            f("vs_full", Some("ps_dof_focus"), Layout::None, NONE, Depth::Off, Blend::None, Some(FOCUS_FORMAT))
        }
        Pso::DofSetup => f("vs_full", Some("ps_dof_setup"), Layout::None, NONE, Depth::Off, Blend::None, light),
        Pso::DofTiles => f("vs_full", Some("ps_dof_tiles"), Layout::None, NONE, Depth::Off, Blend::None, light),
        // Two targets of the light's format (`make`).
        Pso::DofGather => f("vs_full", Some("ps_dof_gather"), Layout::None, NONE, Depth::Off, Blend::None, light),
        Pso::DofCombine => f("vs_full", Some("ps_dof_combine"), Layout::None, NONE, Depth::Off, Blend::Keep, light),
    }
}

/// The particles' inputs: slot 0 a corner, slot 1 one sprite per instance (`gpu::particles`).
fn particle_elements() -> [InputElementDesc; 5] {
    let instance = |name: &'static [u8], offset| InputElementDesc {
        input_slot_class: d11::INPUT_PER_INSTANCE,
        instance_data_step_rate: 1,
        ..element(name, 0, d11::FORMAT_R32G32B32A32_FLOAT, 1, offset)
    };
    [
        element(b"CORNER\0", 0, d11::FORMAT_R32G32_FLOAT, 0, 0),
        instance(b"PLACE\0", 0),
        instance(b"AXES\0", 16),
        instance(b"COLOR\0", 32),
        instance(b"SOFT\0", 48),
    ]
}

/// The scene's inputs: slot 0 the mesh's vertices, slot 1 each instance's
/// object number (its row is read from t96, `gpu::objects`), slot 2 UVs.
fn scene_elements() -> [InputElementDesc; 4] {
    [
        element(b"POSITION\0", 0, d11::FORMAT_R32G32B32_FLOAT, 0, 0),
        element(b"NORMAL\0", 0, d11::FORMAT_R32G32B32_FLOAT, 0, 12),
        element(b"TEXCOORD\0", 0, d11::FORMAT_R32G32_FLOAT, UV_SLOT, 0),
        object_element(),
    ]
}

/// Makes pass `p`'s pipeline state.
pub fn make(device: &Device, root: &RootSignature, p: Pso) -> Result<PipelineState, String> {
    let f = fixed(p);
    let (scene, particles) = (scene_elements(), particle_elements());
    let input: &[InputElementDesc] = match f.layout {
        Layout::None => &[],
        Layout::Scene => &scene,
        Layout::Particles => &particles,
    };
    // Depth of field's gather writes its far and near layers at once.
    let two = [f.target.unwrap_or(0); 2];
    let targets: &[u32] = match &f.target {
        Some(_) if p == Pso::DofGather => &two,
        Some(t) => std::slice::from_ref(t),
        None => &[],
    };
    let desc = Desc { vs: f.vs, ps: f.ps, input, cull: f.cull, depth: f.depth, blend: f.blend, targets };
    build(device, root, &desc).map_err(|e| format!("{e} (pass {p:?})"))
}

/// A graphics pipeline's fixed settings, for passes outside [`Pso`] (`ui.rs`, `views.rs`).
pub(super) struct Desc<'a> {
    pub vs: &'static str,
    pub ps: Option<&'static str>,
    pub input: &'a [InputElementDesc],
    pub cull: u32,
    pub depth: Depth,
    pub blend: Blend,
    /// The color targets' formats, in order (the same blend on each).
    pub targets: &'a [u32],
}

/// Makes a graphics pipeline state from `f`.
pub(super) fn build(device: &Device, root: &RootSignature, f: &Desc) -> Result<PipelineState, String> {
    let input = f.input;
    let keep = d11::STENCIL_OP_KEEP;
    let faces = [keep, keep, keep, d11::COMPARISON_ALWAYS, keep, keep, keep, d11::COMPARISON_ALWAYS];
    let (enable, write, func) = match f.depth {
        Depth::Off => (0, 0, d11::COMPARISON_ALWAYS),
        Depth::Write => (1, 1, d11::COMPARISON_LESS),
        Depth::Equal => (1, 0, d11::COMPARISON_EQUAL),
        Depth::Test => (1, 0, d11::COMPARISON_LESS),
        Depth::Empty => (1, 0, d11::COMPARISON_LESS_EQUAL),
    };
    let mut blend = [TargetBlend { write_mask: d11::COLOR_WRITE_ALL, ..Default::default() }; 8];
    let one = (d11::BLEND_ONE, d11::BLEND_ZERO);
    let (src, dest, src_alpha, dest_alpha) = match f.blend {
        Blend::None => (one.0, one.1, one.0, one.1),
        Blend::Over => (d11::BLEND_SRC_ALPHA, d11::BLEND_INV_SRC_ALPHA, d11::BLEND_ZERO, d11::BLEND_ONE),
        Blend::Premultiplied => (d11::BLEND_ONE, d11::BLEND_INV_SRC_ALPHA, d11::BLEND_ZERO, d11::BLEND_ONE),
        Blend::Multiply => (d11::BLEND_ZERO, d11::BLEND_SRC_COLOR, d11::BLEND_ZERO, d11::BLEND_ONE),
        Blend::Keep => (d11::BLEND_ONE, d11::BLEND_SRC_ALPHA, d11::BLEND_ZERO, d11::BLEND_ONE),
        Blend::Ui => (d11::BLEND_SRC_ALPHA, d11::BLEND_INV_SRC_ALPHA, d11::BLEND_ONE, d11::BLEND_ZERO),
        Blend::Add => (d11::BLEND_ONE, d11::BLEND_ONE, d11::BLEND_ONE, d11::BLEND_ONE),
    };
    blend[0] = TargetBlend {
        blend_enable: (f.blend != Blend::None) as i32,
        src,
        dest,
        op: d11::BLEND_OP_ADD,
        src_alpha,
        dest_alpha,
        op_alpha: d11::BLEND_OP_ADD,
        logic_op: 4, // D3D12_LOGIC_OP_NOOP, unused
        ..blend[0]
    };
    let mut target_formats = [0; 8];
    target_formats[..f.targets.len()].copy_from_slice(f.targets);
    // Every pass with a depth test binds the scene's depth or a shadow map; the rest bind none.
    let depth_format = if f.depth == Depth::Off { 0 } else { DEPTH_FORMAT };
    let desc = GraphicsDesc {
        root: root.0.as_raw(),
        vs: Bytecode::of(bytecode(f.vs)),
        ps: f.ps.map_or(Bytecode::NONE, |ps| Bytecode::of(bytecode(ps))),
        ds: Bytecode::NONE,
        hs: Bytecode::NONE,
        gs: Bytecode::NONE,
        stream_output: [0; 4],
        alpha_to_coverage: 0,
        independent_blend: 0,
        blend,
        sample_mask: u32::MAX,
        rasterizer: Rasterizer {
            fill: d11::FILL_SOLID,
            cull: f.cull,
            front_counter_clockwise: 1,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip: 1,
            multisample: 0,
            antialiased_line: 0,
            forced_sample_count: 0,
            conservative: 0,
        },
        depth: DepthStencil {
            depth_enable: enable,
            depth_write_mask: write,
            depth_func: func,
            stencil_enable: 0,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            faces,
        },
        input: if input.is_empty() { std::ptr::null() } else { input.as_ptr() },
        input_count: input.len() as u32,
        input_pad: 0,
        strip_cut: 0,
        topology: TOPOLOGY_TYPE_TRIANGLE,
        target_count: f.targets.len() as u32,
        target_formats,
        depth_format,
        sample_count: 1,
        sample_quality: 0,
        node_mask: 0,
        cached: [0; 2],
        flags: 0,
    };
    device.graphics_pipeline(&desc)
}

/// Every pipeline state on the shared root signature: made up front by
/// [`Pipelines::warm`] (`warm.rs`), or the first time one is used.
pub struct Pipelines {
    pub root: RootSignature,
    pub(super) made: [Option<PipelineState>; PSO_COUNT],
    /// The passes over the output (`ui.rs`).
    pub(super) ui: [Option<PipelineState>; super::ui::PASSES],
    /// The per-pixel outputs' passes (`outputs.rs`).
    pub(super) outputs: [Option<PipelineState>; super::outputs::PASSES],
    /// Compute shaders' pipeline states by entry point.
    pub(super) computes: Vec<(&'static str, PipelineState)>,
    /// The ray tracing passes', each taken by its pass (`warm.rs`).
    pub(super) traced: super::warm::Traced,
}

impl Pipelines {
    pub fn new(device: &Device) -> Result<Pipelines, String> {
        let (made, ui, outputs) =
            (std::array::from_fn(|_| None), std::array::from_fn(|_| None), std::array::from_fn(|_| None));
        let (computes, traced) = (Vec::new(), Default::default());
        Ok(Pipelines { root: root_signature(device)?, made, ui, outputs, computes, traced })
    }

    /// Compute shader `entry`'s pipeline state on the shared root signature.
    pub fn compute(&mut self, device: &Device, entry: &'static str) -> Result<&PipelineState, String> {
        let at = match self.computes.iter().position(|(e, _)| *e == entry) {
            Some(i) => i,
            None => {
                let pso = make_compute(device, &self.root, entry)?;
                self.computes.push((entry, pso));
                self.computes.len() - 1
            }
        };
        Ok(&self.computes[at].1)
    }

    pub fn get(&mut self, device: &Device, p: Pso) -> Result<&PipelineState, String> {
        let slot = &mut self.made[p as usize];
        if slot.is_none() {
            *slot = Some(make(device, &self.root, p)?);
        }
        Ok(slot.as_ref().expect("made above"))
    }
}

/// Compute shader `entry`'s pipeline state on `root`.
pub fn make_compute(device: &Device, root: &RootSignature, entry: &'static str) -> Result<PipelineState, String> {
    device.compute_pipeline(root, bytecode(entry)).map_err(|e| format!("{e} ({entry})"))
}
