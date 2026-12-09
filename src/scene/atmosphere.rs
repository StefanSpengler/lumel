//! The air the physical sky is drawn through (`sky-model physical`): the
//! planet and its atmosphere's thickness, Rayleigh scattering (air
//! molecules: blue), Mie scattering and absorption (haze: the white glow
//! round the sun), ozone absorption (the deep blue of twilight), the
//! ground's albedo, the sun's disc and a brightness for the whole sky.
//! `render::atmosphere` turns it into tables and draws it.
//!
//! Lengths are kilometres and coefficients per megametre (1/Mm, as scene
//! files write them; `render::atmosphere::Medium` turns them per km). The
//! defaults are Earth's, as Hillaire 2020 ("A Scalable and Production Ready
//! Sky and Atmosphere Rendering Technique", table 1) gives them.

use crate::math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// Whether the physical sky is drawn; off, the gradient of `zenith`,
    /// `horizon` and `ground_bounce` is (`render::sky`).
    pub physical: bool,
    /// The planet's radius, km.
    pub planet_radius: f32,
    /// How far above the ground the atmosphere ends, km.
    pub height: f32,
    /// Rayleigh scattering at the ground per Mm, per channel.
    pub rayleigh: Vec3,
    /// Height over which Rayleigh's density falls by e, km.
    pub rayleigh_height: f32,
    /// Mie scattering and absorption at the ground per Mm.
    pub mie_scattering: f32,
    pub mie_absorption: f32,
    /// Height over which Mie's density falls by e, km.
    pub mie_height: f32,
    /// Mie's anisotropy g (Cornette-Shanks): above 0 scatters forward, round the sun.
    pub mie_g: f32,
    /// Ozone absorption per Mm at its peak (25 km up, a tent 30 km wide).
    pub ozone: Vec3,
    /// How much light the ground sends back, per channel.
    pub ground_albedo: Vec3,
    /// The sun disc's angular diameter, degrees (0: no disc).
    pub sun_size: f32,
    /// The disc is this many times brighter than sunlight before the air dims it.
    pub disc_brightness: f32,
    /// Everything the sky sends (disc aside) is times this.
    pub brightness: f32,
    /// Metres of air per metre from the eye to a surface (aerial
    /// perspective, `render::aerial`); 0: none.
    pub aerial_scale: f32,
    /// The sun above the atmosphere: its color times brightness, zero when
    /// off. `Environment::sun_color` is this after the air the sunlight
    /// crosses (physical sky) or this itself (gradient).
    pub sun: Vec3,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Atmosphere {
            physical: false,
            planet_radius: 6360.0,
            height: 100.0,
            rayleigh: Vec3::new(5.802, 13.558, 33.1),
            rayleigh_height: 8.0,
            mie_scattering: 3.996,
            mie_absorption: 0.444,
            mie_height: 1.2,
            mie_g: 0.8,
            ozone: Vec3::new(0.650, 1.881, 0.085),
            ground_albedo: Vec3::splat(0.3),
            sun_size: 0.545,
            disc_brightness: 30.0,
            brightness: 1.0,
            aerial_scale: 1.0,
            sun: super::SUN_COLOR * super::SUN_BRIGHTNESS,
        }
    }
}

impl Atmosphere {
    /// What the transmittance and multiple-scattering tables depend on: the
    /// medium, not the sun, not the phase (they use an isotropic one).
    pub fn medium_key(&self) -> [f32; 15] {
        let (r, o, g) = (self.rayleigh, self.ozone, self.ground_albedo);
        [
            self.planet_radius,
            self.height,
            r.x,
            r.y,
            r.z,
            self.rayleigh_height,
            self.mie_scattering,
            self.mie_absorption,
            self.mie_height,
            o.x,
            o.y,
            o.z,
            g.x,
            g.y,
            g.z,
        ]
    }
}
