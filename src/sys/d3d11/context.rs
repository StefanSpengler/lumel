//! The drawing calls (`ID3D11DeviceContext`, slots from `d3d11.h`): bind
//! shaders, buffers, textures and states, draw, copy, and read back.

use super::*;
use crate::sys::com::{check, HResult};
use std::ffi::c_void;
use std::ptr::null_mut;

#[derive(Clone)]
pub struct Context(pub Com);

/// A mapped resource: CPU-visible memory and the bytes between rows.
#[repr(C)]
pub struct Mapped {
    pub data: *mut c_void,
    pub row_pitch: u32,
    pub depth_pitch: u32,
}

fn raw<T>(x: Option<&T>, com: impl Fn(&T) -> &Com) -> *mut c_void {
    x.map_or(null_mut(), |x| com(x).as_raw())
}

/// Most things one binding call takes here (the calls are made every frame,
/// so the pointer list lives on the stack, not the heap).
const MAX_BOUND: usize = 16;

/// The raw pointers of `items` and how many there are.
pub(super) fn pointers<T>(items: &[T], raw: impl Fn(&T) -> *mut c_void) -> ([*mut c_void; MAX_BOUND], u32) {
    assert!(items.len() <= MAX_BOUND, "at most {MAX_BOUND} bindings in one call, got {}", items.len());
    let mut list = [null_mut(); MAX_BOUND];
    for (slot, item) in list.iter_mut().zip(items) {
        *slot = raw(item);
    }
    (list, items.len() as u32)
}

