//! Debug views: instead of the lit picture, show one ingredient of it so a
//! problem can be seen directly (shadow stripes, flipped normals, which
//! object is where). Each view colors the same pixels the lighting would, so
//! the pictures line up exactly with the normal render. Debug views have a
//! black background and skip anti-aliasing, so their colors stay exact.

use super::raster::Fragment;
use super::shading::ShadeContext;
use super::target::Band;
use crate::math::Vec3;
use std::sync::OnceLock;

/// What the picture shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// The normal lit picture.
    #[default]
    Lit,
    /// Distance from the camera: white is near, mid gray at 10 m, nearly black far away.
    Depth,
    /// Which way each surface faces, as the per-pixel normal stores it (the
    /// normal map's where it has one, `gbuffer`): x, y and z become red, green and blue.
    Normals,
    /// Sunlight after shadows: white = the sun reaches it, black = in shadow,
    /// dark blue = facing away from the sun.
    Shadow,
    /// Every object in a flat color of its own (the same colors as the boxes overlay).
    Objects,
    /// Which sun shadow zone each pixel reads (`cascades`): red, green, blue,
    /// yellow from near to far, mixed in a blend band, gray past the shadow
    /// distance; darker where the sun doesn't reach.
    Cascades,
    /// The roughness the light used, as the per-pixel output stores it
    /// (`gbuffer`): black is a mirror, white fully rough.
    Roughness,
    /// How far each pixel's surface moved on screen since the frame before
    /// (`gbuffer`): mid gray is still; red grows as it came from the right,
    /// green as it came from below, both reaching the end at 4 pixels.
    Motion,
    /// Ambient occlusion (`ao`): white open to the sky, darker as more is
    /// hidden; with the scene's `ao-...` values, on even if `ao` is off.
    Ao,
    /// Contact shadows (`contact`): white where the march towards the sun
    /// finds nothing; with the scene's values, on even if they are off.
    Contact,
}

/// The cascades view's color of each zone, near to far.
const ZONES: [Vec3; 4] =
    [Vec3::new(1.0, 0.3, 0.3), Vec3::new(0.3, 1.0, 0.3), Vec3::new(0.3, 0.45, 1.0), Vec3::new(1.0, 0.9, 0.25)];
/// The cascades view's gray past the shadow distance (and with sun shadows off).
const NO_ZONE: Vec3 = Vec3::new(0.5, 0.5, 0.5);

/// Distance (meters) at which the depth view is mid gray.
const DEPTH_HALF_GRAY: f32 = 10.0;
/// Shadow view color of surfaces that face away from the sun.
const FACING_AWAY: u32 = 0x1a2a55;

impl View {
    pub const ALL: [View; 10] = [
        View::Lit,
        View::Depth,
        View::Normals,
        View::Shadow,
        View::Objects,
        View::Cascades,
        View::Roughness,
        View::Motion,
        View::Ao,
        View::Contact,
    ];

    pub fn name(self) -> &'static str {
        match self {
            View::Lit => "lit",
            View::Depth => "depth",
            View::Normals => "normals",
            View::Shadow => "shadow",
            View::Objects => "objects",
            View::Cascades => "cascades",
            View::Roughness => "roughness",
            View::Motion => "motion",
            View::Ao => "ao",
            View::Contact => "contact",
        }
    }

    pub fn from_name(name: &str) -> Option<View> {
        View::ALL.into_iter().find(|v| v.name() == name)
    }

    /// The view after this one, wrapping around (for the window's view key).
    pub fn next(self) -> View {
        let i = View::ALL.iter().position(|&v| v == self).unwrap_or(0);
        View::ALL[(i + 1) % View::ALL.len()]
    }
}

