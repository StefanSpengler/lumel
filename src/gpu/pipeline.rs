//! Everything the passes bind that never changes: the shaders (from
//! `shaders.hlsl`, compiled when lumel is built: see `build.rs`), vertex
//! layouts, rasterizer and depth states, and the frame's constant buffer.
//! Made once per device.

use crate::sys::d3d11::*;
use std::ffi::c_char;

/// The bytecode of one entry point of `shaders.hlsl`, compiled by `build.rs`.
macro_rules! shader {
    ($entry:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $entry, ".cso")).as_slice()
    };
}

/// Every shader's bytecode, by entry point name (the list in `build.rs`).
pub const SHADERS: [(&str, &[u8]); 64] = [
    ("ps_textured_cut", shader!("ps_textured_cut")),
    ("ps_cut", shader!("ps_cut")),
    ("ps_debug_cut", shader!("ps_debug_cut")),
    ("vs_shadow_cut", shader!("vs_shadow_cut")),
    ("vs_sun_shadow_cut", shader!("vs_sun_shadow_cut")),
    ("ps_shadow_cut", shader!("ps_shadow_cut")),
    ("vs_scene", shader!("vs_scene")),
    ("vs_textured", shader!("vs_textured")),
    ("ps_textured", shader!("ps_textured")),
    ("vs_shadow", shader!("vs_shadow")),
    ("vs_sun_shadow", shader!("vs_sun_shadow")),
    ("vs_full", shader!("vs_full")),
    ("vs_overlay", shader!("vs_overlay")),
    ("ps_lit", shader!("ps_lit")),
    ("ps_debug", shader!("ps_debug")),
    ("ps_lit_see", shader!("ps_lit_see")),
    ("ps_textured_see", shader!("ps_textured_see")),
    ("ps_shadow_cells", shader!("ps_shadow_cells")),
    ("ps_sky", shader!("ps_sky")),
    ("ps_fxaa", shader!("ps_fxaa")),
    ("ps_copy", shader!("ps_copy")),
    ("ps_overlay", shader!("ps_overlay")),
    ("vs_text", shader!("vs_text")),
    ("ps_text_zero", shader!("ps_text_zero")),
    ("ps_text_add", shader!("ps_text_add")),
    ("ps_text", shader!("ps_text")),
    ("vs_ui", shader!("vs_ui")),
    ("ps_ui", shader!("ps_ui")),
    ("ps_tone", shader!("ps_tone")),
    ("cs_meter", shader!("cs_meter")),
    ("cs_adapt", shader!("cs_adapt")),
    ("vs_ui_shape", shader!("vs_ui_shape")),
    ("ps_ui_shape", shader!("ps_ui_shape")),
    ("vs_particle", shader!("vs_particle")),
    ("ps_particle", shader!("ps_particle")),
    ("vs_depth", shader!("vs_depth")),
    ("ps_shadow_mask", shader!("ps_shadow_mask")),
    ("vs_scene_motion", shader!("vs_scene_motion")),
    ("vs_textured_motion", shader!("vs_textured_motion")),
    ("ps_lit_gbuffer", shader!("ps_lit_gbuffer")),
    ("ps_textured_gbuffer", shader!("ps_textured_gbuffer")),
    ("ps_show_gbuffer", shader!("ps_show_gbuffer")),
    ("cs_sky_view", shader!("cs_sky_view")),
    ("cs_bloom_down", shader!("cs_bloom_down")),
    ("cs_bloom_up", shader!("cs_bloom_up")),
    ("cs_bloom_last", shader!("cs_bloom_last")),
    ("cs_scatter", shader!("cs_scatter")),
    ("cs_spin", shader!("cs_spin")),
    ("cs_cull_mark", shader!("cs_cull_mark")),
    ("cs_cull_blocks", shader!("cs_cull_blocks")),
    ("cs_cull_write", shader!("cs_cull_write")),
    ("cs_cull_args", shader!("cs_cull_args")),
    ("cs_occl_hiz", shader!("cs_occl_hiz")),
    ("cs_aerial", shader!("cs_aerial")),
    ("ps_ao", shader!("ps_ao")),
    ("ps_ao_blur", shader!("ps_ao_blur")),
    ("ps_contact", shader!("ps_contact")),
    ("cs_fog_light", shader!("cs_fog_light")),
    ("cs_fog_sum", shader!("cs_fog_sum")),
    ("cs_bounce_atlas", shader!("cs_bounce_atlas")),
    ("vs_casters", shader!("vs_casters")),
    ("ps_casters", shader!("ps_casters")),
    ("ps_blur_object", shader!("ps_blur_object")),
    ("vs_blur_object", shader!("vs_blur_object")),
];

