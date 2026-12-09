//! Every object's row on the card, as `gpu12/objects.rs` (the same CPU
//! half, `gpu::objects`): one typed buffer the vertex shaders read at t96,
//! written in place by `cs_scatter` (the changed rows, as pairs in the ring
//! read at t97) and by `cs_spin` (spinners turned from the time alone, their
//! list at t98), both through u4. A store the scene outgrew is made again
//! and filled whole from a staging copy of its own.

use super::binds::{Constants, View};
use super::buffers::{Shape, Typed};
use super::images::upload_buffer;
use super::VulkanRenderer;
use crate::gpu::objects::{self as rows, Row, ROW};
use crate::gpu::spin::{self, ENTRY_BYTES};
use crate::gpu12::usage::Use;
use crate::sys::vulkan::*;

/// The rows' store and how many objects it holds; the spinners' list and how many it holds.
#[derive(Default)]
pub struct Store {
    pub rows: Option<(Typed, usize)>,
    pub spinners: Option<(Typed, usize)>,
}

impl VulkanRenderer {
    /// Sends what `Objects::update` changed, turns the spinners to `time`, and binds the rows
    /// at t96 for every pass after.
    pub(super) fn sync_objects(&mut self, time: f32) -> Result<(), String> {
        let count = self.instances.objects.rows().len();
        if !matches!(&self.store.rows, Some((_, capacity)) if *capacity >= count.max(1)) {
            if let Some((old, _)) = self.store.rows.take() {
                old.release(&mut self.states, &mut self.gpu);
            }
            let capacity = count.max(1).next_power_of_two().max(1024);
            let shape = Shape {
                format: FORMAT_R32G32B32A32_SFLOAT,
                element: 16,
                count: (capacity * ROW) as u64,
                write: true,
                draws: false,
            };
            let store = Typed::new(&mut self.gpu, &mut self.states, shape)?;
            let rows = self.instances.objects.rows();
            if !rows.is_empty() {
                let bytes = super::as_bytes(rows);
                let len = bytes.len() as u64;
                let staging = upload_buffer(&mut self.gpu, bytes, BUFFER_TRANSFER_SRC)?;
                self.need(&[(store.id, Use::CopyTarget)])?;
                let to = self.states.buffer(store.id).handle;
                self.copy_buffer((to, 0), (staging.handle, 0), len)?;
                self.gpu.retire_buffer(staging);
            }
            self.store.rows = Some((store, capacity));
            // Made whole with every row: nothing left to scatter.
            self.instances.objects.forget_patches();
        }
        let store = self.store.rows.as_ref().expect("made above").0;
        let n = self.instances.objects.patches().len();
        if n > 0 {
            let align = self.gpu.limits.min_texel_buffer_offset_alignment.max(16);
            let patches = super::as_bytes(self.instances.objects.patches());
            let written = self.ring.write(&mut self.gpu, patches, align)?;
            let view =
                self.gpu.device.buffer_view(written.buffer, FORMAT_R32G32B32A32_UINT, written.offset, written.bytes)?;
            self.gpu.retire(Kind::BufferView, view); // destroyed once this frame is done with it
            self.binds.srv(rows::PATCH_SLOT as usize, View::Texel(view));
            let at = self.ring.constants(&mut self.gpu, &[n as u32, 0, 0, 0])?;
            self.binds.cbv(rows::COUNT_SLOT as usize, Some(Constants::ring(at)));
            self.need(&[(store.id, Use::Storage)])?;
            self.binds.uav(rows::ROWS_SLOT as usize, View::Texel(store.view));
            self.compute("cs_scatter")?;
            self.dispatch((n as u32).div_ceil(rows::GROUP), 1, 1)?;
            self.binds.srv(rows::PATCH_SLOT as usize, View::None);
        }
        self.turn_spinners(time, store)?;
        self.binds.uav(rows::ROWS_SLOT as usize, View::None);
        self.need(&[(store.id, Use::ShaderRead)])?;
        self.binds.srv(rows::SLOT as usize, View::Texel(store.view));
        Ok(())
    }

    /// `cs_spin`: every spinner's placement at `time` into the rows (after the scatter).
    fn turn_spinners(&mut self, time: f32, store: Typed) -> Result<(), String> {
        let n = self.instances.objects.spin.count();
        if n == 0 {
            return Ok(());
        }
        if !matches!(&self.store.spinners, Some((_, capacity)) if *capacity >= n) {
            let capacity = n.next_power_of_two().max(64);
            let count = (capacity * ENTRY_BYTES / 16) as u64;
            let shape = Shape { format: FORMAT_R32G32B32A32_SFLOAT, element: 16, count, write: false, draws: false };
            let fresh = Typed::new(&mut self.gpu, &mut self.states, shape)?;
            match self.store.spinners.take() {
                // The entries already up move over on the card; only the changed ones still go up.
                Some((old, _)) => {
                    let bytes = (self.instances.objects.spin.on_card().min(n) * ENTRY_BYTES) as u64;
                    self.need(&[(old.id, Use::CopySource), (fresh.id, Use::CopyTarget)])?;
                    let (to, from) = (self.states.buffer(fresh.id).handle, self.states.buffer(old.id).handle);
                    self.copy_buffer((to, 0), (from, 0), bytes)?;
                    old.release(&mut self.states, &mut self.gpu);
                }
                None => self.instances.objects.spin.restale(),
            }
            self.store.spinners = Some((fresh, capacity));
        }
        let list = self.store.spinners.as_ref().expect("made above").0;
        if let Some((first, bytes)) = self.instances.objects.spin.take_changed() {
            let written = self.ring.write(&mut self.gpu, bytes, 16)?;
            self.need(&[(list.id, Use::CopyTarget)])?;
            let to = self.states.buffer(list.id).handle;
            self.copy_buffer((to, (first * ENTRY_BYTES) as u64), (written.buffer, written.offset), written.bytes)?;
        }
        let at = self.ring.constants(&mut self.gpu, &[n as f32, time, 0.0, 0.0])?;
        // Storage again after the scatter: a barrier, so the spin writes after it.
        self.need(&[(list.id, Use::ShaderRead), (store.id, Use::Storage)])?;
        self.binds.srv(spin::LIST_SLOT as usize, View::Texel(list.view));
        self.binds.uav(rows::ROWS_SLOT as usize, View::Texel(store.view));
        self.binds.cbv(spin::CONSTANTS_SLOT as usize, Some(Constants::ring(at)));
        self.compute("cs_spin")?;
        self.dispatch((n as u32).div_ceil(spin::GROUP), 1, 1)?;
        self.binds.srv(spin::LIST_SLOT as usize, View::None);
        Ok(())
    }

    /// Every object's row as the card holds it now (tests hold it to the CPU's). Waits.
    pub fn object_rows(&mut self) -> Result<Vec<Row>, String> {
        let (count, size) = (self.instances.objects.rows().len(), std::mem::size_of_val(self.instances.objects.rows()));
        let Some((store, _)) = self.store.rows.as_ref() else { return Ok(Vec::new()) };
        let bytes = self.read_buffer(store.id, size as u64)?;
        // SAFETY: a row is plain floats, and `bytes` holds `count` of them.
        Ok((0..count).map(|i| unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<Row>().add(i)) }).collect())
    }

    /// Retires the rows and spinners.
    pub(super) fn release_objects(&mut self) {
        for (t, _) in [self.store.rows.take(), self.store.spinners.take()].into_iter().flatten() {
            t.release(&mut self.states, &mut self.gpu);
        }
    }
}
