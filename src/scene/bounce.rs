//! Bounce light's settings (`bounce-light-*` scene properties): whether light that
//! hits a surface lights others in turn (diffuse global illumination), how
//! strong, where the probe volume that carries it sits and how finely,
//! how many rays each probe sends, how many probes a frame updates and how
//! many times light bounces. `render::bounce` turns them into the volume;
//! both renderers and the card read the same one.

use crate::math::Vec3;

/// Probes in one volume at most; a finer spacing than fits is widened.
pub const MAX_PROBES: usize = 32_768;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounce {
    /// Bounce light is drawn (with an intensity above 0).
    pub on: bool,
    /// How strong the light from surfaces is (1: as it really bounces).
    pub intensity: f32,
    /// The middle of the probe volume, metres.
    pub center: Vec3,
    /// The volume's size along each axis, metres; zero: around every opaque object.
    pub size: Vec3,
    /// Metres between neighbouring probes (widened to fit [`MAX_PROBES`]).
    pub spacing: f32,
    /// Rays each probe sends per update (the quality).
    pub rays: u32,
    /// Probes updated per drawn frame after the first full update; 0: never again (baked).
    pub update: u32,
    /// Full passes of the first update: how many times light bounces in it.
    pub bounces: u32,
    /// How far a lookup moves off its surface, as a share of the spacing (fights leaks).
    pub bias: f32,
}

impl Default for Bounce {
    fn default() -> Self {
        Bounce {
            on: false,
            intensity: 1.0,
            center: Vec3::ZERO,
            size: Vec3::ZERO,
            spacing: 1.0,
            rays: 128,
            update: 64,
            bounces: 2,
            bias: 0.25,
        }
    }
}

impl Bounce {
    /// Whether the volume is drawn at all (off, or intensity 0, skips every step of it).
    pub fn active(&self) -> bool {
        self.on && self.intensity > 0.0
    }
}