/// The shaders of passes with a file of their own (`OWN_FILES` in `build.rs`).
pub const OWN_SHADERS: [(&str, &[u8]); 13] = [
    ("ps_blur_velocity", shader!("ps_blur_velocity")),
    ("ps_blur_tile_x", shader!("ps_blur_tile_x")),
    ("ps_blur_tile_y", shader!("ps_blur_tile_y")),
    ("ps_blur_near", shader!("ps_blur_near")),
    ("ps_blur_gather", shader!("ps_blur_gather")),
    ("ps_blur_copy", shader!("ps_blur_copy")),
    ("ps_taa_resolve", shader!("ps_taa_resolve")),
    ("ps_taa_sharpen", shader!("ps_taa_sharpen")),
    ("ps_dof_focus", shader!("ps_dof_focus")),
    ("ps_dof_setup", shader!("ps_dof_setup")),
    ("ps_dof_tiles", shader!("ps_dof_tiles")),
    ("ps_dof_gather", shader!("ps_dof_gather")),
    ("ps_dof_combine", shader!("ps_dof_combine")),
];

/// The bytecode of one entry point in [`SHADERS`] or [`OWN_SHADERS`].
pub fn bytecode(entry: &str) -> &'static [u8] {
    SHADERS.iter().chain(&OWN_SHADERS).find(|s| s.0 == entry).expect("every entry is in SHADERS").1
}

/// Bytes per scene vertex: position then normal, 3 floats each.
pub const SCENE_STRIDE: u32 = 24;
/// Bytes per UV in a mesh's UV stream (2 floats).
pub const UV_STRIDE: u32 = 8;
/// Bytes per overlay vertex: clip position (4 floats) then color (3 floats).
pub const OVERLAY_STRIDE: u32 = 28;
/// The vertex buffer slot of the instance buffer (slot 0 holds the mesh's vertices).
pub const INSTANCE_SLOT: u32 = 1;
/// The vertex buffer slot of a mesh's UVs (a mesh without them: one pair of zeros, stride 0).
pub const UV_SLOT: u32 = 2;

pub struct Pipeline {
    pub vs_scene: VertexShader,
    /// Objects showing an image (or the missing checker): `vs_textured` and `ps_textured`.
    pub vs_textured: VertexShader,
    pub ps_textured: PixelShader,
    pub vs_shadow: VertexShader,
    /// The sun's zones on its fixed grid (`gpu::sun_shadows`).
    pub vs_sun_shadow: VertexShader,
    pub vs_full: VertexShader,
    pub vs_overlay: VertexShader,
    pub ps_lit: PixelShader,
    pub ps_debug: PixelShader,
    pub ps_sky: PixelShader,
    pub ps_fxaa: PixelShader,
    pub ps_copy: PixelShader,
    pub ps_overlay: PixelShader,
    pub scene_layout: InputLayout,
    pub overlay_layout: InputLayout,
    /// Back faces culled; counter-clockwise triangles face the viewer (the engine's winding).
    pub cull_back: RasterizerState,
    pub cull_none: RasterizerState,
    /// Nearer wins and is written (geometry, shadows).
    pub depth_write: DepthState,
    /// Draws only where nothing was drawn yet, writes nothing (the sky at the far plane).
    pub depth_empty: DepthState,
    pub depth_off: DepthState,
    pub frame: Buffer,
    /// UI rectangles (`gpu/ui.rs`): their shaders, layout and alpha blending.
    pub ui: UiPipeline,
    /// See-through objects and lighter shadows (`render::translucent`).
    pub see: SeePipeline,
    /// Cutouts' alpha-testing shaders (`gpu/cutout.rs`).
    pub cut: super::cutout::CutPipeline,
}

