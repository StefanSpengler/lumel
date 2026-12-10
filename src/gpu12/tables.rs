//! The material table (t40, `render::materials`, six float4s per object)
//! and the split-sum table (t41, `render::brdf::dfg`). The material table lives in the card's memory and the rows
//! that changed are copied from the upload ring (a frame in flight keeps reading
//! the old rows until the copy, which waits behind it on the queue); it grows
//! by doubling, the old buffer released once the card is past it, and a new
//! buffer is filled from a staging buffer of its own.

use super::as_bytes;
use super::descriptors::Descriptors;
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::ring::Ring;
use crate::render::ambient::SkyLight;
use crate::render::brdf::{dfg, DFG_SIZE};
use crate::render::materials::{MaterialRow, ROW_FLOAT4S};
use crate::scene::Scene;
use crate::sys::d3d12::*;
use crate::sys::dxgi::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32_FLOAT};
use std::ops::Range;

pub const SLOT: usize = 40;
const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;

pub struct Tables {
    /// The rows' buffer, its view and how many objects it holds.
    rows: Option<(Resource, CpuHandle, usize)>,
    dfg: (Resource, CpuHandle),
    table: Vec<MaterialRow>,
    pub sky: SkyLight,
}

impl Tables {
    pub fn new(device: &Device, d: &mut Descriptors) -> Result<Tables, String> {
        let cells = &dfg().cells;
        let buffer = upload_buffer(device, as_bytes(cells))?;
        let view = d.views.take()?;
        device.shader_view(Some(&buffer), &SrvDesc::buffer(FORMAT_R32G32_FLOAT, 0, (DFG_SIZE * DFG_SIZE) as u32), view);
        Ok(Tables { rows: None, dfg: (buffer, view), table: Vec::new(), sky: SkyLight::NONE })
    }

    /// Brings the rows up to `scene`'s objects (copies recorded on `frames`' list).
    pub fn sync(
        &mut self,
        device: &Device,
        (frames, ring, d): (&mut Frames, &mut Ring, &mut Descriptors),
        scene: &Scene,
    ) -> Result<(), String> {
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
            let buffer = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes, 0), READ, None)?;
            let view = d.views.take()?;
            let count = (capacity * ROW_FLOAT4S) as u32;
            device.shader_view(Some(&buffer), &SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, 0, count), view);
            if let Some((old, old_view, _)) = self.rows.replace((buffer, view, capacity)) {
                d.views.give(old_view);
                frames.retire(old.0);
            }
        }
        let bytes = as_bytes(&self.table);
        let (rows, _, _) = self.rows.as_ref().expect("made above");
        frames.list.barriers(&[transition(rows, READ, STATE_COPY_DEST)]);
        if let (true, Some(range)) = (fits, changed) {
            // Only the rows that changed, so animating one material costs one row, not the table.
            let at = (range.start * std::mem::size_of::<MaterialRow>()) as u64;
            let written = ring.write(device, frames, as_bytes(&self.table[range]), 16)?;
            frames.list.copy_buffer(rows, at, ring.buffer(), written.offset, written.bytes);
        } else {
            // A new buffer is filled from a staging copy of its own: a big world's whole table
            // (4.8 MB at 50k objects) would otherwise grow the ring for good, three times over.
            let staging = upload_buffer(device, bytes)?;
            frames.list.copy_buffer(rows, 0, &staging, 0, bytes.len() as u64);
            frames.retire(staging.0);
        }
        frames.list.barriers(&[transition(rows, STATE_COPY_DEST, READ)]);
        Ok(())
    }

    /// The two views for t40 and t41.
    pub fn views(&self) -> (Option<CpuHandle>, CpuHandle) {
        (self.rows.as_ref().map(|r| r.1), self.dfg.1)
    }
}

/// Fills `rows` from `scene`'s objects as `materials::fill` does, saying which
/// rows changed (new ones included); `None` when none did.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    #[test]
    fn a_spawn_sends_only_the_new_rows_and_a_change_only_its_own() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        let add = |scene: &mut Scene, k: usize| {
            for i in 0..k {
                scene.add(Object::new(cube, Material::matte(Vec3::new(i as f32 / k as f32, 0.5, 0.2))));
            }
        };
        let mut rows = Vec::new();
        add(&mut scene, 1000);
        assert_eq!(refill(&mut rows, &scene), Some(0..1000), "the first frame sends every row");
        assert_eq!(refill(&mut rows, &scene), None, "a still frame sends nothing");
        add(&mut scene, 30);
        assert_eq!(refill(&mut rows, &scene), Some(1000..1030), "a spawn sends only the new rows");
        scene.objects[400].material.color = Vec3::ONE;
        assert_eq!(refill(&mut rows, &scene), Some(400..401), "one changed color, one row");
        scene.objects.truncate(500);
        assert_eq!((refill(&mut rows, &scene), rows.len()), (None, 500), "removed objects at the end send nothing");
        let expected: Vec<MaterialRow> = scene.objects.iter().map(|o| MaterialRow::of(&o.material)).collect();
        assert!(rows == expected, "the table matches the objects");
    }
}
