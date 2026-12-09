//! The material table and the split-sum table on the card. The table
//! (`render::materials`) is a typed buffer of float4s (t40, six per object,
//! the object's number picks its row; each instance carries that number);
//! after the first upload only the span of rows that changed goes up. The split-sum table
//! (`render::brdf::dfg`) is made once, immutable (t41, 32 x 32 float2s), and
//! read with `Load` and blended by hand as the CPU does.

use crate::render::ambient::SkyLight;
use crate::render::brdf::{dfg, DFG_SIZE};
use crate::render::materials::{MaterialRow, ROW_FLOAT4S};
use crate::scene::{Material, Scene};
use crate::sys::d3d11::*;

/// The shader slot of the material table; the split-sum table is the next.
pub const SLOT: u32 = 40;

pub struct GpuMaterials {
    /// The buffer, its view and how many objects it holds.
    rows: Option<(Buffer, ShaderView, usize)>,
    dfg: (Buffer, ShaderView),
    /// What was last uploaded.
    table: Vec<MaterialRow>,
    /// The sky's light (`render::ambient`), for the frame's constants.
    pub sky: SkyLight,
    /// Each object's material as the table was last filled from.
    seen: Vec<Material>,
    /// Rows sent up by the last [`GpuMaterials::sync`] (for tests).
    uploaded: usize,
}

/// Surely the same material: equal color and pattern and the very same
/// finish (or none on both). False may still be the same look; the table
/// is then filled again, and compared row by row before any upload.
fn same_material(a: &Material, b: &Material) -> bool {
    let finish = match (&a.finish, &b.finish) {
        (None, None) => true,
        (Some(x), Some(y)) => std::sync::Arc::ptr_eq(x, y),
        _ => false,
    };
    finish && a.color == b.color && a.pattern == b.pattern
}

/// Copies the first `bytes` of `from` into `to` on the card (a buffer that grew).
pub fn copy_start(ctx: &Context, to: &Buffer, from: &Buffer, bytes: usize) {
    if bytes > 0 {
        let area = TexelBox { left: 0, top: 0, front: 0, right: bytes as u32, bottom: 1, back: 1 };
        ctx.copy_area(&to.0, &from.0, &area);
    }
}

fn view(device: &Device, buffer: &Buffer, format: u32, count: usize) -> Result<ShaderView, String> {
    let desc = ShaderViewDesc { format, view_dimension: SRV_DIMENSION_BUFFER, union: [0, count as u32, 0, 0] };
    device.shader_view(&buffer.0, Some(&desc))
}

impl GpuMaterials {
    pub fn new(device: &Device) -> Result<Self, String> {
        let cells: Vec<u8> = dfg().cells.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let desc = BufferDesc {
            byte_width: cells.len() as u32,
            usage: USAGE_IMMUTABLE,
            bind_flags: BIND_SHADER_RESOURCE,
            ..Default::default()
        };
        let buffer = device.buffer(&desc, Some(&cells))?;
        let dfg_view = view(device, &buffer, FORMAT_R32G32_FLOAT, DFG_SIZE * DFG_SIZE)?;
        Ok(GpuMaterials {
            rows: None,
            dfg: (buffer, dfg_view),
            table: Vec::new(),
            sky: SkyLight::NONE,
            seen: Vec::new(),
            uploaded: 0,
        })
    }