/// What the see-through pass and the lighter shadows bind.
pub struct SeePipeline {
    pub ps_lit: PixelShader,
    pub ps_textured: PixelShader,
    /// Writes a caster's depth only on the pattern cells its shadow covers.
    pub ps_cells: PixelShader,
    /// Front faces culled: an object's inside, drawn first.
    pub cull_front: RasterizerState,
    /// Nearer passes, nothing is written: see-through objects never hide each other.
    pub depth_test: DepthState,
    /// `src * a + dst * (1 - a)` on the light; its alpha is kept.
    pub over: BlendState,
    /// The `Draw` constants (b4): opacity, shadow cells; rewritten per draw.
    pub draw: Buffer,
}

/// The constant buffer slot of [`SeePipeline::draw`].
pub const DRAW_SLOT: u32 = 4;

impl SeePipeline {
    fn new(device: &Device, code: impl Fn(&str) -> &'static [u8]) -> Result<Self, String> {
        let target = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_SRC_ALPHA,
            dest_blend: BLEND_INV_SRC_ALPHA,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ZERO,
            dest_blend_alpha: BLEND_ONE,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut desc = BlendDesc::default();
        desc.render_target[0] = target;
        Ok(SeePipeline {
            ps_lit: device.pixel_shader(code("ps_lit_see"))?,
            ps_textured: device.pixel_shader(code("ps_textured_see"))?,
            ps_cells: device.pixel_shader(code("ps_shadow_cells"))?,
            cull_front: device.rasterizer_state(&rasterizer(CULL_FRONT))?,
            depth_test: device.depth_state(&depth(true, DEPTH_WRITE_ZERO, COMPARISON_LESS))?,
            over: device.blend_state(&desc)?,
            draw: constant_buffer(device, 16)?,
        })
    }
}

/// What the UI pass binds.
pub struct UiPipeline {
    pub vs: VertexShader,
    pub ps: PixelShader,
    pub layout: InputLayout,
    /// `src * a + dst * (1 - a)` on the color; the picture's alpha is not used.
    pub blend: BlendState,
}

/// Bytes per UI vertex: clip position (4 floats) then color with alpha (4 floats).
pub const UI_STRIDE: u32 = 32;

impl UiPipeline {
    fn new(device: &Device, code: impl Fn(&str) -> &'static [u8]) -> Result<Self, String> {
        let elements = [
            element(b"POSITION\0", 0, FORMAT_R32G32B32A32_FLOAT, 0, 0),
            element(b"COLOR\0", 0, FORMAT_R32G32B32A32_FLOAT, 0, 16),
        ];
        let target = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_SRC_ALPHA,
            dest_blend: BLEND_INV_SRC_ALPHA,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ONE,
            dest_blend_alpha: BLEND_ZERO,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut desc = BlendDesc::default();
        desc.render_target[0] = target;
        Ok(UiPipeline {
            vs: device.vertex_shader(code("vs_ui"))?,
            ps: device.pixel_shader(code("ps_ui"))?,
            layout: device.input_layout(&elements, code("vs_ui"))?,
            blend: device.blend_state(&desc)?,
        })
    }
}