/// The color of `frag`, a pixel of object `object`, in a debug `view`.
/// [`View::Lit`] goes through `shading` instead; here it falls back to `Objects`.
pub fn color(view: View, ctx: &ShadeContext, frag: &Fragment, object: usize) -> u32 {
    match view {
        View::Depth => gray(1.0 / (1.0 + ctx.eye_offset(frag.world).length() / DEPTH_HALF_GRAY)),
        View::Shadow => {
            let n = frag.normal.normalize();
            if n.dot(ctx.env.sun_dir) <= 0.0 {
                FACING_AWAY
            } else if ctx.env.sun_color == Vec3::ZERO {
                gray(0.0) // the sun is off: no sun reaches it
            } else {
                gray(ctx.shadow.map_or(1.0, |s| s.sample(frag.world, n)))
            }
        }
        View::Cascades => {
            let n = frag.normal.normalize();
            let facing = n.dot(ctx.env.sun_dir) > 0.0 && ctx.env.sun_color != Vec3::ZERO;
            let lit = if facing { ctx.shadow.map_or(1.0, |s| s.sample(frag.world, n)) } else { 0.0 };
            let zone = ctx.shadow.and_then(|s| s.zones().pick(s.zones().depth(frag.world)));
            let c = zone.map_or(NO_ZONE, |(i, t)| ZONES[i].lerp(ZONES[(i + 1).min(3)], t));
            rgb(c * (0.4 + 0.6 * lit))
        }
        View::Ao => gray(ctx.screen.map_or(1.0, |s| s.at(frag.world).0)),
        View::Contact => gray(ctx.screen.map_or(1.0, |s| s.at(frag.world).1)),
        // The per-pixel outputs' views are drawn by `gbuffer`.
        View::Lit | View::Objects | View::Normals | View::Roughness | View::Motion => object_color(object),
    }
}

/// Distinct colors before they repeat.
const PALETTE_SIZE: usize = 64;

/// A color of its own for object `index`. The first [`PALETTE_SIZE`] objects
/// never share a color, and any two of the first 40 differ clearly.
pub fn object_color(index: usize) -> u32 {
    static PALETTE: OnceLock<Vec<u32>> = OnceLock::new();
    let palette = PALETTE.get_or_init(build_palette);
    palette[index % palette.len()]
}

/// Picks colors one at a time from a 6x6x6 grid, each as far as possible from
/// every earlier pick (a hue sequence alone repeats near-identical colors).
/// Colors too dark to read on the black background are left out.
fn build_palette() -> Vec<u32> {
    let level = |k: usize| (k * 51) as i32;
    let candidates: Vec<[i32; 3]> = (0..216)
        .map(|n| [level(n / 36), level(n / 6 % 6), level(n % 6)])
        .filter(|c| c.iter().max() >= Some(&153))
        .collect();
    let distance = |a: &[i32; 3], b: &[i32; 3]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<i32>();
    let mut chosen = vec![[255, 51, 51]];
    while chosen.len() < PALETTE_SIZE {
        let farthest =
            candidates.iter().max_by_key(|c| chosen.iter().map(|d| distance(c, d)).min()).expect("grid is not empty");
        chosen.push(*farthest);
    }
    chosen.iter().map(|c| ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32).collect()
}

/// Paints black every pixel of the band that no triangle covered (a debug
/// view's colors sit in the low bits of the light buffer).
pub fn fill_background(band: &mut Band<u64>) {
    if let Some(color) = band.color.as_deref_mut() {
        for (c, d) in color.iter_mut().zip(band.depth.iter()) {
            if d.is_infinite() {
                *c = 0;
            }
        }
    }
}

fn gray(v: f32) -> u32 {
    rgb(Vec3::splat(v))
}

