//! The shaders' bytecode (from `shaders.hlsl`, compiled when lumel is
//! built: see `build.rs`) and the vertex layouts' elements and strides.

use crate::sys::d3d12::{InputElementDesc, INPUT_PER_INSTANCE, INPUT_PER_VERTEX};
use crate::sys::dxgi::FORMAT_R32_UINT;
use std::ffi::c_char;

/// The bytecode of one entry point of `shaders.hlsl`, compiled by `build.rs`.
macro_rules! shader {
    ($entry:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $entry, ".cso")).as_slice()
    };
}

/// Every shader's bytecode, by entry point name (the list in `build.rs`).
pub const SHADERS: [(&str, &[u8]); 62] = [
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
];

/// The shaders of passes with a file of their own (`OWN_FILES` in `build.rs`).
pub const OWN_SHADERS: [(&str, &[u8]); 7] = [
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

/// Bytes per overlay vertex: clip position (4 floats) then color (3 floats).
pub const OVERLAY_STRIDE: u32 = 28;
/// The vertex buffer slot of the instance buffer (slot 0 holds the mesh's vertices).
pub const INSTANCE_SLOT: u32 = 1;
/// The vertex buffer slot of a mesh's UVs (a mesh without them: one pair of zeros, stride 0).
pub const UV_SLOT: u32 = 2;
/// Bytes per UI vertex: clip position (4 floats) then color with alpha (4 floats).
pub const UI_STRIDE: u32 = 32;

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
