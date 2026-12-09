//! The world's lighting and atmosphere: sun, sky colors, ambient light, fog,
//! and how far and how finely the sun's shadows reach (its shadow zones).
//! This is what both renderers read; a scene file's `sun-...`,
//! `shadow-...`, `ambient-...`, sky and fog lines are the properties behind
//! it (`game::scene_props` turns them into these fields).
//!
//! Colors are linear RGB and may go above 1 (the renderer tone-maps them).

use super::{Ao, Atmosphere, Bounce, Contact, Fog};
use crate::math::Vec3;

/// The default sun's color and brightness (`sun_color` is one times the other).
pub const SUN_COLOR: Vec3 = Vec3::new(1.0, 0.9, 0.76);
pub const SUN_BRIGHTNESS: f32 = 1.6;
/// How much of the sky's and ground's color lights a surface as fill, at ambient brightness 1.
pub const AMBIENT_FILL: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Direction from the world towards the sun. Must be normalized.
    pub sun_dir: Vec3,
    /// Sun light color times brightness (zero: the sun is off).
    pub sun_color: Vec3,
    /// Whether the sun casts shadows (the renderer's shadow setting must be on too).
    pub sun_shadows: bool,
    /// Sky color straight up.
    pub zenith: Vec3,
    /// Sky color at the horizon; also the color distant things fade into.
    pub horizon: Vec3,
    /// Light bouncing up from the ground onto downward-facing surfaces.
    pub ground_bounce: Vec3,
    /// The sky/ground fill light that reaches every surface (shadowed ones
    /// too), per channel: ambient color times brightness times [`AMBIENT_FILL`].
    pub ambient: Vec3,
    /// What shiny surfaces mirror of the sky is times this: ambient color
    /// times brightness, so a dimmed surrounding dims its reflections too.
    pub sky_reflect: Vec3,
    /// How quickly distant things fade into the sky (per world unit).
    pub fog_density: f32,
    /// The rest of the fog: height, scattered light, its light volume (`fog.rs`).
    pub fog: Fog,
    /// Sun shadows reach this far from the camera, in metres along its view
    /// (`render::cascades` splits it into zones).
    pub shadow_distance: f32,
    /// How many zones (cascades) split that distance, 1 to 4.
    pub shadow_cascades: usize,
    /// Where the zones split: 0 evenly, 1 logarithmically (more detail near
    /// the camera), in between a blend.
    pub shadow_split: f32,
    /// The last part of the distance, as a share of it, over which shadows fade out.
    pub shadow_fade: f32,
    /// Width of a shadow's soft edge in metres; each zone blurs at least 3
    /// of its texels and at most 6.
    pub shadow_softness: f32,
    /// Texels along each side of each zone's shadow map.
    pub shadow_resolution: usize,
    /// Per zone, its map's side as a share of `shadow_resolution` (1: all of it).
    pub shadow_zone_scale: [f32; 4],
    /// Per zone, the smallest caster it draws, in its own texels across (0: every caster).
    pub shadow_min_caster: [f32; 4],
    /// Per zone, how many world steps it keeps its map before drawing it
    /// again (1: every frame); it draws on steps that are a multiple of it.
    pub shadow_zone_refresh: [u32; 4],
    /// Megabytes that keep still casters' shadow depth between frames
    /// (`render::still_plan`; 0: off); the pixels are the same either way.
    pub shadow_cache: f32,
    /// The graphics card draws depth first, then the sun's shadow mask, then
    /// lights what shows (`gpu/shadow_mask.rs`); the same pixels either way.
    pub depth_prepass: bool,
    /// The sun's shadow is traced with the card's ray tracing where it can
    /// be (Direct3D 12 with DXR 1.1: `gpu12/ray_shadows.rs`); elsewhere the
    /// shadow maps draw it, as when off.
    pub sun_shadow_rays: bool,
    /// The graphics card leaves out objects wholly hidden behind others in
    /// the camera's view (`gpu/occlusion.rs`); the same pixels either way.
    pub occlusion_culling: bool,
    /// The world step this frame shows (the game sets it each step); zones
    /// that keep their map go by it, never by the clock.
    pub step: u64,
    /// The physical sky's air and sun disc (`sky-model physical` draws it).
    pub atmosphere: Atmosphere,
    /// Ambient occlusion from the depth of what shows (`scene::ao`).
    pub ao: Ao,
    /// Contact shadows from the depth of what shows (`scene::ao`).
    pub contact: Contact,
    /// Bounce light: light from surfaces lighting others (`render::bounce`).
    pub bounce: Bounce,
}

impl Default for Environment {
    /// Late-afternoon sun from behind the default camera's left shoulder.
    fn default() -> Self {
        Self {
            sun_dir: Vec3::new(-0.55, 0.62, 0.48).normalize(),
            sun_color: SUN_COLOR * SUN_BRIGHTNESS,
            sun_shadows: true,
            zenith: Vec3::new(0.06, 0.16, 0.5),
            horizon: Vec3::new(0.45, 0.56, 0.74),
            ground_bounce: Vec3::new(0.24, 0.2, 0.16),
            ambient: Vec3::splat(AMBIENT_FILL),
            sky_reflect: Vec3::splat(1.0),
            fog_density: 0.009,
            fog: Fog::default(),
            shadow_distance: 150.0,
            shadow_cascades: 4,
            shadow_split: 0.5,
            shadow_fade: 0.1,
            shadow_softness: 0.05,
            shadow_resolution: 2048,
            shadow_zone_scale: [1.0; 4],
            shadow_min_caster: [0.0; 4],
            shadow_zone_refresh: [1; 4],
            shadow_cache: 64.0,
            depth_prepass: false,
            sun_shadow_rays: false,
            occlusion_culling: true,
            step: 0,
            atmosphere: Atmosphere::default(),
            ao: Ao::default(),
            contact: Contact::default(),
            bounce: Bounce::default(),
        }
    }
}

impl Environment {
    /// Average sky color, used as fill light on upward-facing surfaces.
    pub fn sky_ambient(&self) -> Vec3 {
        self.horizon.lerp(self.zenith, 0.5)
    }
}
