//! The material table: one [`MaterialRow`] per object, indexed by the
//! object's number, holding everything about how it looks (base color and
//! pattern, finish, emissive, image slots as `Scene::textures` indices).
//! Both renderers read their finish from it: the CPU through
//! [`MaterialRow`]'s accessors, the card from the same rows uploaded as a
//! buffer (`materials` in `shaders.hlsl`; each instance carries its object's
//! number), so any later pass that finds an object (a ray's hit, say) can
//! read its whole material from one place. The layout is six float4s:
//!
//! | row | x, y, z | w |
//! |---|---|---|
//! | 0 | base color | pattern: checker tile (above 0), 0 plain, [`MISSING`], [`IMAGE`] |
//! | 1 | checker's second color | base image (-1: none) |
//! | 2 | tile U, tile V, metallic | roughness |
//! | 3 | reflectance, occlusion strength, normal scale | cutout threshold (0: none, [`Material::cutout`]) |
//! | 4 | light given (emissive color times brightness) | 0 |
//! | 5 | normal, occlusion, metal-rough maps | emissive map (each -1: none) |

use crate::math::Vec3;
use crate::scene::{Material, Pattern};

/// Row 0's w for the missing-image checker.
pub const MISSING: f32 = -1.0;
/// Row 0's w for an image.
pub const IMAGE: f32 = -2.0;
/// float4s per row.
pub const ROW_FLOAT4S: usize = 6;

/// One object's material as both renderers read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialRow(pub [[f32; 4]; ROW_FLOAT4S]);

fn slot(index: Option<u32>) -> f32 {
    index.map_or(-1.0, |i| i as f32)
}

impl MaterialRow {
    pub fn of(m: &Material) -> MaterialRow {
        let f = m.finish();
        let c = m.color;
        // The maps go where the image goes; without one, by their own tile.
        let own = f.maps.tile;
        let (pattern, second, image, tile) = match m.pattern {
            Pattern::Plain => (0.0, Vec3::ZERO, -1.0, own),
            Pattern::Checker(k) => (k.tile, k.color, -1.0, own),
            Pattern::Texture(t) => (IMAGE, Vec3::ZERO, t.index as f32, t.tile),
            Pattern::Missing => (MISSING, Vec3::ZERO, -1.0, own),
        };
        let glow = f.glow();
        let maps = f.maps;
        MaterialRow([
            [c.x, c.y, c.z, pattern],
            [second.x, second.y, second.z, image],
            [tile[0], tile[1], f.metallic, f.roughness],
            [f.reflectance, f.occlusion_strength, f.normal_scale, m.cutout().unwrap_or(0.0)],
            [glow.x, glow.y, glow.z, 0.0],
            [slot(maps.normal), slot(maps.occlusion), slot(maps.metal_rough), slot(maps.emissive)],
        ])
    }

    pub fn metallic(&self) -> f32 {
        self.0[2][2]
    }
    pub fn roughness(&self) -> f32 {
        self.0[2][3]
    }
    pub fn reflectance(&self) -> f32 {
        self.0[3][0]
    }
    pub fn occlusion_strength(&self) -> f32 {
        self.0[3][1]
    }
    pub fn normal_scale(&self) -> f32 {
        self.0[3][2]
    }
    /// The alpha below which its image isn't there; 0 for none.
    #[cfg(test)]
    pub fn cutout(&self) -> f32 {
        self.0[3][3]
    }
    pub fn tile(&self) -> [f32; 2] {
        [self.0[2][0], self.0[2][1]]
    }
    /// The light it gives off.
    pub fn glow(&self) -> Vec3 {
        Vec3::new(self.0[4][0], self.0[4][1], self.0[4][2])
    }
    /// The finish maps' `Scene::textures` indices: normal, occlusion, metal-rough, emissive.
    #[cfg(test)]
    pub fn maps(&self) -> [Option<u32>; 4] {
        self.0[5].map(|i| (i >= 0.0).then_some(i as u32))
    }
}

/// Fills `rows` with one row per object of `objects`, in their order.
/// Returns whether any row differs from what `rows` held (the card uploads
/// only then).
pub fn fill<'a>(rows: &mut Vec<MaterialRow>, materials: impl ExactSizeIterator<Item = &'a Material>) -> bool {
    let mut changed = rows.len() != materials.len();
    rows.resize(materials.len(), MaterialRow::default());
    for (row, m) in rows.iter_mut().zip(materials) {
        let new = MaterialRow::of(m);
        if *row != new {
            (*row, changed) = (new, true);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_holds_the_whole_material() {
        let m = Material::checker(Vec3::new(0.1, 0.2, 0.3), Vec3::new(0.4, 0.5, 0.6), 2.0).with(|f| {
            (f.metallic, f.roughness, f.reflectance) = (1.0, 0.25, 0.7);
            (f.emissive, f.emissive_brightness, f.normal_scale, f.occlusion_strength) =
                (Vec3::new(1.0, 0.5, 0.0), 4.0, 0.8, 0.6);
            f.maps.normal = Some(3);
            f.maps.emissive = Some(9);
        });
        let r = MaterialRow::of(&m);
        assert_eq!(r.0[0], [0.1, 0.2, 0.3, 2.0]);
        assert_eq!(r.0[1], [0.4, 0.5, 0.6, -1.0]);
        assert_eq!((r.metallic(), r.roughness(), r.reflectance()), (1.0, 0.25, 0.7));
        assert_eq!((r.glow(), r.normal_scale(), r.occlusion_strength()), (Vec3::new(4.0, 2.0, 0.0), 0.8, 0.6));
        assert_eq!(r.maps(), [Some(3), None, None, Some(9)]);
        let img = MaterialRow::of(&Material::matte(Vec3::ONE).textured(5, [2.0, 3.0]));
        assert_eq!((img.0[0][3], img.0[1][3], img.tile()), (IMAGE, 5.0, [2.0, 3.0]));
        // Maps go where the image goes; without one, by their own tile.
        let own = Material::matte(Vec3::ONE).with(|f| f.maps.tile = [4.0, 0.5]);
        assert_eq!((r.tile(), MaterialRow::of(&own).tile()), ([1.0, 1.0], [4.0, 0.5]));
        let both = Material::matte(Vec3::ONE).with(|f| f.maps.tile = [4.0, 0.5]).textured(5, [2.0, 3.0]);
        assert_eq!(MaterialRow::of(&both).tile(), [2.0, 3.0]);
        // A cutout cuts only an image: a plain color has no alpha.
        let leaf = Material::matte(Vec3::ONE).with(|f| f.cutout = 0.4);
        assert_eq!((MaterialRow::of(&leaf).cutout(), r.cutout()), (0.0, 0.0));
        assert_eq!(MaterialRow::of(&leaf.textured(1, [1.0, 1.0])).cutout(), 0.4);
        assert_eq!(std::mem::size_of::<MaterialRow>(), ROW_FLOAT4S * 16);
    }

    #[test]
    fn filling_says_whether_anything_changed() {
        let mats = vec![Material::matte(Vec3::ONE), Material::matte(Vec3::ZERO).metal(0.2)];
        let mut rows = Vec::new();
        assert!(fill(&mut rows, mats.iter()));
        assert!(!fill(&mut rows, mats.iter()), "the same materials: nothing to upload");
        let mut other = mats.clone();
        other[1].finish_mut().roughness = 0.4;
        assert!(fill(&mut rows, other.iter()));
        assert_eq!(rows[1].roughness(), 0.4);
    }
}
