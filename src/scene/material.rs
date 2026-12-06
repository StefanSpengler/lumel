//! How a surface looks: base color (optionally a checkerboard), the sun's
//! highlight, and how much it mirrors the sky.

use crate::math::Vec3;

/// A second color laid out in squares on the X/Z plane (for floors).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checker {
    pub color: Vec3,
    /// Side length of one square, in world units.
    pub tile: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Base color, linear RGB 0..1.
    pub color: Vec3,
    pub checker: Option<Checker>,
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
        Self { color, checker: None, specular: 0.04, shininess: 8.0, reflectivity: 0.0 }
    }

    pub const fn shiny(color: Vec3, specular: f32, shininess: f32) -> Self {
        Self { color, checker: None, specular, shininess, reflectivity: 0.0 }
    }

    pub const fn checker(a: Vec3, b: Vec3, tile: f32) -> Self {
        Self { checker: Some(Checker { color: b, tile }), ..Self::matte(a) }
    }

    pub const fn reflective(mut self, amount: f32) -> Self {
        self.reflectivity = amount;
        self
    }

    /// Base color at a world position (applies the checkerboard).
    pub fn albedo_at(&self, p: Vec3) -> Vec3 {
        match self.checker {
            Some(c) if ((p.x / c.tile).floor() as i64 + (p.z / c.tile).floor() as i64).rem_euclid(2) == 1 => c.color,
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
}