    /// Brings the card's table up to date with `scene`'s objects, and the sky's light with its sky.
    pub fn sync(&mut self, device: &Device, ctx: &Context, scene: &Scene) -> Result<(), String> {
        self.sky.update(&scene.env);
        // Only an object whose material isn't surely the one seen last time
        // (the same finish by pointer) gets its row worked out again; only the
        // span of rows that changed goes up (a spawn: the new objects' rows).
        let n = scene.objects.len();
        let kept = self.seen.len().min(n);
        self.seen.truncate(n);
        self.table.truncate(n);
        let (mut first, mut end) = (usize::MAX, 0);
        for (i, o) in scene.objects.iter().enumerate() {
            if i < kept && same_material(&self.seen[i], &o.material) {
                continue;
            }
            let row = MaterialRow::of(&o.material);
            if i < kept {
                self.seen[i] = o.material.clone();
                if self.table[i] == row {
                    continue;
                }
                self.table[i] = row;
            } else {
                self.seen.push(o.material.clone());
                self.table.push(row);
            }
            (first, end) = (first.min(i), i + 1);
        }
        let need = n.max(1);
        if !matches!(&self.rows, Some((_, _, capacity)) if *capacity >= need) {
            let capacity = need.next_power_of_two().max(256);
            let desc = BufferDesc {
                byte_width: (capacity * std::mem::size_of::<MaterialRow>()) as u32,
                usage: USAGE_DEFAULT,
                bind_flags: BIND_SHADER_RESOURCE,
                ..Default::default()
            };
            let buffer = device.buffer(&desc, None)?;
            let v = view(device, &buffer, FORMAT_R32G32B32A32_FLOAT, capacity * ROW_FLOAT4S)?;
            match self.rows.take() {
                // The kept rows move over on the card; only the changed ones still go up.
                Some((old, _, _)) => copy_start(ctx, &buffer, &old, kept * std::mem::size_of::<MaterialRow>()),
                None => (first, end) = (0, n),
            }
            self.rows = Some((buffer, v, capacity));
        }
        self.uploaded = end.saturating_sub(first);
        if first >= end {
            return Ok(());
        }
        let (buffer, _, _) = self.rows.as_ref().expect("made above");
        let rows = &self.table[first..end];
        // SAFETY: a row is plain floats.
        let bytes = unsafe { std::slice::from_raw_parts(rows.as_ptr().cast::<u8>(), std::mem::size_of_val(rows)) };
        ctx.update_buffer_range(buffer, first * std::mem::size_of::<MaterialRow>(), bytes)
    }

    /// The two views, for `ps_shader_views` at [`SLOT`].
    pub fn views(&self) -> [Option<&ShaderView>; 2] {
        [self.rows.as_ref().map(|r| &r.1), Some(&self.dfg.1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    #[test]
    fn only_the_very_same_finish_counts_as_unchanged() {
        let plain = Material::matte(Vec3::ONE);
        assert!(same_material(&plain, &plain.clone()));
        let rough = plain.clone().with(|f| f.roughness = 0.3);
        assert!(same_material(&rough, &rough.clone()), "a clone shares its finish");
        assert!(!same_material(&plain, &rough));
        let again = plain.clone().with(|f| f.roughness = 0.3);
        assert!(!same_material(&rough, &again), "an equal finish made apart is filled again (rows decide)");
        assert!(!same_material(&plain, &Material::matte(Vec3::ZERO)));
    }

    #[test]
    fn a_spawn_sends_only_the_new_rows_and_a_change_only_its_own() {
        use crate::mesh::Mesh;
        use crate::scene::Object;
        let (device, ctx, _) =
            super::super::open_device(super::super::GpuOptions { software: true, debug: false }).expect("WARP opens");
        let mut gpu = GpuMaterials::new(&device).unwrap();
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        let add = |scene: &mut Scene, k: usize| {
            for i in 0..k {
                scene.add(Object::new(cube, Material::matte(Vec3::new(i as f32 / k as f32, 0.5, 0.2))));
            }
        };
        add(&mut scene, 1000);
        gpu.sync(&device, &ctx, &scene).unwrap();
        assert_eq!(gpu.uploaded, 1000, "the first frame sends every row");
        gpu.sync(&device, &ctx, &scene).unwrap();
        assert_eq!(gpu.uploaded, 0, "a still frame sends nothing");
        add(&mut scene, 30);
        gpu.sync(&device, &ctx, &scene).unwrap();
        assert_eq!(gpu.uploaded, 30, "a spawn sends only the new rows");
        scene.objects[400].material.color = Vec3::ONE;
        gpu.sync(&device, &ctx, &scene).unwrap();
        assert_eq!(gpu.uploaded, 1, "one changed color, one row");
        scene.objects.truncate(500);
        gpu.sync(&device, &ctx, &scene).unwrap();
        assert_eq!((gpu.uploaded, gpu.table.len()), (0, 500), "removed objects at the end send nothing");
        let expected: Vec<MaterialRow> = scene.objects.iter().map(|o| MaterialRow::of(&o.material)).collect();
        assert!(gpu.table == expected, "the table matches the objects");
    }
}
