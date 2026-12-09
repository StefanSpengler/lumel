//! The graphics command list (`ID3D12GraphicsCommandList`, slots from
//! `d3d12.h`): what a frame records, then hands to the queue.

use super::*;
use crate::sys::com::{check, create, Com, HResult};
use std::ffi::c_void;

pub struct CommandList(pub Com);

impl CommandList {
    /// A direct list recording into `allocator` (closed at once: [`CommandList::reset`] opens it).
    pub fn new(device: &Device, allocator: &Allocator) -> Result<CommandList, String> {
        let list = create("CreateCommandList", |out| unsafe {
            com_call!(
                device.com,
                12,
                fn(u32, u32, *mut c_void, *mut c_void, *const Guid, *mut *mut c_void) -> HResult,
                0,
                LIST_DIRECT,
                allocator.0.as_raw(),
                std::ptr::null_mut(),
                &IID_LIST,
                out
            )
        })?;
        let list = CommandList(list);
        list.close()?;
        Ok(list)
    }

    pub fn close(&self) -> Result<(), String> {
        check(unsafe { com_call!(self.0, 9, fn() -> HResult) }, "ID3D12GraphicsCommandList::Close")
    }

    /// Starts recording again into `allocator`.
    pub fn reset(&self, allocator: &Allocator) -> Result<(), String> {
        let none: *mut c_void = std::ptr::null_mut();
        check(
            unsafe { com_call!(self.0, 10, fn(*mut c_void, *mut c_void) -> HResult, allocator.0.as_raw(), none) },
            "ID3D12GraphicsCommandList::Reset",
        )
    }

    pub fn draw(&self, vertices: u32, instances: u32, first: u32, first_instance: u32) {
        unsafe { com_call!(self.0, 12, fn(u32, u32, u32, u32) -> (), vertices, instances, first, first_instance) }
    }

    pub fn draw_indexed(&self, indices: u32, instances: u32, first_instance: u32) {
        unsafe { com_call!(self.0, 13, fn(u32, u32, u32, i32, u32) -> (), indices, instances, 0, 0, first_instance) }
    }

    pub fn dispatch(&self, x: u32, y: u32, z: u32) {
        unsafe { com_call!(self.0, 14, fn(u32, u32, u32) -> (), x, y, z) }
    }

    pub fn copy_buffer(&self, to: &Resource, to_offset: u64, from: &Resource, from_offset: u64, bytes: u64) {
        unsafe {
            com_call!(
                self.0,
                15,
                fn(*mut c_void, u64, *mut c_void, u64, u64) -> (),
                to.raw(),
                to_offset,
                from.raw(),
                from_offset,
                bytes
            )
        }
    }

    pub fn copy_texture(&self, to: &CopyLocation, from: &CopyLocation) {
        unsafe {
            com_call!(
                self.0,
                16,
                fn(*const CopyLocation, u32, u32, u32, *const CopyLocation, *const c_void) -> (),
                to,
                0,
                0,
                0,
                from,
                std::ptr::null()
            )
        }
    }

    /// Copies `area` (left, top, right, bottom) of level 0 of `from` to the same place in `to` (formats alike).
    pub fn copy_area(&self, to: &Resource, from: &Resource, area: [u32; 4]) {
        // D3D12_BOX: left, top, front, right, bottom, back.
        let b = [area[0], area[1], 0, area[2], area[3], 1];
        let (to_at, from_at) = (CopyLocation::level(to, 0), CopyLocation::level(from, 0));
        unsafe {
            com_call!(
                self.0,
                16,
                fn(*const CopyLocation, u32, u32, u32, *const CopyLocation, *const c_void) -> (),
                &to_at,
                area[0],
                area[1],
                0,
                &from_at,
                b.as_ptr().cast::<c_void>()
            )
        }
    }

    pub fn topology(&self, topology: u32) {
        unsafe { com_call!(self.0, 20, fn(u32) -> (), topology) }
    }

    /// The viewport and a scissor rectangle around it.
    pub fn viewport(&self, x: u32, y: u32, w: u32, h: u32) {
        let v =
            Viewport { x: x as f32, y: y as f32, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 };
        let r = Rect { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 };
        unsafe {
            com_call!(self.0, 21, fn(u32, *const Viewport) -> (), 1, &v);
            com_call!(self.0, 22, fn(u32, *const Rect) -> (), 1, &r);
        }
    }

    pub fn pipeline(&self, pso: &PipelineState) {
        unsafe { com_call!(self.0, 25, fn(*mut c_void) -> (), pso.0.as_raw()) }
    }

