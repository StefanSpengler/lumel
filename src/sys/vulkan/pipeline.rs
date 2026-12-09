//! Shader modules, pipeline layouts, and compute and graphics pipelines
//! (with dynamic rendering: no render pass objects) (`vulkan_core.h`).

use super::{Bool, Handle};
use std::ffi::{c_char, c_void};

pub const ST_SHADER_MODULE_CREATE_INFO: u32 = 16;
pub const ST_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
pub const ST_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO: u32 = 19;
pub const ST_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO: u32 = 20;
pub const ST_PIPELINE_VIEWPORT_STATE_CREATE_INFO: u32 = 22;
pub const ST_PIPELINE_RASTERIZATION_STATE_CREATE_INFO: u32 = 23;
pub const ST_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO: u32 = 24;
pub const ST_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO: u32 = 25;
pub const ST_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO: u32 = 26;
pub const ST_PIPELINE_DYNAMIC_STATE_CREATE_INFO: u32 = 27;
pub const ST_GRAPHICS_PIPELINE_CREATE_INFO: u32 = 28;
pub const ST_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
pub const ST_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
pub const ST_PIPELINE_RENDERING_CREATE_INFO: u32 = 1_000_044_002;

// VkPrimitiveTopology.
pub const TOPOLOGY_LINE_LIST: u32 = 1;
pub const TOPOLOGY_TRIANGLE_LIST: u32 = 3;
pub const TOPOLOGY_TRIANGLE_STRIP: u32 = 4;
// VkCullModeFlags, VkFrontFace.
pub const CULL_NONE: u32 = 0;
pub const CULL_FRONT: u32 = 1;
pub const CULL_BACK: u32 = 2;
pub const FRONT_COUNTER_CLOCKWISE: u32 = 0;
pub const FRONT_CLOCKWISE: u32 = 1;
// VkCompareOp.
pub const COMPARE_NEVER: u32 = 0;
pub const COMPARE_LESS: u32 = 1;
pub const COMPARE_EQUAL: u32 = 2;
pub const COMPARE_LESS_OR_EQUAL: u32 = 3;
pub const COMPARE_GREATER: u32 = 4;
pub const COMPARE_ALWAYS: u32 = 7;
// VkBlendFactor, VkBlendOp.
pub const BLEND_ZERO: u32 = 0;
pub const BLEND_ONE: u32 = 1;
pub const BLEND_SRC_COLOR: u32 = 2;
pub const BLEND_ONE_MINUS_SRC_COLOR: u32 = 3;
pub const BLEND_DST_COLOR: u32 = 4;
pub const BLEND_SRC_ALPHA: u32 = 6;
pub const BLEND_ONE_MINUS_SRC_ALPHA: u32 = 7;
pub const BLEND_OP_ADD: u32 = 0;
pub const BLEND_OP_MIN: u32 = 3;
pub const BLEND_OP_MAX: u32 = 4;
pub const COLOR_WRITE_ALL: u32 = 0xf;
// VkDynamicState.
pub const DYNAMIC_VIEWPORT: u32 = 0;
pub const DYNAMIC_SCISSOR: u32 = 1;
pub const DYNAMIC_DEPTH_BIAS: u32 = 3;
/// Core in 1.3: vertex buffer strides set with `vkCmdBindVertexBuffers2` (a mesh without UVs reads one pair, stride 0).
pub const DYNAMIC_VERTEX_INPUT_BINDING_STRIDE: u32 = 1_000_267_005;
pub const INPUT_RATE_VERTEX: u32 = 0;
pub const INPUT_RATE_INSTANCE: u32 = 1;

#[repr(C)]
pub struct ShaderModuleCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub code_size: usize,
    pub code: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PushConstantRange {
    pub stages: u32,
    pub offset: u32,
    pub size: u32,
}

#[repr(C)]
pub struct PipelineLayoutCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub set_layout_count: u32,
    pub set_layouts: *const Handle,
    pub push_range_count: u32,
    pub push_ranges: *const PushConstantRange,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PipelineShaderStageCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub stage: u32,
    pub module: Handle,
    pub name: *const c_char,
    pub specialization: *const c_void,
}

