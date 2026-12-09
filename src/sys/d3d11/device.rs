//! Creating a Direct3D 11 device and the calls that make things with it
//! (`ID3D11Device`, slots from `d3d11.h`), plus reading the debug layer's
//! messages when the device was made with it.

use super::*;
use crate::sys::com::{check, create, Com, HResult};
use std::ffi::{c_void, CStr};
use std::ptr::null;

#[link(name = "d3d11")]
extern "system" {
    fn D3D11CreateDevice(
        adapter: *mut c_void,
        driver_type: u32,
        software: *mut c_void,
        flags: u32,
        feature_levels: *const u32,
        feature_level_count: u32,
        sdk_version: u32,
        device: *mut *mut c_void,
        feature_level: *mut u32,
        context: *mut *mut c_void,
    ) -> HResult;
}

const SDK_VERSION: u32 = 7;
const CREATE_DEVICE_DEBUG: u32 = 0x2;
const FEATURE_LEVEL_11_0: u32 = 0xb000;
const SEVERITY_ERROR: u32 = 1;
const SEVERITY_WARNING: u32 = 2;

/// Which driver draws: the graphics card, or WARP, the software rasterizer
/// built into Windows (slow, but on every PC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverType {
    Hardware = 1,
    Warp = 5,
}

/// Makes a device and its immediate context. `debug` turns on the debug
/// layer (installed with Windows' Graphics Tools), whose messages
/// [`Device::messages`] reads; it fails where the layer is missing.
pub fn create_device(driver: DriverType, debug: bool) -> Result<(Device, Context), String> {
    let (mut device, mut context, mut level) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
    let flags = if debug { CREATE_DEVICE_DEBUG } else { 0 };
    let hr = unsafe {
        D3D11CreateDevice(
            std::ptr::null_mut(),
            driver as u32,
            std::ptr::null_mut(),
            flags,
            &FEATURE_LEVEL_11_0,
            1,
            SDK_VERSION,
            &mut device,
            &mut level,
            &mut context,
        )
    };
    check(hr, &format!("making a Direct3D 11 device ({driver:?})"))?;
    let (device, context) = unsafe { (Com::from_raw(device), Com::from_raw(context)) };
    match (device, context) {
        (Some(d), Some(c)) => {
            let info = if debug { d.query(&IID_INFO_QUEUE).ok() } else { None };
            Ok((Device { com: d, info }, Context(c)))
        }
        _ => Err("Direct3D 11 gave no device".to_string()),
    }
}

#[derive(Clone)]
pub struct Device {
    pub com: Com,
    info: Option<Com>,
}

impl Device {
    /// A buffer, optionally filled from `data` (at least `desc.byte_width` bytes).
    pub fn buffer(&self, desc: &BufferDesc, data: Option<&[u8]>) -> Result<Buffer, String> {
        if data.is_some_and(|d| d.len() < desc.byte_width as usize) {
            return Err(format!(
                "CreateBuffer: {} bytes given for a {}-byte buffer",
                data.unwrap().len(),
                desc.byte_width
            ));
        }
        let init =
            data.map(|d| SubresourceData { sys_mem: d.as_ptr().cast(), sys_mem_pitch: 0, sys_mem_slice_pitch: 0 });
        let init_ptr = init.as_ref().map_or(null(), |i| i as *const SubresourceData);
        create("CreateBuffer", |out| unsafe {
            com_call!(
                self.com,
                3,
                fn(*const BufferDesc, *const SubresourceData, *mut *mut c_void) -> HResult,
                desc,
                init_ptr,
                out
            )
        })
        .map(Buffer)
    }

