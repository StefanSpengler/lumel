//! The screen's own shadows, worked out from the depth of what shows:
//! ambient occlusion (the sky's light kept out of corners, creases and
//! contact areas) and contact shadows (the small sharp sun shadows the
//! shadow maps miss). A scene file's `ao-...` and `contact-shadow-...` lines
//! are the properties behind them (`control::occlusion_value`); how they are
//! drawn is `render::ao` and `render::contact` (card: `gpu/ao.rs`).
//!
//! Both are the scene's, not a camera's: they are part of how the world is
//! lit, the same from every viewpoint, like the sun's shadows. Both are off
//! by default, so a scene that sets none draws the same bits as before.

/// Ambient occlusion: how much of the sky's light reaches each pixel, from
/// the depth around it (`render::ao`). Applied to the sky's light and its
/// reflection only, never to the sun or lamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ao {
    pub on: bool,
    /// The occlusion is raised to this power: 0 none (the pass is skipped), 1 as measured, above 1 darker.
    pub intensity: f32,
    /// How far around a pixel occluders count, in metres.
    pub radius: f32,
    /// How thick every occluder is taken to be, in metres: thin things
    /// (posts, leaves) shadow only what is close behind them.
    pub thickness: f32,
    /// Directions per pixel (each searched both ways), 1 to 4.
    pub slices: u32,
    /// Samples along each direction and way, 1 to 8.
    pub steps: u32,
    /// The pixels per side of one occlusion sample: 1 one per pixel, 2 one
    /// per 2x2 block (a quarter of the work, spread back depth-aware).
    pub resolution: u32,
}

impl Ao {
    /// Whether the pass runs at all.
    pub fn drawn(&self) -> bool {
        self.on && self.intensity > 0.0 && self.radius > 0.0
    }

    /// [`Ao::resolution`] as the passes take it: 1 or 2.
    pub fn scale(&self) -> usize {
        self.resolution.clamp(1, 2) as usize
    }
}

impl Default for Ao {
    fn default() -> Self {
        Ao { on: false, intensity: 1.0, radius: 1.0, thickness: 0.5, slices: 2, steps: 4, resolution: 1 }
    }
}

/// Contact shadows: a short march from each pixel towards the sun through
/// the depth of what shows (`render::contact`), darkening the sun's share
/// where something is in the way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub on: bool,
    /// How much of the sun a hit takes away, 0 to 1 (0: the pass is skipped).
    pub intensity: f32,
    /// How far the march goes towards the sun, in metres.
    pub length: f32,
    /// How thick a surface in the way is taken to be, in metres.
    pub thickness: f32,
    /// Samples along the march, 4 to 32.
    pub steps: u32,
}

impl Contact {
    /// Whether the pass runs at all.
    pub fn drawn(&self) -> bool {
        self.on && self.intensity > 0.0 && self.length > 0.0
    }
}

impl Default for Contact {
    fn default() -> Self {
        Contact { on: false, intensity: 1.0, length: 0.5, thickness: 0.15, steps: 12 }
    }
}

impl super::Scene {
    /// Whether any opaque object casts no shadow (`shadow off`): contact
    /// shadows then need to know which surfaces they may count
    /// (`render::screen_shadows`, card: `gpu/ao.rs`).
    pub fn has_unshadowed(&self) -> bool {
        self.objects.iter().any(|o| !o.translucent() && o.shadow_cells() == 0)
    }
}
