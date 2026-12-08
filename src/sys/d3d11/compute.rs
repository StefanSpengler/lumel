//! Compute shaders and the buffers they write (`ID3D11Device` and
//! `ID3D11DeviceContext` slots from `d3d11.h`): making a compute shader and
//! an unordered access view, binding them with their constants and
//! textures, clearing a view to whole numbers, and running a dispatch.

use super::context::pointers;
use super::*;
use crate::sys::com::{create, HResult};
use std::ffi::c_void;
use std::ptr::null;

impl Device {
    pub fn compute_shader(&self, bytecode: &[u8]) -> Result<ComputeShader, String> {
        create("CreateComputeShader", |out| unsafe {
            com_call!(
                self.com,
                18,
                fn(*const c_void, usize, *const c_void, *mut *mut c_void) -> HResult,
                bytecode.as_ptr().cast(),
                bytecode.len(),
                null(),
                out
            )
        })
        .map(ComputeShader)
    }

    /// A view a compute shader writes through (`desc`: format and the buffer's elements).
    pub fn unordered_view(&self, resource: &Com, desc: &UnorderedViewDesc) -> Result<UnorderedView, String> {
        create("CreateUnorderedAccessView", |out| unsafe {
            com_call!(
                self.com,
                8,
                fn(*mut c_void, *const UnorderedViewDesc, *mut *mut c_void) -> HResult,
                resource.as_raw(),
                desc as *const UnorderedViewDesc,
                out
            )
        })
        .map(UnorderedView)
    }
}

impl Context {
    pub fn cs_shader(&self, shader: Option<&ComputeShader>) {
        let s = shader.map_or(std::ptr::null_mut(), |s| s.0.as_raw());
        unsafe { com_call!(self.0, 69, fn(*mut c_void, *const *mut c_void, u32) -> (), s, null(), 0) }
    }

    pub fn cs_constant_buffers(&self, start: u32, buffers: &[&Buffer]) {
        let (list, n) = pointers(buffers, |b| b.0.as_raw());
        unsafe { com_call!(self.0, 71, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    /// Binds textures for compute shaders; `None` unbinds a slot.
    pub fn cs_shader_views(&self, start: u32, views: &[Option<&ShaderView>]) {
        let (list, n) = pointers(views, |v| v.map_or(std::ptr::null_mut(), |v| v.0.as_raw()));
        unsafe { com_call!(self.0, 67, fn(u32, u32, *const *mut c_void) -> (), start, n, list.as_ptr()) }
    }

    /// Binds views a compute shader writes; `None` unbinds a slot.
    pub fn cs_unordered_views(&self, start: u32, views: &[Option<&UnorderedView>]) {
        let (list, n) = pointers(views, |v| v.map_or(std::ptr::null_mut(), |v| v.0.as_raw()));
        unsafe {
            com_call!(self.0, 68, fn(u32, u32, *const *mut c_void, *const u32) -> (), start, n, list.as_ptr(), null())
        }
    }

    /// Sets every element of `view` to `value` (ClearUnorderedAccessViewUint).
    pub fn clear_unordered(&self, view: &UnorderedView, value: u32) {
        let values = [value; 4];
        unsafe { com_call!(self.0, 51, fn(*mut c_void, *const u32) -> (), view.0.as_raw(), values.as_ptr()) }
    }

    /// Runs the bound compute shader on `x` x `y` x `z` thread groups.
    pub fn dispatch(&self, x: u32, y: u32, z: u32) {
        unsafe { com_call!(self.0, 41, fn(u32, u32, u32) -> (), x, y, z) }
    }
}
