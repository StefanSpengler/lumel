//! How a surface looks: base color and its pattern (plain, a checkerboard,
//! an image, or the missing-image checker), and its [`Finish`]: metal or
//! not, how rough, how much a non-metal reflects, the light it gives, and
//! the images that vary those across it. Both renderers read the pattern in
//! one place (`render::surface` and `surface_albedo` in `shaders.hlsl`) and
//! light the finish with one model (`render::brdf`).
//!
//! The finish sits behind an [`Arc`]: `Object` must stay within two cache
//! lines (`scene/mod.rs`), most objects use the default finish (none
//! stored), and a scene's copies share theirs until one is changed
//! ([`Material::finish_mut`] copies it then).
//!
//! The old highlight lines map onto the finish ([`legacy_shiny`],
//! [`legacy_reflect`]), so old scene files keep loading.

use crate::math::Vec3;
use std::sync::Arc;

/// A second color laid out in squares on the X/Z plane (for floors).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checker {
    pub color: Vec3,
    /// Side length of one square, in world units.
    pub tile: f32,
}

/// An image on a surface: which one, and how often it repeats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureUse {
    /// Index into `Scene::textures`. One past the end draws as missing.
    pub index: u32,
    /// Repeats along U and V: per metre on shapes (the image is projected
    /// from the object's sides), per UV unit on models with UVs.
    pub tile: [f32; 2],
}

/// What covers a surface besides its base color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    /// The base color all over.
    Plain,
    /// Squares of the base color and a second color on the world's X/Z plane.
    Checker(Checker),
    /// An image, multiplied by the base color (white shows it as it is).
    Texture(TextureUse),
    /// The image couldn't be read: magenta and black squares that stick to
    /// the object, so the problem shows.
    Missing,
}

/// Images that vary the finish across a surface, each an index into
/// `Scene::textures` (read as data, not color, except `emissive`). They
/// follow the base image's place and tile (`TextureUse::tile`, or 1 when
/// the object shows no image).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Maps {
    /// Repeats across and down when the object shows no image (with one,
    /// the maps take the image's tile).
    pub tile: [f32; 2],
    /// Tangent-space normals, +Y up (OpenGL and glTF convention).
    pub normal: Option<u32>,
    /// Red: how much sky light reaches each point (1 all, 0 none).
    pub occlusion: Option<u32>,
    /// glTF's metallic-roughness image: green times roughness, blue times metallic.
    pub metal_rough: Option<u32>,
    /// Color times the emissive color (sRGB, like the base image).
    pub emissive: Option<u32>,
}

impl Default for Maps {
    fn default() -> Self {
        DEFAULT_FINISH.maps
    }
}

impl Maps {
    pub fn any(&self) -> bool {
        self.normal.is_some() || self.occlusion.is_some() || self.metal_rough.is_some() || self.emissive.is_some()
    }
}

/// A surface's physically based finish (`render::brdf` has the model).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    /// 0 a non-metal (plastic, wood, stone), 1 a metal (its color is what it reflects).
    pub metallic: f32,
    /// Perceptual roughness, 0 a mirror to 1 fully rough.
    pub roughness: f32,
    /// A non-metal's head-on reflection: 0.16 reflectance² (0.5 is 4%, most materials).
    pub reflectance: f32,
    /// The color of the light it gives off, 0 to 1 (black: none).
    pub emissive: Vec3,
    /// What the emissive color is times, in the units of lights (1: as bright
    /// as a white matte surface lit by a light of brightness 1).
    pub emissive_brightness: f32,
    /// How strongly the normal map bends the surface (its X and Y times this).
    pub normal_scale: f32,
    /// How much the occlusion map darkens the sky's light, 0 to 1.
    pub occlusion_strength: f32,
    /// Alpha cutout: where the base image's alpha is below this (0 to 1)
    /// the surface isn't there: no color, no depth, no shadow. 0 is off
    /// ([`Material::cutout`]).
    pub cutout: f32,
    pub maps: Maps,
}

/// The finish of an object that says nothing about it: a non-metal of
/// middling roughness reflecting 4% head-on (paint, plastic), giving no light.
pub const DEFAULT_FINISH: Finish = Finish {
    metallic: 0.0,
    roughness: 0.5,
    reflectance: 0.5,
    emissive: Vec3::ZERO,
    emissive_brightness: 1.0,
    normal_scale: 1.0,
    occlusion_strength: 1.0,
    cutout: 0.0,
    maps: Maps { tile: [1.0, 1.0], normal: None, occlusion: None, metal_rough: None, emissive: None },
};

