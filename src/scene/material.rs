//! How a surface looks: base color and its pattern (plain, a checkerboard,
//! an image, or the missing-image checker), the sun's highlight, and how
//! much it mirrors the sky. Both renderers read the pattern in one place
//! (`render::surface` and `surface_albedo` in `shaders.hlsl`).

use crate::math::Vec3;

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Base color, linear RGB 0..1.
    pub color: Vec3,
    pub pattern: Pattern,
    /// Strength of the sun's highlight.
    pub specular: f32,
    /// Size of the highlight: higher = smaller and sharper.
    pub shininess: f32,
    /// How much of the sky the surface mirrors when looked at straight on
    /// (0 = none, 1 = a perfect mirror). Grazing angles always mirror more.
    pub reflectivity: f32,
}

impl Material {
    /// Rough surface: almost no highlight, no reflection.
    pub const fn matte(color: Vec3) -> Self {
        Self { color, pattern: Pattern::Plain, specular: 0.04, shininess: 8.0, reflectivity: 0.0 }
    }

    pub const fn shiny(color: Vec3, specular: f32, shininess: f32) -> Self {
        Self { color, pattern: Pattern::Plain, specular, shininess, reflectivity: 0.0 }
    }

    pub const fn checker(a: Vec3, b: Vec3, tile: f32) -> Self {
        Self { pattern: Pattern::Checker(Checker { color: b, tile }), ..Self::matte(a) }
    }

    pub const fn reflective(mut self, amount: f32) -> Self {
        self.reflectivity = amount;
        self
    }

    /// The same material showing image `index` of the scene, `tile` times per metre (or UV unit).
    pub const fn textured(mut self, index: u32, tile: [f32; 2]) -> Self {
        self.pattern = Pattern::Texture(TextureUse { index, tile });
        self
    }

    /// The checker, if the pattern is one.
    pub fn checker_pattern(&self) -> Option<Checker> {
        match self.pattern {
            Pattern::Checker(c) => Some(c),
            _ => None,
        }
    }

    /// True for an image or the missing-image checker: patterns that need
    /// the object's own frame and screen derivatives, not just the world position.
    pub fn is_textured(&self) -> bool {
        matches!(self.pattern, Pattern::Texture(_) | Pattern::Missing)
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
        let m = Material::matte(Vec3::ONE).textured(2, [3.0, 1.0]);
        assert!(m.is_textured() && m.checker_pattern().is_none());
        assert_eq!(m.pattern, Pattern::Texture(TextureUse { index: 2, tile: [3.0, 1.0] }));
        assert_eq!(Material::checker(Vec3::ONE, Vec3::ZERO, 2.0).checker_pattern().map(|c| c.tile), Some(2.0));
    }
}
