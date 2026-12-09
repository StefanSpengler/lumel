//! Recording into the frame's command buffer, in the shape the passes use
//! on Direct3D 12: set targets, a viewport, a pipeline, buffers, then draw
//! or dispatch. What Vulkan adds is handled here: targets begin a dynamic
//! rendering instance (ended before any barrier, copy or dispatch), and a
//! draw or dispatch first binds the current pipeline's descriptor set
//! (`binds.rs`). A fresh command buffer forgets what the last one had bound.

use super::pipelines::{Pipe, Pso};
use super::VulkanRenderer;
use crate::gpu12::usage::{ResourceId, Use};
use crate::sys::vulkan::*;

/// What the command buffer holds now.
#[derive(Default)]
pub struct Recording {
    cmd: Option<VkCommandBuffer>,
    /// The rendering instance open: (color view, depth view, depth layout).
    rendering: Option<(Handle, Handle, u32)>,
    pub pipe: Option<Pipe>,
    pso: Option<Pso>,
    viewport: Option<[u32; 4]>,
}

/// A color or depth target: its view, and a clear value if it is cleared first.
#[derive(Clone, Copy)]
pub struct Attach {
    pub id: ResourceId,
    pub view: Handle,
    pub clear: Option<[f32; 4]>,
}

impl VulkanRenderer {
    /// The open command buffer; a new one resets what is known to be bound.
    pub(super) fn cmd(&mut self) -> Result<VkCommandBuffer, String> {
        let cmd = self.gpu.cmd()?;
        if self.rec.cmd != Some(cmd) {
            self.rec = Recording { cmd: Some(cmd), ..Recording::default() };
            self.binds.forget_bound();
        }
        Ok(cmd)
    }

    /// Ends the rendering instance, if one is open.
    pub(super) fn end_rendering(&mut self) {
        if self.rec.rendering.take().is_some() {
            let cmd = self.rec.cmd.expect("rendering needs a command buffer");
            // SAFETY: a rendering instance begun on this buffer.
            unsafe { (self.gpu.device.fns.vkCmdEndRendering)(cmd) };
        }
    }

    /// Records the barriers `accesses` need (outside any rendering instance).
    pub(super) fn need(&mut self, accesses: &[(ResourceId, Use)]) -> Result<(), String> {
        self.cmd()?;
        self.end_rendering();
        self.states.need(&mut self.gpu, accesses)
    }

    /// Draws into `color` and `depth` from here on (clearing those given a value).
    /// `depth_read_only`: the depth is tested, not written, and may be sampled meanwhile.
    pub(super) fn targets(
        &mut self,
        color: Option<Attach>,
        depth: Option<Attach>,
        depth_read_only: bool,
    ) -> Result<(), String> {
        let cmd = self.cmd()?;
        let depth_layout = if depth_read_only { LAYOUT_DEPTH_READ_ONLY } else { LAYOUT_DEPTH_ATTACHMENT };
        let key = (color.map_or(NULL, |c| c.view), depth.map_or(NULL, |d| d.view), depth_layout);
        let clears = color.is_some_and(|c| c.clear.is_some()) || depth.is_some_and(|d| d.clear.is_some());
        if self.rec.rendering == Some(key) && !clears {
            return Ok(());
        }
        self.end_rendering();
        let size = match (color, depth) {
            (Some(c), _) => self.size_of(c.id),
            (None, Some(d)) => self.size_of(d.id),
            (None, None) => return Ok(()),
        };
        let attach = |a: Attach, layout: u32| {
            let load = if a.clear.is_some() { LOAD_CLEAR } else { LOAD_LOAD };
            RenderingAttachmentInfo::new(a.view, layout, load, a.clear.unwrap_or_default())
        };
        let c = color.map(|c| attach(c, LAYOUT_COLOR_ATTACHMENT));
        let d = depth.map(|d| attach(d, depth_layout));
        let info = RenderingInfo {
            s_type: ST_RENDERING_INFO,
            next: std::ptr::null(),
            flags: 0,
            area: Rect2d { x: 0, y: 0, width: size.0, height: size.1 },
            layer_count: 1,
            view_mask: 0,
            color_count: c.is_some() as u32,
            colors: c.as_ref().map_or(std::ptr::null(), |c| c as *const _),
            depth: d.as_ref().map_or(std::ptr::null(), |d| d as *const _),
            stencil: std::ptr::null(),
        };
        // SAFETY: the attachments are in the layouts named (their passes declared them first).
        unsafe { (self.gpu.device.fns.vkCmdBeginRendering)(cmd, &info) };
        self.rec.rendering = Some(key);
        Ok(())
    }