impl Finish {
    /// The light it gives off: its emissive color times its brightness.
    pub fn glow(&self) -> Vec3 {
        self.emissive * self.emissive_brightness
    }
}

/// The finish the old `shiny STRENGTH POWER` line meant. Power is a
/// Blinn-Phong exponent: roughness `(2 / (power + 2))^(1/4)` (Walter et al.
/// 2007, `α² = 2 / (n + 2)`, `α = r²`). The old highlight's strength grew in
/// a straight line; f0 grows with reflectance squared, so reflectance is
/// `0.5 sqrt(strength)` (strength 1 is the usual 4%), at most 1.
pub fn legacy_shiny(strength: f32, power: f32) -> (f32, f32) {
    let roughness = (2.0 / (power.max(0.0) + 2.0)).sqrt().sqrt();
    let reflectance = (0.5 * strength.max(0.0).sqrt()).min(1.0);
    (roughness, reflectance)
}

/// The reflectance the old `reflect AMOUNT` line meant: it mirrored the sky
/// with `AMOUNT` of it head-on, so f0 = AMOUNT: reflectance `sqrt(AMOUNT /
/// 0.16)`, at most 1 (16%, the most a non-metal reflects; brighter mirrors
/// are metals now: `metallic 1`).
pub fn legacy_reflect(amount: f32) -> f32 {
    (amount.max(0.0) / 0.16).sqrt().min(1.0)
}

#[derive(Clone, Debug)]
pub struct Material {
    /// Base color, linear RGB 0..1 (a metal's reflection color).
    pub color: Vec3,
    pub pattern: Pattern,
    /// `None`: [`DEFAULT_FINISH`]. Read it with [`Material::finish`].
    pub finish: Option<Arc<Finish>>,
}

/// Two materials are the same when they look the same: a stored default finish equals none.
impl PartialEq for Material {
    fn eq(&self, o: &Material) -> bool {
        self.color == o.color && self.pattern == o.pattern && self.finish() == o.finish()
    }
}

impl Material {
    /// The default finish in `color`.
    pub const fn matte(color: Vec3) -> Self {
        Self { color, pattern: Pattern::Plain, finish: None }
    }

    /// `color` with the finish the old `shiny STRENGTH POWER` meant ([`legacy_shiny`]).
    pub fn shiny(color: Vec3, strength: f32, power: f32) -> Self {
        let (roughness, reflectance) = legacy_shiny(strength, power);
        Self::matte(color).with(|f| (f.roughness, f.reflectance) = (roughness, reflectance))
    }

    pub const fn checker(a: Vec3, b: Vec3, tile: f32) -> Self {
        Self { color: a, pattern: Pattern::Checker(Checker { color: b, tile }), finish: None }
    }

    /// The same material with its finish changed by `change`.
    pub fn with(mut self, change: impl FnOnce(&mut Finish)) -> Self {
        change(self.finish_mut());
        self
    }

    /// The same material as a metal (`metallic` 1) of `roughness`.
    pub fn metal(self, roughness: f32) -> Self {
        self.with(|f| (f.metallic, f.roughness) = (1.0, roughness))
    }

    /// The same material with the old `reflect AMOUNT` mapped on ([`legacy_reflect`]).
    pub fn reflective(self, amount: f32) -> Self {
        self.with(|f| f.reflectance = f.reflectance.max(legacy_reflect(amount)))
    }

    /// The same material showing image `index` of the scene, `tile` times per metre (or UV unit).
    pub const fn textured(mut self, index: u32, tile: [f32; 2]) -> Self {
        self.pattern = Pattern::Texture(TextureUse { index, tile });
        self
    }

    /// Its finish ([`DEFAULT_FINISH`] when none is stored).
    pub fn finish(&self) -> &Finish {
        self.finish.as_deref().unwrap_or(&DEFAULT_FINISH)
    }

    /// Its finish to change: stored first if it had none, copied first if shared.
    pub fn finish_mut(&mut self) -> &mut Finish {
        Arc::make_mut(self.finish.get_or_insert_with(|| Arc::new(DEFAULT_FINISH)))
    }

    /// Its cutout threshold when it can cut anything: above 0 on an image
    /// (plain colors and the missing checker have no alpha, so they stay
    /// whole). Every pass that draws or casts it tests the image's alpha
    /// against it (`render::surface::coverage`).
    pub fn cutout(&self) -> Option<f32> {
        let t = self.finish().cutout;
        (t > 0.0 && matches!(self.pattern, Pattern::Texture(_))).then_some(t)
    }