/// 0..1 channels straight to 8 bits (no tone mapping: debug colors are data, not light).
fn rgb(c: Vec3) -> u32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(c.x) << 16) | (byte(c.y) << 8) | byte(c.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Environment;

    fn ctx(env: &Environment) -> ShadeContext<'_> {
        static SKY: crate::render::ambient::SkyLight = crate::render::ambient::SkyLight::NONE;
        ShadeContext {
            env,
            sky: &SKY,
            eye: Vec3::new(0.0, 0.0, 10.0),
            shadow: None,
            parallel: None,
            lights: None,
            screen: None,
            fog: None,
            bounce: None,
        }
    }

    #[test]
    fn names_round_trip_and_next_cycles_through_all() {
        for v in View::ALL {
            assert_eq!(View::from_name(v.name()), Some(v));
        }
        assert_eq!(View::from_name("x-ray"), None);
        let mut v = View::Lit;
        for _ in 0..View::ALL.len() {
            v = v.next();
        }
        assert_eq!(v, View::Lit);
    }

    #[test]
    fn depth_is_mid_gray_at_ten_meters() {
        let env = Environment::default();
        let frag = Fragment { world: Vec3::ZERO, normal: Vec3::UP * 3.0 };
        assert_eq!(color(View::Depth, &ctx(&env), &frag, 0), 0x808080);
    }

    #[test]
    fn shadow_view_marks_surfaces_facing_away_from_the_sun() {
        let env = Environment::default();
        let lit = Fragment { world: Vec3::ZERO, normal: env.sun_dir };
        let away = Fragment { world: Vec3::ZERO, normal: -env.sun_dir };
        assert_eq!(color(View::Shadow, &ctx(&env), &lit, 0), 0xffffff, "no shadow map = full sun");
        assert_eq!(color(View::Shadow, &ctx(&env), &away, 0), FACING_AWAY);
        let off = Environment { sun_color: Vec3::ZERO, ..env };
        assert_eq!(color(View::Shadow, &ctx(&off), &lit, 0), 0x000000, "the sun is off: no sun");
    }

    #[test]
    fn the_cascades_view_colors_each_zone_and_grays_past_the_distance() {
        use crate::render::sun_shadows::SunShadows;
        let scene = crate::scene::Scene::default();
        let mut sun = SunShadows::default();
        let camera = crate::camera::Camera::new(Vec3::ZERO);
        sun.build(&scene, &[], (&camera, 16.0 / 9.0), 0.0, 1);
        let env = Environment::default();
        let zoned = ShadeContext { shadow: Some(&sun), eye: Vec3::ZERO, ..ctx(&env) };
        let at = |z: f32| Fragment { world: Vec3::new(0.0, 0.0, -z), normal: env.sun_dir };
        assert_eq!(color(View::Cascades, &zoned, &at(2.0), 0), rgb(ZONES[0]), "near: the first zone, lit");
        assert_eq!(color(View::Cascades, &zoned, &at(100.0), 0), rgb(ZONES[3]));
        assert_eq!(color(View::Cascades, &zoned, &at(200.0), 0), rgb(NO_ZONE), "past the distance");
        let away = Fragment { normal: -env.sun_dir, ..at(2.0) };
        assert_eq!(color(View::Cascades, &zoned, &away, 0), rgb(ZONES[0] * 0.4), "no sun: darker");
        assert_eq!(color(View::Cascades, &ctx(&env), &at(2.0), 0), rgb(NO_ZONE), "sun shadows off");
    }

    #[test]
    fn the_first_forty_objects_get_clearly_different_colors() {
        let colors: Vec<u32> = (0..40).map(object_color).collect();
        let channels = |c: u32| [(c >> 16) as i32 & 255, (c >> 8) as i32 & 255, c as i32 & 255];
        for i in 0..colors.len() {
            assert!(channels(colors[i]).iter().max() >= Some(&153), "object {i} is too dark to read on black");
            for j in i + 1..colors.len() {
                let d: i32 = channels(colors[i]).iter().zip(channels(colors[j])).map(|(a, b)| (a - b).abs()).sum();
                assert!(d >= 100, "objects {i} and {j} look alike: {:06x} {:06x}", colors[i], colors[j]);
            }
        }
        let all: std::collections::HashSet<u32> = (0..PALETTE_SIZE).map(object_color).collect();
        assert_eq!(all.len(), PALETTE_SIZE);
        assert_eq!(object_color(PALETTE_SIZE), object_color(0), "wraps after the palette");
    }
}