    /// Draws into two color targets of one size at once, cleared first (no depth).
    pub(super) fn targets_pair(&mut self, a: Attach, b: Attach) -> Result<(), String> {
        let cmd = self.cmd()?;
        self.end_rendering();
        let size = self.size_of(a.id);
        let attach = |t: Attach| {
            RenderingAttachmentInfo::new(t.view, LAYOUT_COLOR_ATTACHMENT, LOAD_CLEAR, t.clear.unwrap_or_default())
        };
        let colors = [attach(a), attach(b)];
        let info = RenderingInfo {
            s_type: ST_RENDERING_INFO,
            next: std::ptr::null(),
            flags: 0,
            area: Rect2d { x: 0, y: 0, width: size.0, height: size.1 },
            layer_count: 1,
            view_mask: 0,
            color_count: 2,
            colors: colors.as_ptr(),
            depth: std::ptr::null(),
            stencil: std::ptr::null(),
        };
        // SAFETY: both targets are in the color attachment layout (their pass declared them).
        unsafe { (self.gpu.device.fns.vkCmdBeginRendering)(cmd, &info) };
        // A layout no single-target key has, so the next `targets` call begins its own instance.
        self.rec.rendering = Some((a.view, b.view, 0));
        Ok(())
    }

    fn size_of(&self, id: ResourceId) -> (u32, u32) {
        self.states.image(id).size
    }