    /// The checker, if the pattern is one.
    pub fn checker_pattern(&self) -> Option<Checker> {
        match self.pattern {
            Pattern::Checker(c) => Some(c),
            _ => None,
        }
    }

    /// True for an image, the missing-image checker or any finish map:
    /// what needs the object's own frame and screen derivatives, not just
    /// the world position.
    pub fn is_textured(&self) -> bool {
        matches!(self.pattern, Pattern::Texture(_) | Pattern::Missing) || self.finish().maps.any()
    }

    /// Base color at a world position for plain and checkered materials
    /// (applies the checkerboard). Images are read in `render::surface`.
    pub fn albedo_at(&self, p: Vec3) -> Vec3 {
        match self.pattern {
            Pattern::Checker(c)
                if ((p.x / c.tile).floor() as i64 + (p.z / c.tile).floor() as i64).rem_euclid(2) == 1 =>
            {
                c.color
            }
            _ => self.color,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_alternates_including_negative_coordinates() {
        let m = Material::checker(Vec3::ONE, Vec3::ZERO, 1.0);
        let at = |x: f32, z: f32| m.albedo_at(Vec3::new(x, 0.0, z));
        assert_eq!(at(0.5, 0.5), Vec3::ONE);
        assert_eq!(at(1.5, 0.5), Vec3::ZERO);
        assert_eq!(at(-0.5, 0.5), Vec3::ZERO);
        assert_eq!(at(-0.5, -0.5), Vec3::ONE);
    }

    #[test]
    fn a_pattern_is_no_bigger_than_the_checker_it_replaced() {
        // `Object` must stay within 128 bytes (scene/mod.rs); Option<Checker> was 20.
        assert!(std::mem::size_of::<Pattern>() <= 20, "{}", std::mem::size_of::<Pattern>());
        assert!(std::mem::size_of::<Material>() <= 40, "{}", std::mem::size_of::<Material>());
        let m = Material::matte(Vec3::ONE).textured(2, [3.0, 1.0]);
        assert!(m.is_textured() && m.checker_pattern().is_none());
        assert_eq!(m.pattern, Pattern::Texture(TextureUse { index: 2, tile: [3.0, 1.0] }));
        assert_eq!(Material::checker(Vec3::ONE, Vec3::ZERO, 2.0).checker_pattern().map(|c| c.tile), Some(2.0));
    }

    #[test]
    fn a_finish_is_shared_until_one_copy_changes() {
        let a = Material::matte(Vec3::ONE).metal(0.3);
        let mut b = a.clone();
        assert!(Arc::ptr_eq(a.finish.as_ref().unwrap(), b.finish.as_ref().unwrap()));
        b.finish_mut().roughness = 0.9;
        assert_eq!((a.finish().roughness, b.finish().roughness), (0.3, 0.9), "the other copy keeps its own");
        let mut plain = Material::matte(Vec3::ONE);
        assert!(plain.finish.is_none() && *plain.finish() == DEFAULT_FINISH);
        plain.finish_mut();
        assert_eq!(plain, Material::matte(Vec3::ONE), "a stored default finish is the same material");
        let mapped = Material::matte(Vec3::ONE).with(|f| f.maps.normal = Some(0));
        assert!(mapped.is_textured(), "a map needs the textured path");
    }

    #[test]
    fn old_highlight_lines_map_onto_the_finish() {
        // Power 8: α² = 2/10, r = 0.2^(1/4). Strength 1 is the usual 4% (reflectance 0.5).
        let (r, f) = legacy_shiny(1.0, 8.0);
        assert!((r - 0.668_740_3).abs() < 1e-6 && f == 0.5, "{r} {f}");
        assert_eq!(legacy_shiny(16.0, 2.0).1, 1.0, "at most 1");
        // Sharper highlights are smoother; a stronger one reflects more.
        assert!(legacy_shiny(1.0, 200.0).0 < legacy_shiny(1.0, 40.0).0);
        assert!(legacy_shiny(0.1, 40.0).1 < legacy_shiny(2.0, 40.0).1);
        assert_eq!(legacy_reflect(0.04), 0.5);
        assert_eq!(legacy_reflect(0.75), 1.0, "a non-metal reflects at most 16%");
        let old = Material::shiny(Vec3::ONE, 1.0, 8.0).reflective(0.02);
        assert_eq!(old.finish().reflectance, 0.5, "reflect never lowers what shiny gave");
    }
}
