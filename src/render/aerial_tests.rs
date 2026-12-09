//! Tests of aerial perspective (`aerial.rs`): the table's shape, its size
//! against a fine one, how a surface is seen through it, and when it is built.

use super::aerial::*;
use super::ambient::SkyLight;
use super::atmosphere::Tables;
use super::sky_view::{view_sun, PhysicalSky};
use crate::math::Vec3;
use crate::scene::{Atmosphere, Environment};

fn earth() -> Atmosphere {
    Atmosphere { physical: true, sun: Vec3::ONE, ..Atmosphere::default() }
}

/// A unit direction `turn` degrees round from the sun's azimuth (+x) and `height` degrees up.
fn dir(turn: f32, height: f32) -> Vec3 {
    let (st, ct) = turn.to_radians().sin_cos();
    let (sh, ch) = height.to_radians().sin_cos();
    Vec3::new(ch * ct, sh, ch * st)
}

fn env_at(sun_height: f32, a: Atmosphere) -> Environment {
    Environment { sun_dir: dir(0.0, sun_height), atmosphere: a, ..Environment::default() }
}

fn sky_at(sun_height: f32, a: Atmosphere) -> PhysicalSky {
    let mut light = SkyLight::NONE;
    light.update_drawn(&env_at(sun_height, a), 8);
    light.physical.expect("physical")
}

#[test]
fn the_air_dims_with_distance_and_adds_its_blue_light() {
    let sky = sky_at(40.0, earth());
    let table = sky.aerial.as_ref().expect("built with the drawn view");
    let (w, h, d, _) = AERIAL;
    assert_eq!(table.texels.len(), w * h * d);
    // Every column starts at the eye: no air yet.
    assert!(table.texels.chunks(d).all(|c| c[0] == [0.0, 0.0, 0.0, 1.0]));
    // Along the horizon, away from the sun: less and less gets through, more and more light comes in.
    let column = &table.texels[((h - 1) / 2 * w + w - 1) * d..][..d];
    for k in 1..d {
        assert!(column[k][3] < column[k - 1][3] && column[k][2] > column[k - 1][2], "slice {k}: {:?}", column[k]);
    }
    let far = column[d - 1];
    assert!(far[2] > far[1] && far[1] > far[0], "the air's own light is blue: {far:?}");
    assert!(far[3] > 0.2 && far[3] < 0.8, "32 km of air near the ground lets some through: {}", far[3]);
}

#[test]
fn a_surface_is_seen_through_the_air_between() {
    let mut a = earth();
    let sky = sky_at(30.0, a);
    let gray = Vec3::splat(0.2);
    let toward = dir(120.0, 2.0);
    assert_eq!(apply(&sky, gray, toward, 0.0), gray, "nothing between");
    let near = apply(&sky, gray, toward, 100.0);
    let far = apply(&sky, gray, toward, 20_000.0);
    assert!((near - gray).length() < 0.01, "100 m of clear air hardly shows: {near:?}");
    assert!(far.z > 1.1 * far.x && far.x < 0.9 * gray.x, "20 km of it dims a gray hill and turns it blue: {far:?}");
    // Past the table's 32 km: its last slice.
    assert_eq!(apply(&sky, gray, toward, 40_000.0), apply(&sky, gray, toward, 90_000.0));
    // At the far end it nears the sky behind (whose ray runs on for hundreds of km).
    let black = apply(&sky, Vec3::ZERO, dir(120.0, 0.5), 32_000.0);
    let behind = sky.haze(dir(120.0, 0.5));
    assert!(black.z > 0.4 * behind.z && black.z < behind.z, "{black:?} under {behind:?}");
    // aerial-scale: 10 m counted as 1 km.
    a.aerial_scale = 100.0;
    let scaled = PhysicalSky { atmosphere: a, ..sky.clone() };
    let (s, t) = (apply(&scaled, gray, toward, 200.0), apply(&sky, gray, toward, 20_000.0));
    assert!((s - t).length() < 1e-5, "{s:?} {t:?}");
}

#[test]
fn above_a_thin_atmosphere_there_is_no_air() {
    // 5 km of atmosphere: a ray 30 degrees up leaves it 10 km out; past that nothing changes.
    let a = Atmosphere { height: 5.0, ..earth() };
    let sky = sky_at(30.0, a);
    let up = dir(150.0, 30.0);
    let (at_15, at_30) = (apply(&sky, Vec3::ZERO, up, 15_000.0), apply(&sky, Vec3::ZERO, up, 30_000.0));
    assert!((at_15 - at_30).length() < 1e-3 * at_30.length(), "{at_15:?} {at_30:?}");
    let table = sky.aerial.as_ref().unwrap();
    let s = table.sample(0.5, 0.2, 1.0);
    assert!(s[3] > 0.5, "mostly clear up there: {s:?}");
    // And it is about the whole sky that way, which crosses the same air (the
    // sky's march takes 30 steps for all of it, this one 62: 2% apart).
    let haze = sky.haze(up);
    assert!((at_30.z - haze.z).abs() < 0.05 * haze.z, "{at_30:?} {haze:?}");
}

