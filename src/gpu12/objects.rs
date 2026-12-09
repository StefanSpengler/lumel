//! Every object's row on the card, as `gpu::objects` keeps it on Direct3D
//! 11 (the same CPU half: `Objects::update` works out the rows and lists
//! the changed ones): one buffer the vertex shaders read at t96, written in
//! place by `cs_scatter` (the changed rows, as pairs written to the upload
//! ring and read at t97) and by `cs_spin` (spinners' placements from the
//! time alone, their list at t98, only changed entries sent up), both
//! through u4. A store the scene outgrew is made again and filled whole
//! from a staging copy of its own, so a big world's rows (8.8 MB at 50,000
//! objects) never grow the ring for good.

use super::buffers::{Shape, Typed};
use super::images::upload_buffer;
use super::pipelines::{SRV_TABLE, UAV_TABLE};
use super::usage::Use;
use super::D3d12Renderer;
use crate::gpu::objects::{self as rows, Row, ROW};
use crate::gpu::spin::{self, ENTRY_BYTES};
use crate::sys::d3d11::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32B32A32_UINT};
use crate::sys::d3d12::*;

/// The rows' store and how many objects it holds; the spinners' list and how many it holds.
#[derive(Default)]
pub struct Store {
    rows: Option<(Typed, usize)>,
    spinners: Option<(Typed, usize)>,
    /// A view rewritten every frame on the ring: the changed rows' pairs.
    pub patches: Option<CpuHandle>,
}

impl D3d12Renderer {
    /// Sends what `Objects::update` changed (the store made again if the
    /// scene outgrew it, else the changed rows scattered), turns the spinners
    /// to `time`, and binds the rows at t96 for every pass after.
    pub(super) fn sync_objects(&mut self, time: f32) -> Result<(), String> {
        let count = self.instances.objects.rows().len();
        if !matches!(&self.store.rows, Some((_, capacity)) if *capacity >= count.max(1)) {
            if let Some((old, _)) = self.store.rows.take() {
                old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
            }
            let capacity = count.max(1).next_power_of_two().max(1024);
            let floats = (capacity * ROW) as u64;
            let shape =
                Shape { format: FORMAT_R32G32B32A32_FLOAT, element: 16, count: floats, read: true, write: true };
            let store = Typed::new(&self.device, (&mut self.states, &mut self.descriptors), shape, STATE_COPY_DEST)?;
            let rows = self.instances.objects.rows();
            if !rows.is_empty() {
                let staging = upload_buffer(&self.device, super::as_bytes(rows))?;
                let bytes = std::mem::size_of_val(rows) as u64;
                self.frames.list.copy_buffer(self.states.get(store.id), 0, &staging, 0, bytes);
                self.frames.retire(staging.0);
            }
            self.store.rows = Some((store, capacity));
            // Made whole with every row: nothing left to scatter.
            self.instances.objects.forget_patches();
        }
        let (store_id, store_write, store_read) = {
            let (s, _) = self.store.rows.as_ref().expect("made above");
            (s.id, s.write.expect("written"), s.read.expect("read"))
        };
        let n = self.instances.objects.patches().len();
        if n > 0 {
            let written = self.ring.write(
                &self.device,
                &mut self.frames,
                super::as_bytes(self.instances.objects.patches()),
                16,
            )?;
            if self.store.patches.is_none() {
                self.store.patches = Some(self.descriptors.views.take()?);
            }
            let view = self.store.patches.expect("taken above");
            let desc = SrvDesc::buffer(FORMAT_R32G32B32A32_UINT, written.offset / 16, (n * (ROW + 1)) as u32);
            self.device.shader_view(Some(self.ring.buffer()), &desc, view);
            self.binds.srv(&self.descriptors, rows::PATCH_SLOT as usize, Some(view));
            self.binds.changed();
            let at = self.ring.constants(&self.device, &mut self.frames, &[n as u32, 0, 0, 0])?;
            self.states.need(&self.frames.list, &[(store_id, Use::Storage)]);
            self.binds.uav(&self.descriptors, rows::ROWS_SLOT as usize, Some(store_write));
            self.flush_compute()?;
            let pso = self.pipes.compute(&self.device, "cs_scatter")?;
            let list = &self.frames.list;
            list.pipeline(pso);
            list.compute_constants(rows::COUNT_SLOT, at);
            list.dispatch((n as u32).div_ceil(rows::GROUP), 1, 1);
            self.binds.srv(&self.descriptors, rows::PATCH_SLOT as usize, None);
        }
        self.turn_spinners(time, (store_id, store_write))?;
        self.binds.uav(&self.descriptors, rows::ROWS_SLOT as usize, None);
        self.states.need(&self.frames.list, &[(store_id, Use::ShaderRead)]);
        self.binds.srv(&self.descriptors, rows::SLOT as usize, Some(store_read));
        Ok(())
    }