impl PipelineShaderStageCreateInfo {
    pub fn new(stage: u32, module: Handle, name: &std::ffi::CStr) -> Self {
        PipelineShaderStageCreateInfo {
            s_type: ST_PIPELINE_SHADER_STAGE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            stage,
            module,
            name: name.as_ptr(),
            specialization: std::ptr::null(),
        }
    }
}

#[repr(C)]
pub struct ComputePipelineCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub stage: PipelineShaderStageCreateInfo,
    pub layout: Handle,
    pub base_pipeline: Handle,
    pub base_index: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VertexInputBindingDescription {
    pub binding: u32,
    pub stride: u32,
    pub input_rate: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VertexInputAttributeDescription {
    pub location: u32,
    pub binding: u32,
    pub format: u32,
    pub offset: u32,
}

#[repr(C)]
pub struct PipelineVertexInputStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub binding_count: u32,
    pub bindings: *const VertexInputBindingDescription,
    pub attribute_count: u32,
    pub attributes: *const VertexInputAttributeDescription,
}

#[repr(C)]
pub struct PipelineInputAssemblyStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub topology: u32,
    pub primitive_restart: Bool,
}

#[repr(C)]
pub struct PipelineViewportStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub viewport_count: u32,
    pub viewports: *const c_void,
    pub scissor_count: u32,
    pub scissors: *const c_void,
}

#[repr(C)]
pub struct PipelineRasterizationStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub depth_clamp: Bool,
    pub discard: Bool,
    pub polygon_mode: u32,
    pub cull_mode: u32,
    pub front_face: u32,
    pub depth_bias: Bool,
    pub depth_bias_constant: f32,
    pub depth_bias_clamp: f32,
    pub depth_bias_slope: f32,
    pub line_width: f32,
}

#[repr(C)]
pub struct PipelineMultisampleStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub samples: u32,
    pub sample_shading: Bool,
    pub min_sample_shading: f32,
    pub sample_mask: *const u32,
    pub alpha_to_coverage: Bool,
    pub alpha_to_one: Bool,
}

/// `VkStencilOpState`: fail, pass, depth fail, compare, masks, reference.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StencilOpState(pub [u32; 7]);

#[repr(C)]
pub struct PipelineDepthStencilStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub depth_test: Bool,
    pub depth_write: Bool,
    pub compare: u32,
    pub bounds_test: Bool,
    pub stencil_test: Bool,
    pub front: StencilOpState,
    pub back: StencilOpState,
    pub min_bounds: f32,
    pub max_bounds: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct PipelineColorBlendAttachmentState {
    pub enable: Bool,
    pub src_color: u32,
    pub dst_color: u32,
    pub color_op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub alpha_op: u32,
    pub write_mask: u32,
}

#[repr(C)]
pub struct PipelineColorBlendStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub logic_op_enable: Bool,
    pub logic_op: u32,
    pub attachment_count: u32,
    pub attachments: *const PipelineColorBlendAttachmentState,
    pub constants: [f32; 4],
}

#[repr(C)]
pub struct PipelineDynamicStateCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub count: u32,
    pub states: *const u32,
}

#[repr(C)]
pub struct PipelineRenderingCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub view_mask: u32,
    pub color_count: u32,
    pub color_formats: *const u32,
    pub depth_format: u32,
    pub stencil_format: u32,
}

#[repr(C)]
pub struct GraphicsPipelineCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub stage_count: u32,
    pub stages: *const PipelineShaderStageCreateInfo,
    pub vertex_input: *const PipelineVertexInputStateCreateInfo,
    pub input_assembly: *const PipelineInputAssemblyStateCreateInfo,
    pub tessellation: *const c_void,
    pub viewport: *const PipelineViewportStateCreateInfo,
    pub rasterization: *const PipelineRasterizationStateCreateInfo,
    pub multisample: *const PipelineMultisampleStateCreateInfo,
    pub depth_stencil: *const PipelineDepthStencilStateCreateInfo,
    pub color_blend: *const PipelineColorBlendStateCreateInfo,
    pub dynamic: *const PipelineDynamicStateCreateInfo,
    pub layout: Handle,
    pub render_pass: Handle,
    pub subpass: u32,
    pub base_pipeline: Handle,
    pub base_index: i32,
}
