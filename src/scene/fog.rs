//! The fog as one medium (`Environment::fog_density` is its density): how
//! it thins with height, how it scatters the sun's and lamps' light, and
//! the light volume that draws that light with its shadows (shafts). Both
//! renderers read it through `render::fog`; the scene's `fog-*` lines are
//! the properties behind it (`control::fog_value`).
//!
//! The density at height `y` is `fog_density * exp(-falloff * (y - height))`
//! (falloff 0: the same everywhere, the old distance fog), times a fixed
//! noise near 1 when `noise` is above 0. Everything it hides fades into the
//! haze (the sky's colour that way) as before; with `light` above 0 it also
//! scatters the sun and every lamp toward the eye, shadowed, within
//! `distance` of the camera.

use crate::math::Vec3;

/// How finely the light volume is cut: screen pixels per column, slices
/// along the view, shadow and light samples per slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FogQuality {
    Low,
    Medium,
    High,
}

impl FogQuality {
    /// The words `fog-quality` takes, in order.
    pub const NAMES: [&'static str; 3] = ["low", "medium", "high"];

    pub fn from_name(word: &str) -> Option<FogQuality> {
        let i = Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(word))?;
        Some([FogQuality::Low, FogQuality::Medium, FogQuality::High][i])
    }

    /// Pixels per column side, slices, samples per slice. Each slice's
    /// light is gathered over the three columns around it in its row, three
    /// times the samples (`render::fog_volume`).
    pub fn grid(self) -> (usize, usize, usize) {
        match self {
            FogQuality::Low => (16, 32, 1),
            FogQuality::Medium => (10, 48, 2),
            FogQuality::High => (8, 64, 2),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// The height, metres, at which the density is `fog_density`.
    pub height: f32,
    /// How fast it thins going up, per metre (0: the same at every height).
    pub falloff: f32,
    /// Which way it scatters light (Henyey-Greenstein g): toward 1 forward,
    /// a bright glow looking toward the light; 0 every way alike.
    pub anisotropy: f32,
    /// How strongly it scatters the sun's and lamps' light toward the eye,
    /// per unit of its density (0: none, and no light volume is built).
    pub light: f32,
    /// The colour of that scattered light (each 0 to 1).
    pub albedo: Vec3,
    /// How far from the camera the light volume reaches, metres; farther,
    /// the fog only fades things into the haze.
    pub distance: f32,
    pub quality: FogQuality,
    /// How much the fixed noise thickens and thins it, 0 to 1 (0: smooth).
    pub noise: f32,
    /// The noise's size, metres.
    pub noise_size: f32,
}

impl Default for Fog {
    fn default() -> Self {
        Fog {
            height: 0.0,
            falloff: 0.0,
            anisotropy: 0.6,
            light: 0.0,
            albedo: Vec3::ONE,
            distance: 64.0,
            quality: FogQuality::Medium,
            noise: 0.0,
            noise_size: 4.0,
        }
    }
}

impl Fog {
    /// Whether the fog scatters the sun's, lamps' and sky's light (shafts).
    pub fn lit(&self) -> bool {
        self.light > 0.0 && self.distance > 0.0 && self.albedo != Vec3::ZERO
    }

    /// Whether a fog of `density` builds the light volume: it is there, and
    /// it scatters light or is uneven (the noise has no closed form, so the
    /// volume carries it, out to the reach; unlit it only sets what the fog
    /// lets through and hides things in the haze).
    pub fn volume(&self, density: f32) -> bool {
        density > 0.0 && self.distance > 0.0 && (self.lit() || self.noise > 0.0)
    }
}