    pub fn barriers(&self, barriers: &[Barrier]) {
        if !barriers.is_empty() {
            unsafe { com_call!(self.0, 26, fn(u32, *const Barrier) -> (), barriers.len() as u32, barriers.as_ptr()) }
        }
    }

    pub fn descriptor_heap(&self, heap: &DescriptorHeap) {
        let heaps = [heap.com.as_raw()];
        unsafe { com_call!(self.0, 28, fn(u32, *const *mut c_void) -> (), 1, heaps.as_ptr()) }
    }

    pub fn compute_root(&self, root: &RootSignature) {
        unsafe { com_call!(self.0, 29, fn(*mut c_void) -> (), root.0.as_raw()) }
    }

    pub fn graphics_root(&self, root: &RootSignature) {
        unsafe { com_call!(self.0, 30, fn(*mut c_void) -> (), root.0.as_raw()) }
    }

    pub fn compute_table(&self, parameter: u32, at: GpuHandle) {
        unsafe { com_call!(self.0, 31, fn(u32, GpuHandle) -> (), parameter, at) }
    }

    pub fn graphics_table(&self, parameter: u32, at: GpuHandle) {
        unsafe { com_call!(self.0, 32, fn(u32, GpuHandle) -> (), parameter, at) }
    }

    pub fn compute_constants(&self, parameter: u32, address: u64) {
        unsafe { com_call!(self.0, 37, fn(u32, u64) -> (), parameter, address) }
    }

    /// SetComputeRootShaderResourceView (39).
    pub fn compute_resource(&self, parameter: u32, address: u64) {
        unsafe { com_call!(self.0, 39, fn(u32, u64) -> (), parameter, address) }
    }

    pub fn graphics_constants(&self, parameter: u32, address: u64) {
        unsafe { com_call!(self.0, 38, fn(u32, u64) -> (), parameter, address) }
    }

    pub fn index_buffer(&self, view: &IndexBufferView) {
        unsafe { com_call!(self.0, 43, fn(*const IndexBufferView) -> (), view) }
    }

    pub fn vertex_buffers(&self, first: u32, views: &[VertexBufferView]) {
        unsafe {
            com_call!(
                self.0,
                44,
                fn(u32, u32, *const VertexBufferView) -> (),
                first,
                views.len() as u32,
                views.as_ptr()
            )
        }
    }

    pub fn render_targets(&self, colors: &[CpuHandle], depth: Option<CpuHandle>) {
        let d = depth.as_ref().map_or(std::ptr::null(), |d| d as *const CpuHandle);
        unsafe {
            com_call!(
                self.0,
                46,
                fn(u32, *const CpuHandle, i32, *const CpuHandle) -> (),
                colors.len() as u32,
                colors.as_ptr(),
                0,
                d
            )
        }
    }

    pub fn clear_depth(&self, at: CpuHandle, depth: f32) {
        // D3D12_CLEAR_FLAG_DEPTH, no rectangles.
        unsafe {
            com_call!(
                self.0,
                47,
                fn(CpuHandle, u32, f32, u8, u32, *const Rect) -> (),
                at,
                1,
                depth,
                0,
                0,
                std::ptr::null()
            )
        }
    }

    pub fn clear_target(&self, at: CpuHandle, color: [f32; 4]) {
        unsafe {
            com_call!(
                self.0,
                48,
                fn(CpuHandle, *const f32, u32, *const Rect) -> (),
                at,
                color.as_ptr(),
                0,
                std::ptr::null()
            )
        }
    }

    /// `count` draws whose arguments the card wrote into `args` from `offset` (`ExecuteIndirect`, slot 59).
    pub fn execute_indirect(&self, signature: &CommandSignature, count: u32, args: &Resource, offset: u64) {
        unsafe {
            com_call!(
                self.0,
                59,
                fn(*mut c_void, u32, *mut c_void, u64, *mut c_void, u64) -> (),
                signature.0.as_raw(),
                count,
                args.raw(),
                offset,
                std::ptr::null_mut(),
                0
            )
        }
    }

    pub fn end_query(&self, heap: &QueryHeap, kind: u32, index: u32) {
        unsafe { com_call!(self.0, 53, fn(*mut c_void, u32, u32) -> (), heap.0.as_raw(), kind, index) }
    }

    pub fn resolve_queries(&self, heap: &QueryHeap, kind: u32, first: u32, count: u32, to: &Resource, offset: u64) {
        unsafe {
            com_call!(
                self.0,
                54,
                fn(*mut c_void, u32, u32, u32, *mut c_void, u64) -> (),
                heap.0.as_raw(),
                kind,
                first,
                count,
                to.raw(),
                offset
            )
        }
    }
}