#[test]
fn the_table_is_built_with_the_view_and_only_while_a_scale_uses_it() {
    let mut env = env_at(20.0, earth());
    let mut light = SkyLight::NONE;
    for _ in 0..3 {
        light.update_drawn(&env, 4);
    }
    assert_eq!(light.builds.aerial, 1, "a still sun: once");
    env.sun_dir = dir(70.0, 20.0);
    light.update_drawn(&env, 4);
    env.atmosphere.aerial_scale = 25.0;
    light.update_drawn(&env, 4);
    assert_eq!(light.builds.aerial, 1, "a sun that turns round, or another scale: none");
    env.sun_dir = dir(70.0, 21.0);
    light.update_drawn(&env, 4);
    assert_eq!(light.builds.aerial, 2, "a sun that climbs: again, with the view");
    env.atmosphere.aerial_scale = 0.0;
    light.update_drawn(&env, 4);
    assert!(light.physical.as_ref().unwrap().aerial.is_none(), "aerial-scale 0: no table");
    env.atmosphere.aerial_scale = 3.0;
    light.update_drawn(&env, 4);
    light.update_drawn(&env, 4);
    assert_eq!(light.builds.aerial, 3, "above 0 again: built once");
    // The gradient and back keeps it (the parked sky).
    env.atmosphere.physical = false;
    light.update_drawn(&env, 4);
    env.atmosphere.physical = true;
    light.update_drawn(&env, 4);
    assert!(light.physical.as_ref().unwrap().aerial.is_some());
    assert_eq!(light.builds.aerial, 3, "the gradient and back: none");
    // The card's sky light builds none (it marches its own).
    env.atmosphere.aerial_scale = 1.0;
    let mut card = SkyLight::NONE;
    card.update(&env);
    assert!(card.physical.as_ref().unwrap().aerial.is_none() && card.builds.aerial == 0);
}

#[test]
fn any_thread_count_builds_the_same_bits() {
    let a = earth();
    let tables = Tables::build(&a, 4);
    let mu = view_sun(dir(0.0, 7.0));
    let one = build_aerial(&a, &tables, mu, AERIAL, 1);
    assert_eq!(one, build_aerial(&a, &tables, mu, AERIAL, 3));
    assert_eq!(one, build_aerial(&a, &tables, mu, AERIAL, 16));
}

/// 8-bit levels after exposure (brightest near 0.8) and x / (1 + x).
fn level(c: Vec3) -> [f32; 3] {
    [c.x, c.y, c.z].map(|v| {
        let v = v * 4.0;
        (255.0 * (v / (1.0 + v)).powf(1.0 / 2.2)).round()
    })
}

/// The worst and mean level difference and the share of points off by more
/// than one, of a gray surface across directions and distances (0 to 32 km).
fn against_fine(sun_height: f32, size: (usize, usize, usize, usize)) -> (f32, f32, f32) {
    let a = earth();
    let tables = Tables::build(&a, 16);
    let sky = sky_at(sun_height, a);
    let mu = view_sun(dir(0.0, sun_height));
    let fine = PhysicalSky {
        aerial: Some(std::sync::Arc::new(build_aerial(&a, &tables, mu, (96, 97, 96, 8), 16))),
        ..sky.clone()
    };
    let test = PhysicalSky { aerial: Some(std::sync::Arc::new(build_aerial(&a, &tables, mu, size, 16))), ..sky };
    let (mut worst, mut sum, mut off, mut n) = (0.0f32, 0.0f32, 0, 0);
    for j in 0..60 {
        for i in 0..90 {
            let d = dir(i as f32 * 2.0, 30.0 - j as f32);
            for k in 1..=40 {
                let dist = 32_000.0 * (k as f32 / 40.0).powi(2);
                let (p, q) =
                    (level(apply(&fine, Vec3::splat(0.2), d, dist)), level(apply(&test, Vec3::splat(0.2), d, dist)));
                let m = (0..3).map(|c| (p[c] - q[c]).abs()).fold(0.0, f32::max);
                worst = worst.max(m);
                sum += m;
                off += (m > 1.0) as usize;
                n += 1;
            }
        }
    }
    (worst, sum / n as f32, 100.0 * off as f32 / n as f32)
}

#[test]
fn the_table_is_close_to_a_far_finer_one() {
    for sun in [2.0, 30.0] {
        let (worst, mean, off) = against_fine(sun, AERIAL);
        assert!(worst <= 3.0 && mean < 0.3 && off < 1.0, "sun {sun}: worst {worst}, mean {mean}, {off}% off by 2+");
    }
}

#[test]
#[ignore = "prints how far other table sizes are from a fine one; run with --ignored --nocapture"]
fn aerial_size_study() {
    for sun in [-2.0, 2.0, 30.0] {
        for size in [AERIAL, (16, 17, 32, 2), (32, 33, 16, 2), (32, 33, 32, 1), (64, 65, 64, 2), (24, 25, 24, 2)] {
            let (worst, mean, off) = against_fine(sun, size);
            println!("sun {sun:>4}: {size:?}: worst {worst} levels, mean {mean:.3}, {off:.2}% off by more than 1");
        }
    }
}
