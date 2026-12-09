//! The material table (t40, six float4s per object) and the split-sum
//! table (t41), as `gpu12/tables.rs` keeps them: the rows in video memory,
//! only the rows that changed copied in from the upload ring each frame;
//! grown by doubling, a new buffer filled from a staging copy of its own.

use super::as_bytes;
use super::context::{Buffer, Gpu};
use super::images::upload_buffer;
use super::memory::Usage;
use super::ring::Ring;
use crate::render::ambient::SkyLight;
use crate::render::brdf::{dfg, DFG_SIZE};
use crate::render::materials::MaterialRow;
use crate::scene::Scene;
use crate::sys::vulkan::*;
use std::ops::Range;

pub const SLOT: usize = 40;

pub struct Tables {
    /// The rows' buffer, its view and how many objects it holds.
    rows: Option<(Buffer, Handle, usize)>,
    dfg: (Buffer, Handle),
    table: Vec<MaterialRow>,
    pub sky: SkyLight,
}

/// Shaders reading a buffer, and copies writing it.
pub const READERS: (u64, u64) =
    (STAGE2_VERTEX_SHADER | STAGE2_FRAGMENT_SHADER | STAGE2_COMPUTE_SHADER, ACCESS2_SHADER_READ);
pub const COPY: (u64, u64) = (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE);

impl Tables {
    pub fn new(gpu: &mut Gpu) -> Result<Tables, String> {
        let cells = &dfg().cells;
        let buffer = upload_buffer(gpu, as_bytes(cells), BUFFER_UNIFORM_TEXEL)?;
        let bytes = (DFG_SIZE * DFG_SIZE * 8) as u64;
        let view = match gpu.device.buffer_view(buffer.handle, FORMAT_R32G32_SFLOAT, 0, bytes) {
            Ok(v) => v,
            Err(e) => {
                gpu.free_buffer(buffer);
                return Err(e);
            }
        };
        Ok(Tables { rows: None, dfg: (buffer, view), table: Vec::new(), sky: SkyLight::NONE })
    }

    /// Brings the rows up to `scene`'s objects.
    pub fn sync(&mut self, gpu: &mut Gpu, ring: &mut Ring, scene: &Scene) -> Result<(), String> {
        self.sky.update(&scene.env);
        let changed = refill(&mut self.table, scene);
        let need = self.table.len().max(1);
        let fits = matches!(&self.rows, Some((_, _, capacity)) if *capacity >= need);
        if fits && changed.is_none() {
            return Ok(());
        }
        if !fits {
            let capacity = need.next_power_of_two().max(256);
            let bytes = (capacity * std::mem::size_of::<MaterialRow>()) as u64;
            let buffer = gpu.buffer(bytes, BUFFER_UNIFORM_TEXEL | BUFFER_TRANSFER_DST, Usage::Device)?;
            let view = match gpu.device.buffer_view(buffer.handle, FORMAT_R32G32B32A32_SFLOAT, 0, bytes) {
                Ok(v) => v,
                Err(e) => {
                    gpu.free_buffer(buffer);
                    return Err(e);
                }
            };
            if let Some((old, old_view, _)) = self.rows.replace((buffer, view, capacity)) {
                gpu.retire(Kind::BufferView, old_view);
                gpu.retire_buffer(old);
            }
        }
        gpu.barrier(&[MemoryBarrier2::new((READERS.0, 0), COPY)], &[])?;
        let rows = self.rows.as_ref().expect("made above").0.handle;
        let cmd = gpu.cmd()?;
        if let (true, Some(range)) = (fits, changed) {
            // Only the rows that changed, so animating one material costs one row, not the table.
            let at = (range.start * std::mem::size_of::<MaterialRow>()) as u64;
            let w = ring.write(gpu, as_bytes(&self.table[range]), 16)?;
            let region = BufferCopy { src_offset: w.offset, dst_offset: at, size: w.bytes };
            // SAFETY: both ranges are inside their buffers.
            unsafe { (gpu.device.fns.vkCmdCopyBuffer)(cmd, w.buffer, rows, 1, &region) };
        } else {
            // A new buffer is filled from a staging copy of its own (a big world's table would
            // otherwise grow the ring for good).
            let bytes = as_bytes(&self.table);
            let staging = upload_buffer(gpu, bytes, BUFFER_TRANSFER_SRC)?;
            let region = BufferCopy { src_offset: 0, dst_offset: 0, size: bytes.len() as u64 };
            // SAFETY: both ranges are inside their buffers.
            unsafe { (gpu.device.fns.vkCmdCopyBuffer)(cmd, staging.handle, rows, 1, &region) };
            gpu.retire_buffer(staging);
        }
        gpu.barrier(&[MemoryBarrier2::new(COPY, READERS)], &[])
    }

    /// The views for t40 and t41.
    pub fn views(&self) -> (Option<Handle>, Handle) {
        (self.rows.as_ref().map(|r| r.1), self.dfg.1)
    }

    pub fn release(self, gpu: &mut Gpu) {
        if let Some((b, v, _)) = self.rows {
            gpu.retire(Kind::BufferView, v);
            gpu.retire_buffer(b);
        }
        gpu.retire(Kind::BufferView, self.dfg.1);
        gpu.retire_buffer(self.dfg.0);
    }
}

/// Fills `rows` from `scene`'s objects, saying which rows changed (new ones included); `None` when none did.
fn refill(rows: &mut Vec<MaterialRow>, scene: &Scene) -> Option<Range<usize>> {
    let (old, n) = (rows.len(), scene.objects.len());
    rows.resize(n, MaterialRow::default());
    let mut changed = (n > old).then_some(old..n);
    for (i, (row, o)) in rows.iter_mut().zip(&scene.objects).enumerate() {
        let new = MaterialRow::of(&o.material);
        if *row != new {
            *row = new;
            changed = Some(changed.map_or(i..i + 1, |r| r.start.min(i)..r.end.max(i + 1)));
        }
    }
    changed
}
