//! Everything the passes bind that never changes: the compiled shaders
//! (from `shaders.hlsl`), vertex layouts, rasterizer and depth states, and
//! the two constant buffers. Made once per device.

use crate::sys::compiler::compile;
use crate::sys::d3d11::*;
use std::ffi::c_char;

const SOURCE: &str = include_str!("shaders.hlsl");

/// Bytes per scene vertex: position then normal, 3 floats each.
pub const SCENE_STRIDE: u32 = 24;
/// Bytes per overlay vertex: clip position (4 floats) then color (3 floats).
pub const OVERLAY_STRIDE: u32 = 28;

pub struct Pipeline {
    pub vs_scene: VertexShader,
    pub vs_shadow: VertexShader,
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
    pub object: Buffer,
}

impl Pipeline {
    pub fn new(device: &Device, frame_bytes: usize, object_bytes: usize) -> Result<Self, String> {
        let vs = |entry: &str| compile(SOURCE, "shaders.hlsl", entry, "vs_5_0");
        let ps = |entry: &str| device.pixel_shader(&compile(SOURCE, "shaders.hlsl", entry, "ps_5_0")?);
        let (scene_code, overlay_code) = (vs("vs_scene")?, vs("vs_overlay")?);
        let scene_elements =
            [element(b"POSITION\0", FORMAT_R32G32B32_FLOAT, 0), element(b"NORMAL\0", FORMAT_R32G32B32_FLOAT, 12)];
        let overlay_elements =
            [element(b"POSITION\0", FORMAT_R32G32B32A32_FLOAT, 0), element(b"COLOR\0", FORMAT_R32G32B32_FLOAT, 16)];
        Ok(Pipeline {
            vs_scene: device.vertex_shader(&scene_code)?,
            vs_shadow: device.vertex_shader(&vs("vs_shadow")?)?,
            vs_full: device.vertex_shader(&vs("vs_full")?)?,
            vs_overlay: device.vertex_shader(&overlay_code)?,
            ps_lit: ps("ps_lit")?,
            ps_debug: ps("ps_debug")?,
            ps_sky: ps("ps_sky")?,
            ps_fxaa: ps("ps_fxaa")?,
            ps_copy: ps("ps_copy")?,
            ps_overlay: ps("ps_overlay")?,
            scene_layout: device.input_layout(&scene_elements, &scene_code)?,
            overlay_layout: device.input_layout(&overlay_elements, &overlay_code)?,
            cull_back: device.rasterizer_state(&rasterizer(CULL_BACK))?,
            cull_none: device.rasterizer_state(&rasterizer(CULL_NONE))?,
            depth_write: device.depth_state(&depth(true, DEPTH_WRITE_ALL, COMPARISON_LESS))?,
            depth_empty: device.depth_state(&depth(true, DEPTH_WRITE_ZERO, COMPARISON_LESS_EQUAL))?,
            depth_off: device.depth_state(&depth(false, DEPTH_WRITE_ZERO, COMPARISON_ALWAYS))?,
            frame: constant_buffer(device, frame_bytes)?,
            object: constant_buffer(device, object_bytes)?,
        })
    }
}

fn element(name: &'static [u8], format: u32, offset: u32) -> InputElementDesc {
    InputElementDesc {
        semantic_name: name.as_ptr() as *const c_char,
        semantic_index: 0,
        format,
        input_slot: 0,
        aligned_byte_offset: offset,
        input_slot_class: 0,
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

/// A constant buffer the CPU rewrites every frame or draw.
fn constant_buffer(device: &Device, bytes: usize) -> Result<Buffer, String> {
    let desc = BufferDesc {
        byte_width: bytes as u32,
        usage: USAGE_DYNAMIC,
        bind_flags: BIND_CONSTANT_BUFFER,
        cpu_access_flags: CPU_ACCESS_WRITE,
        ..Default::default()
    };
    device.buffer(&desc, None)
}