impl Context {
    pub fn vs_constant_buffers(&self, start: u32, buffers: &[&Buffer]) {
        let (list, n) = pointers(buffers, |b| b.0.as_raw());
        unsafe { com_call!(self.0, 7, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    pub fn ps_constant_buffers(&self, start: u32, buffers: &[&Buffer]) {
        let (list, n) = pointers(buffers, |b| b.0.as_raw());
        unsafe { com_call!(self.0, 16, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    /// Binds textures for pixel shaders; `None` unbinds a slot (needed before
    /// the same texture is drawn into).
    pub fn ps_shader_views(&self, start: u32, views: &[Option<&ShaderView>]) {
        let (list, n) = pointers(views, |v| raw(*v, |v| &v.0));
        unsafe { com_call!(self.0, 8, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    /// Binds buffers and textures for vertex shaders; `None` unbinds a slot.
    pub fn vs_shader_views(&self, start: u32, views: &[Option<&ShaderView>]) {
        let (list, n) = pointers(views, |v| raw(*v, |v| &v.0));
        unsafe { com_call!(self.0, 25, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    pub fn ps_samplers(&self, start: u32, samplers: &[&Sampler]) {
        let (list, n) = pointers(samplers, |s| s.0.as_raw());
        unsafe { com_call!(self.0, 10, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    pub fn vs_shader(&self, shader: &VertexShader) {
        unsafe {
            com_call!(
                self.0,
                11,
                fn(*mut c_void, *const *mut c_void, u32) -> (),
                shader.0.as_raw(),
                std::ptr::null(),
                0
            )
        }
    }

    /// `None` runs no pixel shader (depth only, for shadows).
    pub fn ps_shader(&self, shader: Option<&PixelShader>) {
        let s = raw(shader, |s| &s.0);
        unsafe { com_call!(self.0, 9, fn(*mut c_void, *const *mut c_void, u32) -> (), s, std::ptr::null(), 0) }
    }

    pub fn draw_indexed(&self, count: u32, start: u32, base_vertex: i32) {
        unsafe { com_call!(self.0, 12, fn(u32, u32, i32) -> (), count, start, base_vertex) }
    }

    /// Draws `instances` copies of `count` indices; instance-rate vertex
    /// buffers start reading at instance `start_instance`.
    pub fn draw_indexed_instanced(&self, count: u32, instances: u32, start_instance: u32) {
        unsafe { com_call!(self.0, 20, fn(u32, u32, u32, i32, u32) -> (), count, instances, 0, 0, start_instance) }
    }

    /// `DrawIndexedInstanced` with its five numbers read on the card from
    /// `args` at byte `offset` (index count, instances, first index, base vertex, first instance).
    pub fn draw_indexed_instanced_indirect(&self, args: &Buffer, offset: u32) {
        unsafe { com_call!(self.0, 39, fn(*mut c_void, u32) -> (), args.0.as_raw(), offset) }
    }

    /// Leaves vertex buffer `slot` empty (before the buffer is written as an unordered view).
    pub fn unbind_vertex_buffer(&self, slot: u32) {
        let (b, zero) = (null_mut::<c_void>(), 0u32);
        unsafe {
            com_call!(
                self.0,
                18,
                fn(u32, u32, *const *mut c_void, *const u32, *const u32) -> (),
                slot,
                1,
                &b,
                &zero,
                &zero
            )
        }
    }

    pub fn draw(&self, count: u32, start: u32) {
        unsafe { com_call!(self.0, 13, fn(u32, u32) -> (), count, start) }
    }

    /// Maps subresource 0 of `resource` (`MAP_WRITE_DISCARD` or `MAP_READ`). Unmap with [`Context::unmap`].
    pub fn map(&self, resource: &Com, kind: u32) -> Result<Mapped, String> {
        let mut m = Mapped { data: null_mut(), row_pitch: 0, depth_pitch: 0 };
        let hr = unsafe {
            com_call!(
                self.0,
                14,
                fn(*mut c_void, u32, u32, u32, *mut Mapped) -> HResult,
                resource.as_raw(),
                0,
                kind,
                0,
                &mut m
            )
        };
        check(hr, "Map")?;
        Ok(m)
    }

    pub fn unmap(&self, resource: &Com) {
        unsafe { com_call!(self.0, 15, fn(*mut c_void, u32) -> (), resource.as_raw(), 0) }
    }

    /// Replaces the whole contents of a `USAGE_DYNAMIC` buffer with `bytes`
    /// (at most the buffer's size).
    pub fn write_buffer(&self, buffer: &Buffer, bytes: &[u8]) -> Result<(), String> {
        let mut desc: BufferDesc = unsafe { std::mem::zeroed() };
        // ID3D11Buffer::GetDesc (slot 10).
        unsafe { com_call!(buffer.0, 10, fn(*mut BufferDesc) -> (), &mut desc) };
        if bytes.len() > desc.byte_width as usize {
            return Err(format!("write_buffer: {} bytes don't fit a {}-byte buffer", bytes.len(), desc.byte_width));
        }
        let m = self.map(&buffer.0, MAP_WRITE_DISCARD)?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.data.cast::<u8>(), bytes.len()) };
        self.unmap(&buffer.0);
        Ok(())
    }

    pub fn input_layout(&self, layout: Option<&InputLayout>) {
        unsafe { com_call!(self.0, 17, fn(*mut c_void) -> (), raw(layout, |l| &l.0)) }
    }

    pub fn vertex_buffer(&self, slot: u32, buffer: &Buffer, stride: u32) {
        let (b, offset) = (buffer.0.as_raw(), 0u32);
        unsafe {
            com_call!(
                self.0,
                18,
                fn(u32, u32, *const *mut c_void, *const u32, *const u32) -> (),
                slot,
                1,
                &b,
                &stride,
                &offset
            )
        }
    }

    pub fn index_buffer(&self, buffer: &Buffer, format: u32) {
        unsafe { com_call!(self.0, 19, fn(*mut c_void, u32, u32) -> (), buffer.0.as_raw(), format, 0) }
    }

    pub fn topology(&self, topology: u32) {
        unsafe { com_call!(self.0, 24, fn(u32) -> (), topology) }
    }

    pub fn begin(&self, query: &Query) {
        unsafe { com_call!(self.0, 27, fn(*mut c_void) -> (), query.0.as_raw()) }
    }

    pub fn end(&self, query: &Query) {
        unsafe { com_call!(self.0, 28, fn(*mut c_void) -> (), query.0.as_raw()) }
    }

    /// A query's answer, `Ok(None)` while the GPU hasn't reached it yet, or an
    /// error (the device was removed, or `T` is the wrong size for the query).
    /// `flush` sends queued commands to the card if it isn't ready: needed to
    /// wait for an answer, costly to do every frame for a quick look.
    pub fn query_data<T: QueryAnswer>(&self, query: &Query, flush: bool) -> Result<Option<T>, String> {
        // D3D11_ASYNC_GETDATA_DONOTFLUSH = 1.
        let flags = if flush { 0 } else { 1 };
        let mut out = T::default();
        let size = std::mem::size_of::<T>() as u32;
        let hr = unsafe {
            com_call!(
                self.0,
                29,
                fn(*mut c_void, *mut c_void, u32, u32) -> HResult,
                query.0.as_raw(),
                (&mut out as *mut T).cast(),
                size,
                flags
            )
        };
        match hr {
            0 => Ok(Some(out)),
            1 => Ok(None), // S_FALSE: not ready
            _ => check(hr, "ID3D11DeviceContext::GetData").map(|_| None),
        }
    }

    pub fn render_targets(&self, targets: &[&RenderView], depth: Option<&DepthView>) {
        let (list, n) = pointers(targets, |t| t.0.as_raw());
        let d = raw(depth, |d| &d.0);
        unsafe { com_call!(self.0, 33, fn(u32, *const *mut c_void, *mut c_void) -> (), n, list.as_ptr(), d) }
    }

    /// `None` = no blending.
    pub fn blend_state(&self, state: Option<&BlendState>) {
        let factor = [1.0f32; 4];
        unsafe {
            com_call!(
                self.0,
                35,
                fn(*mut c_void, *const f32, u32) -> (),
                raw(state, |s| &s.0),
                factor.as_ptr(),
                0xffff_ffff
            )
        }
    }

    pub fn depth_state(&self, state: &DepthState) {
        unsafe { com_call!(self.0, 36, fn(*mut c_void, u32) -> (), state.0.as_raw(), 0) }
    }

    pub fn rasterizer_state(&self, state: &RasterizerState) {
        unsafe { com_call!(self.0, 43, fn(*mut c_void) -> (), state.0.as_raw()) }
    }

    pub fn viewport(&self, width: u32, height: u32) {
        self.viewport_at(0, 0, width, height);
    }

    /// Draws into the `width` x `height` pixels whose top-left is (`x`, `y`).
    pub fn viewport_at(&self, x: u32, y: u32, width: u32, height: u32) {
        let vp = Viewport {
            top_left_x: x as f32,
            top_left_y: y as f32,
            width: width as f32,
            height: height as f32,
            max_depth: 1.0,
            ..Default::default()
        };
        unsafe { com_call!(self.0, 44, fn(u32, *const Viewport) -> (), 1, &vp) }
    }

    /// Copies `area` of subresource 0 of `src` to the same place in subresource 0 of
    /// `dst` (CopySubresourceRegion, slot 46). Both must have the same format family.
    pub fn copy_area(&self, dst: &Com, src: &Com, area: &TexelBox) {
        unsafe {
            com_call!(
                self.0,
                46,
                fn(*mut c_void, u32, u32, u32, u32, *mut c_void, u32, *const TexelBox) -> (),
                dst.as_raw(),
                0,
                area.left,
                area.top,
                0,
                src.as_raw(),
                0,
                area
            )
        }
    }

    /// Copies `bytes` bytes of the buffer `src` from byte `from` into the
    /// buffer `dst` at byte `to` (CopySubresourceRegion, slot 46).
    pub fn copy_bytes(&self, dst: &Com, to: u32, src: &Com, from: u32, bytes: u32) {
        let area = TexelBox { left: from, top: 0, front: 0, right: from + bytes, bottom: 1, back: 1 };
        unsafe {
            com_call!(
                self.0,
                46,
                fn(*mut c_void, u32, u32, u32, u32, *mut c_void, u32, *const TexelBox) -> (),
                dst.as_raw(),
                0,
                to,
                0,
                0,
                src.as_raw(),
                0,
                &area
            )
        }
    }

    pub fn copy_resource(&self, dst: &Com, src: &Com) {
        unsafe { com_call!(self.0, 47, fn(*mut c_void, *mut c_void) -> (), dst.as_raw(), src.as_raw()) }
    }

    /// Replaces subresource 0 of a `USAGE_DEFAULT` texture of 4-byte pixels;
    /// `row_pitch` is bytes per row of `bytes`.
    /// Writes `bytes` into a default-usage `buffer` from byte `offset` on
    /// (`UpdateSubresource` with a box): only that part goes up.
    pub fn update_buffer_range(&self, buffer: &Buffer, offset: usize, bytes: &[u8]) -> Result<(), String> {
        let mut desc: BufferDesc = unsafe { std::mem::zeroed() };
        // ID3D11Buffer::GetDesc (slot 10).
        unsafe { com_call!(buffer.0, 10, fn(*mut BufferDesc) -> (), &mut desc) };
        let end = offset + bytes.len();
        if bytes.is_empty() || end > desc.byte_width as usize || desc.usage != USAGE_DEFAULT {
            return Err(format!(
                "update_buffer_range: bytes {offset}..{end} don't fit a {}-byte buffer",
                desc.byte_width
            ));
        }
        let area = TexelBox { left: offset as u32, top: 0, front: 0, right: end as u32, bottom: 1, back: 1 };
        unsafe {
            com_call!(
                self.0,
                48,
                fn(*mut c_void, u32, *const TexelBox, *const c_void, u32, u32) -> (),
                buffer.0.as_raw(),
                0,
                &area,
                bytes.as_ptr().cast(),
                0,
                0
            )
        }
        Ok(())
    }

    pub fn update_texture(&self, texture: &Texture2d, bytes: &[u8], row_pitch: u32) -> Result<(), String> {
        let mut desc: Texture2dDesc = unsafe { std::mem::zeroed() };
        // ID3D11Texture2D::GetDesc (slot 10).
        unsafe { com_call!(texture.0, 10, fn(*mut Texture2dDesc) -> (), &mut desc) };
        // Direct3D reads `height` rows of `width` pixels from `bytes`; make sure they are there.
        let row = desc.width as usize * 4;
        let needed = (desc.height as usize).saturating_sub(1) * row_pitch as usize + row;
        let four_bytes = [FORMAT_R8G8B8A8_UNORM, FORMAT_B8G8R8A8_UNORM, FORMAT_R32_FLOAT].contains(&desc.format);
        if !four_bytes || (row_pitch as usize) < row || bytes.len() < needed {
            return Err(format!("update_texture: the data doesn't fit a {}x{} texture", desc.width, desc.height));
        }
        unsafe {
            com_call!(
                self.0,
                48,
                fn(*mut c_void, u32, *const c_void, *const c_void, u32, u32) -> (),
                texture.0.as_raw(),
                0,
                std::ptr::null(),
                bytes.as_ptr().cast(),
                row_pitch,
                0
            )
        }
        Ok(())
    }

    pub fn clear_target(&self, target: &RenderView, rgba: [f32; 4]) {
        unsafe { com_call!(self.0, 50, fn(*mut c_void, *const f32) -> (), target.0.as_raw(), rgba.as_ptr()) }
    }

    pub fn clear_depth(&self, depth: &DepthView, value: f32) {
        unsafe { com_call!(self.0, 53, fn(*mut c_void, u32, f32, u8) -> (), depth.0.as_raw(), CLEAR_DEPTH, value, 0) }
    }

    /// Unbinds everything, so no texture stays bound while it is resized or drawn into.
    pub fn clear_state(&self) {
        unsafe { com_call!(self.0, 110, fn() -> ()) }
    }

    pub fn flush(&self) {
        unsafe { com_call!(self.0, 111, fn() -> ()) }
    }
}