impl Pipeline {
    pub fn new(device: &Device, frame_bytes: usize) -> Result<Self, String> {
        let code = bytecode;
        let vs = |entry: &str| device.vertex_shader(code(entry));
        let ps = |entry: &str| device.pixel_shader(code(entry));
        // Slot 0: the mesh's vertices. Slot 1: each instance's object number
        // (its row is read from `objects.rs`'s buffer). Slot 2: UVs.
        let vertex = |name: &'static [u8], format, offset| element(name, 0, format, 0, offset);
        let scene_elements = [
            vertex(b"POSITION\0", FORMAT_R32G32B32_FLOAT, 0),
            vertex(b"NORMAL\0", FORMAT_R32G32B32_FLOAT, 12),
            element(b"TEXCOORD\0", 0, FORMAT_R32G32_FLOAT, UV_SLOT, 0),
            object_element(),
        ];
        let overlay_elements =
            [vertex(b"POSITION\0", FORMAT_R32G32B32A32_FLOAT, 0), vertex(b"COLOR\0", FORMAT_R32G32B32_FLOAT, 16)];
        Ok(Pipeline {
            vs_scene: vs("vs_scene")?,
            vs_textured: vs("vs_textured")?,
            ps_textured: ps("ps_textured")?,
            vs_shadow: vs("vs_shadow")?,
            vs_sun_shadow: vs("vs_sun_shadow")?,
            vs_full: vs("vs_full")?,
            vs_overlay: vs("vs_overlay")?,
            ps_lit: ps("ps_lit")?,
            ps_debug: ps("ps_debug")?,
            ps_sky: ps("ps_sky")?,
            ps_fxaa: ps("ps_fxaa")?,
            ps_copy: ps("ps_copy")?,
            ps_overlay: ps("ps_overlay")?,
            // vs_textured reads every element (vs_scene and vs_shadow a part of them).
            scene_layout: device.input_layout(&scene_elements, code("vs_textured"))?,
            overlay_layout: device.input_layout(&overlay_elements, code("vs_overlay"))?,
            cull_back: device.rasterizer_state(&rasterizer(CULL_BACK))?,
            cull_none: device.rasterizer_state(&rasterizer(CULL_NONE))?,
            depth_write: device.depth_state(&depth(true, DEPTH_WRITE_ALL, COMPARISON_LESS))?,
            depth_empty: device.depth_state(&depth(true, DEPTH_WRITE_ZERO, COMPARISON_LESS_EQUAL))?,
            depth_off: device.depth_state(&depth(false, DEPTH_WRITE_ZERO, COMPARISON_ALWAYS))?,
            frame: constant_buffer(device, frame_bytes)?,
            ui: UiPipeline::new(device, code)?,
            see: SeePipeline::new(device, code)?,
            cut: super::cutout::CutPipeline::new(device)?,
        })
    }
}

/// The per-instance object number (`OBJECT`, a whole number) in the instance slot.
pub fn object_element() -> InputElementDesc {
    InputElementDesc {
        input_slot_class: INPUT_PER_INSTANCE,
        instance_data_step_rate: 1,
        ..element(b"OBJECT\0", 0, FORMAT_R32_UINT, INSTANCE_SLOT, 0)
    }
}

/// A per-vertex input element; `name` ends with a NUL byte.
pub fn element(name: &'static [u8], index: u32, format: u32, slot: u32, offset: u32) -> InputElementDesc {
    InputElementDesc {
        semantic_name: name.as_ptr() as *const c_char,
        semantic_index: index,
        format,
        input_slot: slot,
        aligned_byte_offset: offset,
        input_slot_class: INPUT_PER_VERTEX,
        instance_data_step_rate: 0,
    }
}

fn rasterizer(cull: u32) -> RasterizerDesc {
    RasterizerDesc {
        fill_mode: FILL_SOLID,
        cull_mode: cull,
        front_counter_clockwise: 1,
        depth_clip_enable: 1,
        ..Default::default()
    }
}

fn depth(enable: bool, write: u32, func: u32) -> DepthStencilDesc {
    let keep = StencilOpDesc {
        fail_op: STENCIL_OP_KEEP,
        depth_fail_op: STENCIL_OP_KEEP,
        pass_op: STENCIL_OP_KEEP,
        func: COMPARISON_ALWAYS,
    };
    DepthStencilDesc {
        depth_enable: enable as i32,
        depth_write_mask: write,
        depth_func: func,
        stencil_enable: 0,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: keep,
        back_face: keep,
    }
}

/// A constant buffer the CPU rewrites every frame.
pub fn constant_buffer(device: &Device, bytes: usize) -> Result<Buffer, String> {
    let desc = BufferDesc {
        byte_width: bytes as u32,
        usage: USAGE_DYNAMIC,
        bind_flags: BIND_CONSTANT_BUFFER,
        cpu_access_flags: CPU_ACCESS_WRITE,
        ..Default::default()
    };
    device.buffer(&desc, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::compiler::compile;

    #[test]
    fn the_built_shaders_are_what_the_source_compiles_to() {
        // build.rs and sys::compiler must use the same compiler and flags.
        let source = include_str!("shaders.hlsl");
        for (entry, code) in SHADERS {
            let target = match &entry[..3] {
                "vs_" => "vs_5_0",
                "cs_" => "cs_5_0",
                _ => "ps_5_0",
            };
            let fresh = compile(source, "shaders.hlsl", entry, target).unwrap();
            assert!(fresh == code, "{entry}: the built bytecode differs from compiling shaders.hlsl now");
        }
    }
}