    /// A 2D texture, optionally filled from `data` with `pitch` bytes per row
    /// (one level, 4-byte pixels, or 1-byte for `FORMAT_R8_UINT`).
    pub fn texture2d(&self, desc: &Texture2dDesc, data: Option<(&[u8], u32)>) -> Result<Texture2d, String> {
        if let Some((d, pitch)) = data {
            // Direct3D reads `height` rows of `width` pixels from `data`; make sure they are there.
            let texel = if desc.format == FORMAT_R8_UINT { 1 } else { 4 };
            let row = desc.width as usize * texel;
            let needed = (desc.height as usize).saturating_sub(1) * pitch as usize + row;
            let known =
                [FORMAT_R8G8B8A8_UNORM, FORMAT_B8G8R8A8_UNORM, FORMAT_R32_FLOAT, FORMAT_R8_UINT, FORMAT_R8G8B8A8_UINT]
                    .contains(&desc.format);
            if !known || desc.mip_levels != 1 || desc.array_size != 1 || (pitch as usize) < row || d.len() < needed {
                return Err(format!("CreateTexture2D: the data doesn't fit a {}x{} texture", desc.width, desc.height));
            }
        }
        let init = data.map(|(d, pitch)| SubresourceData {
            sys_mem: d.as_ptr().cast(),
            sys_mem_pitch: pitch,
            sys_mem_slice_pitch: 0,
        });
        let init_ptr = init.as_ref().map_or(null(), |i| i as *const SubresourceData);
        create("CreateTexture2D", |out| unsafe {
            com_call!(
                self.com,
                5,
                fn(*const Texture2dDesc, *const SubresourceData, *mut *mut c_void) -> HResult,
                desc,
                init_ptr,
                out
            )
        })
        .map(Texture2d)
    }

    /// An immutable array of 2D textures with 4-byte texels and their mip
    /// levels, filled from `levels`: (texels, bytes per row) for each layer's
    /// mips in turn (layer 0's levels first), as Direct3D numbers subresources.
    pub fn texture_array(&self, desc: &Texture2dDesc, levels: &[(&[u8], u32)]) -> Result<Texture2d, String> {
        let count = (desc.mip_levels * desc.array_size) as usize;
        let fits = levels.iter().enumerate().all(|(i, (d, pitch))| {
            let level = i as u32 % desc.mip_levels;
            let (w, h) = ((desc.width >> level).max(1), (desc.height >> level).max(1));
            *pitch >= w * 4 && d.len() >= (h as usize - 1) * *pitch as usize + w as usize * 4
        });
        let four_bytes = [FORMAT_R8G8B8A8_UNORM_SRGB, FORMAT_R8G8B8A8_TYPELESS].contains(&desc.format);
        if levels.len() != count || !fits || !four_bytes {
            return Err(format!(
                "CreateTexture2D: the data doesn't fit a {}x{} texture array",
                desc.width, desc.height
            ));
        }
        let init: Vec<SubresourceData> = levels
            .iter()
            .map(|(d, pitch)| SubresourceData {
                sys_mem: d.as_ptr().cast(),
                sys_mem_pitch: *pitch,
                sys_mem_slice_pitch: 0,
            })
            .collect();
        create("CreateTexture2D", |out| unsafe {
            com_call!(
                self.com,
                5,
                fn(*const Texture2dDesc, *const SubresourceData, *mut *mut c_void) -> HResult,
                desc,
                init.as_ptr(),
                out
            )
        })
        .map(Texture2d)
    }

    /// A view for reading a texture in shaders; `desc` `None` takes the texture's own format.
    pub fn shader_view(&self, resource: &Com, desc: Option<&ShaderViewDesc>) -> Result<ShaderView, String> {
        let d = desc.map_or(null(), |d| d as *const ShaderViewDesc);
        create("CreateShaderResourceView", |out| unsafe {
            com_call!(
                self.com,
                7,
                fn(*mut c_void, *const ShaderViewDesc, *mut *mut c_void) -> HResult,
                resource.as_raw(),
                d,
                out
            )
        })
        .map(ShaderView)
    }

    pub fn render_view(&self, resource: &Com) -> Result<RenderView, String> {
        create("CreateRenderTargetView", |out| unsafe {
            com_call!(
                self.com,
                9,
                fn(*mut c_void, *const c_void, *mut *mut c_void) -> HResult,
                resource.as_raw(),
                null(),
                out
            )
        })
        .map(RenderView)
    }

    pub fn depth_view(&self, resource: &Com, desc: Option<&DepthViewDesc>) -> Result<DepthView, String> {
        let d = desc.map_or(null(), |d| d as *const DepthViewDesc);
        create("CreateDepthStencilView", |out| unsafe {
            com_call!(
                self.com,
                10,
                fn(*mut c_void, *const DepthViewDesc, *mut *mut c_void) -> HResult,
                resource.as_raw(),
                d,
                out
            )
        })
        .map(DepthView)
    }