    /// `cs_spin`: every spinner's placement at `time` into the rows (after the scatter).
    fn turn_spinners(
        &mut self,
        time: f32,
        (store, write): (super::usage::ResourceId, CpuHandle),
    ) -> Result<(), String> {
        let n = self.instances.objects.spin.count();
        if n == 0 {
            return Ok(());
        }
        if !matches!(&self.store.spinners, Some((_, capacity)) if *capacity >= n) {
            let capacity = n.next_power_of_two().max(64);
            let shape = Shape {
                format: FORMAT_R32G32B32A32_FLOAT,
                element: 16,
                count: (capacity * ENTRY_BYTES / 16) as u64,
                read: true,
                write: false,
            };
            let fresh = Typed::new(&self.device, (&mut self.states, &mut self.descriptors), shape, STATE_COPY_DEST)?;
            match self.store.spinners.take() {
                // The entries already up move over on the card; only the changed ones still go up.
                Some((old, _)) => {
                    let bytes = (self.instances.objects.spin.on_card().min(n) * ENTRY_BYTES) as u64;
                    self.states.need(&self.frames.list, &[(old.id, Use::CopySource)]);
                    if bytes > 0 {
                        let (to, from) = (self.states.get(fresh.id), self.states.get(old.id));
                        self.frames.list.copy_buffer(to, 0, from, 0, bytes);
                    }
                    old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
                }
                None => self.instances.objects.spin.restale(),
            }
            self.store.spinners = Some((fresh, capacity));
        }
        let (list_id, list_read) = {
            let (s, _) = self.store.spinners.as_ref().expect("made above");
            (s.id, s.read.expect("read"))
        };
        if let Some((first, bytes)) = self.instances.objects.spin.take_changed() {
            let written = self.ring.write(&self.device, &mut self.frames, bytes, 16)?;
            self.states.need(&self.frames.list, &[(list_id, Use::CopyTarget)]);
            let to = self.states.get(list_id);
            self.frames.list.copy_buffer(
                to,
                (first * ENTRY_BYTES) as u64,
                self.ring.buffer(),
                written.offset,
                written.bytes,
            );
        }
        let at = self.ring.constants(&self.device, &mut self.frames, &[n as f32, time, 0.0, 0.0])?;
        // Storage again after the scatter: a UAV barrier, so the spin writes after it.
        self.states.need(&self.frames.list, &[(list_id, Use::ShaderRead), (store, Use::Storage)]);
        self.binds.srv(&self.descriptors, spin::LIST_SLOT as usize, Some(list_read));
        self.binds.uav(&self.descriptors, rows::ROWS_SLOT as usize, Some(write));
        self.flush_compute()?;
        let pso = self.pipes.compute(&self.device, "cs_spin")?;
        let list = &self.frames.list;
        list.pipeline(pso);
        list.compute_constants(spin::CONSTANTS_SLOT, at);
        list.dispatch((n as u32).div_ceil(spin::GROUP), 1, 1);
        self.binds.srv(&self.descriptors, spin::LIST_SLOT as usize, None);
        Ok(())
    }

    /// Sets the compute tables for the current bindings.
    pub(super) fn flush_compute(&mut self) -> Result<(), String> {
        let (srv, uav) = self.binds.tables(&self.device, &mut self.descriptors)?;
        self.frames.list.compute_table(SRV_TABLE, srv);
        self.frames.list.compute_table(UAV_TABLE, uav);
        Ok(())
    }

    /// Every object's row as the card holds it now, row by row (tests hold it to the CPU's). Waits.
    pub fn object_rows(&mut self) -> Result<Vec<Row>, String> {
        let (count, size) = (self.instances.objects.rows().len(), std::mem::size_of_val(self.instances.objects.rows()));
        let Some((store, _)) = self.store.rows.as_ref() else { return Ok(Vec::new()) };
        let id = store.id;
        let bytes = self.read_buffer(id, size as u64)?;
        // SAFETY: a row is plain floats, and `bytes` holds `count` of them.
        Ok((0..count).map(|i| unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<Row>().add(i)) }).collect())
    }
}