    /// Draws into `x, y, w, h` (in pixels, from the top left, as on Direct3D).
    pub(super) fn viewport(&mut self, x: u32, y: u32, w: u32, h: u32) -> Result<(), String> {
        let cmd = self.cmd()?;
        if self.rec.viewport == Some([x, y, w, h]) {
            return Ok(());
        }
        // Flipped: clip space y points up as on Direct3D.
        let v = Viewport {
            x: x as f32,
            y: (y + h) as f32,
            width: w as f32,
            height: -(h as f32),
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let r = Rect2d { x: x as i32, y: y as i32, width: w, height: h };
        let f = &self.gpu.device.fns;
        // SAFETY: one viewport and one scissor.
        unsafe {
            (f.vkCmdSetViewport)(cmd, 0, 1, &v);
            (f.vkCmdSetScissor)(cmd, 0, 1, &r);
        }
        self.rec.viewport = Some([x, y, w, h]);
        Ok(())
    }

    /// Uses pass `p`'s pipeline for the draws after.
    pub(super) fn pso(&mut self, p: Pso) -> Result<(), String> {
        let cmd = self.cmd()?;
        if self.rec.pso == Some(p) {
            return Ok(());
        }
        let pipe = self.pipes.get(&self.gpu, p)?;
        // SAFETY: a graphics pipeline.
        unsafe { (self.gpu.device.fns.vkCmdBindPipeline)(cmd, BIND_GRAPHICS, pipe.pipeline) };
        (self.rec.pipe, self.rec.pso) = (Some(pipe), Some(p));
        Ok(())
    }

    /// Uses compute shader `entry` for the dispatches after.
    pub(super) fn compute(&mut self, entry: &'static str) -> Result<(), String> {
        let cmd = self.cmd()?;
        self.end_rendering();
        let pipe = self.pipes.compute(&self.gpu, entry)?;
        // SAFETY: a compute pipeline.
        unsafe { (self.gpu.device.fns.vkCmdBindPipeline)(cmd, BIND_COMPUTE, pipe.pipeline) };
        (self.rec.pipe, self.rec.pso) = (Some(pipe), None);
        Ok(())
    }

    /// Binds the current pipeline's descriptors (before a draw or dispatch).
    fn prepare(&mut self) -> Result<VkCommandBuffer, String> {
        let cmd = self.cmd()?;
        let pipe = self.rec.pipe.clone().ok_or("a draw before any pipeline")?;
        self.binds.bind(&mut self.gpu, &pipe)?;
        Ok(cmd)
    }

    pub(super) fn draw(
        &mut self,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) -> Result<(), String> {
        let cmd = self.prepare()?;
        // SAFETY: a graphics pipeline and its set are bound inside a rendering instance.
        unsafe { (self.gpu.device.fns.vkCmdDraw)(cmd, vertices, instances, first, first_instance) };
        Ok(())
    }

    pub(super) fn draw_indexed(&mut self, indices: u32, instances: u32, first_instance: u32) -> Result<(), String> {
        let cmd = self.prepare()?;
        // SAFETY: as `draw`, with an index buffer bound.
        unsafe { (self.gpu.device.fns.vkCmdDrawIndexed)(cmd, indices, instances, 0, 0, first_instance) };
        Ok(())
    }

    /// One indexed draw whose numbers are at `offset` in `buffer` (written by the card).
    pub(super) fn draw_indexed_indirect(&mut self, buffer: Handle, offset: u64) -> Result<(), String> {
        let cmd = self.prepare()?;
        // SAFETY: the arguments are five u32s at `offset` (a multiple of 4).
        unsafe { (self.gpu.device.fns.vkCmdDrawIndexedIndirect)(cmd, buffer, offset, 1, 20) };
        Ok(())
    }

    pub(super) fn dispatch(&mut self, x: u32, y: u32, z: u32) -> Result<(), String> {
        self.end_rendering();
        let cmd = self.prepare()?;
        // SAFETY: a compute pipeline and its set are bound.
        unsafe { (self.gpu.device.fns.vkCmdDispatch)(cmd, x, y, z) };
        Ok(())
    }

    /// Vertex buffers from slot 0: (buffer, offset, stride) each.
    pub(super) fn vertex_buffers(&mut self, streams: &[(Handle, u64, u32)]) -> Result<(), String> {
        let cmd = self.cmd()?;
        let buffers: Vec<Handle> = streams.iter().map(|s| s.0).collect();
        let offsets: Vec<u64> = streams.iter().map(|s| s.1).collect();
        let strides: Vec<u64> = streams.iter().map(|s| s.2 as u64).collect();
        // SAFETY: one buffer, offset and stride per slot.
        unsafe {
            (self.gpu.device.fns.vkCmdBindVertexBuffers2)(
                cmd,
                0,
                streams.len() as u32,
                buffers.as_ptr(),
                offsets.as_ptr(),
                std::ptr::null(),
                strides.as_ptr(),
            )
        };
        Ok(())
    }

    pub(super) fn index_buffer(&mut self, buffer: Handle, offset: u64) -> Result<(), String> {
        let cmd = self.cmd()?;
        // SAFETY: a buffer made with index usage.
        unsafe { (self.gpu.device.fns.vkCmdBindIndexBuffer)(cmd, buffer, offset, INDEX_UINT32) };
        Ok(())
    }

    /// Copies `bytes` from `src` at `from` to `dst` at `to` (outside rendering).
    pub(super) fn copy_buffer(
        &mut self,
        (dst, to): (Handle, u64),
        (src, from): (Handle, u64),
        bytes: u64,
    ) -> Result<(), String> {
        if bytes == 0 {
            return Ok(());
        }
        let cmd = self.cmd()?;
        self.end_rendering();
        let region = BufferCopy { src_offset: from, dst_offset: to, size: bytes };
        // SAFETY: both ranges are inside their buffers.
        unsafe { (self.gpu.device.fns.vkCmdCopyBuffer)(cmd, src, dst, 1, &region) };
        Ok(())
    }
}
