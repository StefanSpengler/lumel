//! The textures a frame is drawn into: the scene's light, its display
//! colors and depth, and the output (a window's swap
//! chain or an offscreen texture), plus reading the output back as
//! `0x00RRGGBB` pixels; a renderer taking or letting go of a window (a switch).

use crate::sys::d3d11::*;
use crate::sys::dxgi::SwapChain;
use std::ffi::c_void;

/// The scene's light (RGBA16F: the lit pass draws here, the tone map reads
/// it), its display colors (8-bit: the tone map or a debug view writes them,
/// the post pass reads them) and depth.
pub struct SceneTargets {
    pub width: u32,
    pub height: u32,
    pub light: Texture2d,
    pub light_target: RenderView,
    pub light_view: ShaderView,
    pub color_target: RenderView,
    pub color_view: ShaderView,
    pub depth: DepthView,
    /// The depth as a texture, for the particles' soft fade (`particles.rs`;
    /// bound only while `depth` is not).
    pub depth_texture: ShaderView,
}

impl SceneTargets {
    pub fn new(device: &Device, width: u32, height: u32) -> Result<Self, String> {
        let both = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
        let light = device.texture2d(&texture(width, height, FORMAT_R16G16B16A16_FLOAT, both), None)?;
        let color = device.texture2d(&texture(width, height, FORMAT_R8G8B8A8_UNORM, both), None)?;
        let depth_bind = BIND_DEPTH_STENCIL | BIND_SHADER_RESOURCE;
        let depth_texture = device.texture2d(&texture(width, height, FORMAT_R32_TYPELESS, depth_bind), None)?;
        let dsv = DepthViewDesc {
            format: FORMAT_D32_FLOAT,
            view_dimension: DSV_DIMENSION_TEXTURE2D,
            flags: 0,
            union: [0; 3],
        };
        let srv =
            ShaderViewDesc { format: FORMAT_R32_FLOAT, view_dimension: SRV_DIMENSION_TEXTURE2D, union: [0, 1, 0, 0] };
        Ok(SceneTargets {
            width,
            height,
            light_target: device.render_view(&light.0)?,
            light_view: device.shader_view(&light.0, None)?,
            color_target: device.render_view(&color.0)?,
            color_view: device.shader_view(&color.0, None)?,
            depth: device.depth_view(&depth_texture.0, Some(&dsv))?,
            depth_texture: device.shader_view(&depth_texture.0, Some(&srv))?,
            light,
        })
    }
}

/// Where finished frames go.
pub enum Output {
    Window { chain: SwapChain, buffer: Texture2d, view: RenderView },
    Offscreen { texture: Texture2d, view: RenderView },
}

impl Output {
    pub fn offscreen(device: &Device, width: u32, height: u32) -> Result<Self, String> {
        let texture = device.texture2d(&texture(width, height, FORMAT_R8G8B8A8_UNORM, BIND_RENDER_TARGET), None)?;
        Ok(Output::Offscreen { view: device.render_view(&texture.0)?, texture })
    }

    /// # Safety
    /// `hwnd` must be a window that stays open as long as the output.
    pub unsafe fn window(device: &Device, hwnd: *mut c_void, width: u32, height: u32) -> Result<Self, String> {
        let chain = SwapChain::for_window(device, hwnd, width, height, FORMAT_R8G8B8A8_UNORM)?;
        let buffer = chain.back_buffer()?;
        Ok(Output::Window { view: device.render_view(&buffer.0)?, buffer, chain })
    }

    pub fn view(&self) -> &RenderView {
        match self {
            Output::Window { view, .. } | Output::Offscreen { view, .. } => view,
        }
    }

    pub fn texture(&self) -> &Texture2d {
        match self {
            Output::Window { buffer, .. } => buffer,
            Output::Offscreen { texture, .. } => texture,
        }
    }

    /// Resizes to `width` x `height`. The caller must have unbound the old
    /// view (`Context::clear_state`) first.
    pub fn resize(self, device: &Device, width: u32, height: u32) -> Result<Self, String> {
        match self {
            Output::Offscreen { .. } => Output::offscreen(device, width, height),
            Output::Window { chain, buffer, view } => {
                drop((view, buffer));
                chain.resize(width, height)?;
                let buffer = chain.back_buffer()?;
                Ok(Output::Window { view: device.render_view(&buffer.0)?, buffer, chain })
            }
        }
    }
}

