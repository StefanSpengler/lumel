//! The material table and the split-sum table on the card. The table
//! (`render::materials`) is uploaded whole as a typed buffer of float4s
//! (t40, six per object, the object's number picks its row; each instance
//! carries that number), again only when a row changed. The split-sum table
//! (`render::brdf::dfg`) is made once, immutable (t41, 32 x 32 float2s), and
//! read with `Load` and blended by hand as the CPU does.

use crate::render::ambient::SkyLight;
use crate::render::brdf::{dfg, DFG_SIZE};
use crate::render::materials::{fill, MaterialRow, ROW_FLOAT4S};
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
        })
    }

    /// Brings the card's table up to date with `scene`'s objects, and the sky's light with its sky.
    pub fn sync(&mut self, device: &Device, ctx: &Context, scene: &Scene) -> Result<(), String> {
        self.sky.update(&scene.env);
        // The usual frame: every material is the one seen last time (the same
        // finish by pointer), so no row needs working out again.
        let same = self.seen.len() == scene.objects.len()
            && self.rows.is_some()
            && self.seen.iter().zip(&scene.objects).all(|(m, o)| same_material(m, &o.material));
        if same {
            return Ok(());
        }
        self.seen.clear();
        self.seen.extend(scene.objects.iter().map(|o| o.material.clone()));
        let changed = fill(&mut self.table, scene.objects.iter().map(|o| &o.material));
        let need = self.table.len().max(1);
        let fits = matches!(&self.rows, Some((_, _, capacity)) if *capacity >= need);
        if fits && !changed {
            return Ok(());
        }
        if !fits {
            let capacity = need.next_power_of_two().max(256);
            let desc = BufferDesc {
                byte_width: (capacity * std::mem::size_of::<MaterialRow>()) as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_SHADER_RESOURCE,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            let buffer = device.buffer(&desc, None)?;
            let v = view(device, &buffer, FORMAT_R32G32B32A32_FLOAT, capacity * ROW_FLOAT4S)?;
            self.rows = Some((buffer, v, capacity));
        }
        let (buffer, _, _) = self.rows.as_ref().expect("made above");
        let bytes = unsafe {
            std::slice::from_raw_parts(self.table.as_ptr().cast::<u8>(), std::mem::size_of_val(&self.table[..]))
        };
        ctx.write_buffer(buffer, bytes)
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
}