    pub fn input_layout(&self, elements: &[InputElementDesc], vs_bytecode: &[u8]) -> Result<InputLayout, String> {
        create("CreateInputLayout", |out| unsafe {
            com_call!(
                self.com,
                11,
                fn(*const InputElementDesc, u32, *const c_void, usize, *mut *mut c_void) -> HResult,
                elements.as_ptr(),
                elements.len() as u32,
                vs_bytecode.as_ptr().cast(),
                vs_bytecode.len(),
                out
            )
        })
        .map(InputLayout)
    }

    pub fn vertex_shader(&self, bytecode: &[u8]) -> Result<VertexShader, String> {
        self.shader(12, "CreateVertexShader", bytecode).map(VertexShader)
    }

    pub fn pixel_shader(&self, bytecode: &[u8]) -> Result<PixelShader, String> {
        self.shader(15, "CreatePixelShader", bytecode).map(PixelShader)
    }

    fn shader(&self, slot: usize, what: &str, bytecode: &[u8]) -> Result<Com, String> {
        create(what, |out| unsafe {
            com_call!(
                self.com,
                slot,
                fn(*const c_void, usize, *const c_void, *mut *mut c_void) -> HResult,
                bytecode.as_ptr().cast(),
                bytecode.len(),
                null(),
                out
            )
        })
    }

    pub fn blend_state(&self, desc: &BlendDesc) -> Result<BlendState, String> {
        self.state(20, "CreateBlendState", desc).map(BlendState)
    }

    pub fn depth_state(&self, desc: &DepthStencilDesc) -> Result<DepthState, String> {
        self.state(21, "CreateDepthStencilState", desc).map(DepthState)
    }

    pub fn rasterizer_state(&self, desc: &RasterizerDesc) -> Result<RasterizerState, String> {
        self.state(22, "CreateRasterizerState", desc).map(RasterizerState)
    }

    pub fn sampler(&self, desc: &SamplerDesc) -> Result<Sampler, String> {
        self.state(23, "CreateSamplerState", desc).map(Sampler)
    }

    /// A GPU query (`QUERY_EVENT`, `QUERY_TIMESTAMP`, `QUERY_TIMESTAMP_DISJOINT`).
    pub fn query(&self, kind: u32) -> Result<Query, String> {
        let desc = [kind, 0u32];
        self.state(24, "CreateQuery", &desc).map(Query)
    }

    /// The Create...State calls all take one description and give one object.
    fn state<T>(&self, slot: usize, what: &str, desc: &T) -> Result<Com, String> {
        create(what, |out| unsafe {
            com_call!(self.com, slot, fn(*const T, *mut *mut c_void) -> HResult, desc as *const T, out)
        })
    }

    /// Why the device stopped working (0 if it didn't), for error messages.
    pub fn removed_reason(&self) -> HResult {
        unsafe { com_call!(self.com, 39, fn() -> HResult) }
    }

    /// Takes the debug layer's stored errors and warnings ("error: ..." /
    /// "warning: ..."), oldest first. Empty without the debug layer.
    pub fn messages(&self) -> Vec<String> {
        let Some(info) = &self.info else { return Vec::new() };
        let mut out = Vec::new();
        unsafe {
            let count = com_call!(info, 8, fn() -> u64);
            for i in 0..count {
                let mut len = 0usize;
                if com_call!(info, 5, fn(u64, *mut Message, *mut usize) -> HResult, i, std::ptr::null_mut(), &mut len)
                    < 0
                {
                    continue;
                }
                let mut storage = vec![0u64; len.div_ceil(8)];
                let msg = storage.as_mut_ptr() as *mut Message;
                if com_call!(info, 5, fn(u64, *mut Message, *mut usize) -> HResult, i, msg, &mut len) < 0 {
                    continue;
                }
                let kind = match (*msg).severity {
                    s if s <= SEVERITY_ERROR => "error",
                    SEVERITY_WARNING => "warning",
                    _ => continue,
                };
                let text = CStr::from_ptr((*msg).description).to_string_lossy();
                out.push(format!("{kind}: {text}"));
            }
            com_call!(info, 4, fn() -> ());
        }
        out
    }
}