impl super::GpuRenderer {
    /// Draws into the window `hwnd` from now on, at the renderer's size (one
    /// made headless and switched to: `card_switch`). The window must have no
    /// other swap chain: a window holds one flip-model swap chain at a time.
    ///
    /// # Safety
    /// `hwnd` must stay open until [`Self::release_window`] or the renderer drops.
    pub unsafe fn attach_window(&mut self, hwnd: *mut c_void) -> Result<(), String> {
        let (w, h) = (self.scene_targets.width, self.scene_targets.height);
        let window = unsafe { Output::window(&self.device, hwnd, w, h)? };
        self.ctx.clear_state();
        self.output = Some(window);
        Ok(())
    }

    /// Lets go of the window's swap chain now and draws offscreen again.
    /// Direct3D 11 destroys objects late (when the context next flushes), so
    /// the views are unbound and the context flushed after the release:
    /// without it, a new swap chain on the same window fails.
    pub fn release_window(&mut self) -> Result<(), String> {
        if !matches!(self.output, Some(Output::Window { .. })) {
            return Ok(());
        }
        self.close_timing();
        self.ctx.clear_state();
        let (w, h) = (self.scene_targets.width, self.scene_targets.height);
        self.output = Some(Output::offscreen(&self.device, w, h)?);
        self.ctx.flush();
        Ok(())
    }
}

/// Copies `source` (an RGBA8 texture of `width` x `height`) to the CPU as
/// `0x00RRGGBB` pixels, row by row from the top. Waits for the GPU.
pub fn read_pixels(
    device: &Device,
    ctx: &Context,
    source: &Texture2d,
    width: u32,
    height: u32,
) -> Result<Vec<u32>, String> {
    let desc = Texture2dDesc {
        usage: USAGE_STAGING,
        bind_flags: 0,
        cpu_access_flags: CPU_ACCESS_READ,
        ..texture(width, height, FORMAT_R8G8B8A8_UNORM, 0)
    };
    let staging = device.texture2d(&desc, None)?;
    ctx.copy_resource(&staging.0, &source.0);
    let mapped = ctx.map(&staging.0, MAP_READ)?;
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height as usize {
        let row = unsafe {
            std::slice::from_raw_parts(mapped.data.cast::<u8>().add(y * mapped.row_pitch as usize), width as usize * 4)
        };
        out.extend(row.chunks_exact(4).map(|p| ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32));
    }
    ctx.unmap(&staging.0);
    Ok(out)
}

/// Copies `source` (an RGBA16F texture of `width` x `height`) to the CPU as
/// four halves a pixel (red in the low bits, as `render::half` packs them),
/// row by row from the top. Waits for the GPU.
pub fn read_light(
    device: &Device,
    ctx: &Context,
    source: &Texture2d,
    width: u32,
    height: u32,
) -> Result<Vec<u64>, String> {
    let desc = Texture2dDesc {
        usage: USAGE_STAGING,
        bind_flags: 0,
        cpu_access_flags: CPU_ACCESS_READ,
        ..texture(width, height, FORMAT_R16G16B16A16_FLOAT, 0)
    };
    let staging = device.texture2d(&desc, None)?;
    ctx.copy_resource(&staging.0, &source.0);
    let mapped = ctx.map(&staging.0, MAP_READ)?;
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height as usize {
        let row = unsafe {
            std::slice::from_raw_parts(mapped.data.cast::<u8>().add(y * mapped.row_pitch as usize), width as usize * 8)
        };
        out.extend(row.chunks_exact(8).map(|p| u64::from_le_bytes(p.try_into().expect("8 bytes")) & 0xffff_ffff_ffff));
    }
    ctx.unmap(&staging.0);
    Ok(out)
}

/// A texture the CPU fills with a finished picture (`0x00RRGGBB` pixels are
/// BGRA bytes in memory), for showing the CPU renderer's frames in the window.
pub fn upload_texture(device: &Device, width: u32, height: u32) -> Result<(Texture2d, ShaderView), String> {
    let tex = device.texture2d(&texture(width, height, FORMAT_B8G8R8A8_UNORM, BIND_SHADER_RESOURCE), None)?;
    let view = device.shader_view(&tex.0, None)?;
    Ok((tex, view))
}

pub(super) fn texture(width: u32, height: u32, format: u32, bind: u32) -> Texture2dDesc {
    Texture2dDesc {
        width,
        height,
        mip_levels: 1,
        array_size: 1,
        format,
        sample_desc: SampleDesc { count: 1, quality: 0 },
        usage: USAGE_DEFAULT,
        bind_flags: bind,
        cpu_access_flags: 0,
        misc_flags: 0,
    }
}
