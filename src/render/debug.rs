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
    /// Which way each surface faces: x, y and z become red, green and blue.
    Normals,
    /// Sunlight after shadows: white = the sun reaches it, black = in shadow,
    /// dark blue = facing away from the sun.
    Shadow,
    /// Every object in a flat color of its own (the same colors as the boxes overlay).
    Objects,
}

/// Distance (meters) at which the depth view is mid gray.
const DEPTH_HALF_GRAY: f32 = 10.0;
/// Shadow view color of surfaces that face away from the sun.
const FACING_AWAY: u32 = 0x1a2a55;

impl View {
    pub const ALL: [View; 5] = [View::Lit, View::Depth, View::Normals, View::Shadow, View::Objects];

    pub fn name(self) -> &'static str {
        match self {
            View::Lit => "lit",
            View::Depth => "depth",
            View::Normals => "normals",
            View::Shadow => "shadow",
            View::Objects => "objects",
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
        View::Normals => rgb(frag.normal.normalize() * 0.5 + Vec3::splat(0.5)),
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
        View::Lit | View::Objects => object_color(object),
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
        ShadeContext { env, eye: Vec3::new(0.0, 0.0, 10.0), shadow: None, parallel: None, lights: None }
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
    fn depth_is_mid_gray_at_ten_meters_and_normals_map_to_colors() {
        let env = Environment::default();
        let frag = Fragment { world: Vec3::ZERO, normal: Vec3::UP * 3.0 };
        assert_eq!(color(View::Depth, &ctx(&env), &frag, 0), 0x808080);
        assert_eq!(color(View::Normals, &ctx(&env), &frag, 0), 0x80ff80, "up is green");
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
