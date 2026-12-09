//! Tests of the physical sky (`atmosphere.rs`, `sky_view.rs`, its tables in `ambient.rs`).

use super::ambient::SkyLight;
use super::atmosphere::*;
use super::sky_view::*;
use crate::math::Vec3;
use crate::scene::{Atmosphere, Environment};
use std::sync::Arc;

fn earth() -> Atmosphere {
    Atmosphere { physical: true, sun: Vec3::ONE, ..Atmosphere::default() }
}

/// A unit direction `turn` degrees round from the sun's azimuth (+x) and `height` degrees up.
fn dir(turn: f32, height: f32) -> Vec3 {
    let (st, ct) = turn.to_radians().sin_cos();
    let (sh, ch) = height.to_radians().sin_cos();
    Vec3::new(ch * ct, sh, ch * st)
}

fn sky_at(sun_height: f32, a: Atmosphere) -> PhysicalSky {
    let env = Environment { sun_dir: dir(0.0, sun_height), atmosphere: a, ..Environment::default() };
    let mut light = SkyLight::NONE;
    light.update_drawn(&env, 8);
    light.physical.expect("physical")
}

fn sum(c: Vec3) -> f32 {
    c.x + c.y + c.z
}

#[test]
fn air_lets_more_red_than_blue_through_and_less_toward_the_horizon() {
    let a = earth();
    let r = eye_radius(&a);
    let up = transmittance(&a, r, 1.0);
    let low = transmittance(&a, r, 0.05);
    assert!(up.x > up.y && up.y > up.z, "red gets through best: {up:?}");
    assert!(up.z > 0.7 && up.x < 1.0, "a clear sky lets most light through overhead: {up:?}");
    assert!(low.z < 0.5 * up.z, "far more air toward the horizon: {low:?}");
    assert_eq!(transmittance(&a, a.planet_radius + a.height, 0.3), Vec3::ONE, "nothing above the top");
}

#[test]
fn the_tables_give_what_the_march_gives() {
    let a = earth();
    let tables = Tables::build(&a, 4);
    let radii = radii(&a);
    for (h, mu) in [(0.01f32, 1.0f32), (0.01, 0.2), (5.0, 0.5), (30.0, 0.05), (2.0, -0.02)] {
        let r = a.planet_radius + h;
        let (lut, exact) = (tables.sun(r, mu, radii), transmittance(&a, r, mu));
        assert!((lut - exact).length() < 0.01 * exact.length().max(0.05), "{h} {mu}: {lut:?} {exact:?}");
    }
    let m = tables.multi(a.planet_radius, 0.5, radii);
    assert!(m.z > m.x && m.x > 0.0, "multiple scattering is blue and there: {m:?}");
}

#[test]
fn a_noon_sky_is_blue_and_deepens_overhead() {
    let sky = sky_at(60.0, earth());
    let (zenith, horizon) = (sky.haze(Vec3::UP), sky.haze(dir(180.0, 2.0)));
    assert!(zenith.z > zenith.y && zenith.y > zenith.x, "blue overhead: {zenith:?}");
    let blue_share = |c: Vec3| c.z / sum(c);
    assert!(blue_share(zenith) > blue_share(horizon), "deeper blue overhead: {zenith:?} {horizon:?}");
    assert!(sum(horizon) > sum(zenith), "a brighter, paler horizon");
}

#[test]
fn a_setting_sun_reddens_the_sky_round_it_and_itself() {
    let sky = sky_at(1.0, earth());
    let near = sky.haze(dir(0.0, 2.0));
    assert!(near.x > near.z, "an orange glow round a low sun: {near:?}");
    let disc = sky.disc(dir(0.0, 1.0));
    let high = sky_at(60.0, earth()).disc(dir(0.0, 60.0));
    assert!(disc.x > 2.0 * disc.z && sum(disc) < sum(high), "a dimmer, redder low sun: {disc:?} {high:?}");
    // Twilight: the sun under the horizon, the sky still lit above, no disc.
    let twilight = sky_at(-4.0, earth());
    assert!(sum(twilight.haze(Vec3::UP)) > 0.0 && twilight.disc(dir(0.0, -4.0)) == Vec3::ZERO);
}

#[test]
fn haze_scatters_forward_round_the_sun() {
    // Flipping Mie's g (or its phase's sign) puts the glow behind you: this fails.
    let sky = sky_at(20.0, earth());
    let (toward, away) = (sky.haze(dir(5.0, 20.0)), sky.haze(dir(180.0, 20.0)));
    assert!(sum(toward) > 1.5 * sum(away), "brightest round the sun: {toward:?} {away:?}");
    assert!(mie_phase(0.8, 1.0) > 100.0 * mie_phase(0.8, -1.0));
}

#[test]
fn no_seam_at_the_horizon_and_every_direction_finite() {
    let sky = sky_at(10.0, earth());
    // Either side of the horizon row (the ground itself starts 0.1 degrees under it, seen from 10 m).
    for turn in [0.0, 45.0, 90.0, 135.0, 180.0] {
        let (above, below) = (sky.haze(dir(turn, 0.005)), sky.haze(dir(turn, -0.005)));
        assert!((above - below).length() < 0.03 * sum(above), "{turn}: {above:?} {below:?}");
    }
    // Either side of the sun's plane (the table's two edges).
    let (left, right) = (sky.haze(dir(179.9, 20.0)), sky.haze(dir(-179.9, 20.0)));
    assert!((left - right).length() < 1e-3 * sum(left));
    for i in 0..400 {
        let (t, h) = (i as f32 * 37.1, (i as f32 * 0.45) - 90.0);
        let c = sky.sky(dir(t, h));
        assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.x >= 0.0, "{t} {h}: {c:?}");
    }
    assert!(sky.haze(-Vec3::UP).x.is_finite() && sky.haze(Vec3::UP).x.is_finite());
}

#[test]
fn view_texels_read_back_where_they_were_built() {
    assert!((acos_fast(0.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-7 && acos_fast(1.0) == 0.0);
    for i in 0..=100 {
        let x = i as f32 / 50.0 - 1.0;
        assert!((acos_fast(x) - x.acos()).abs() < 1.5e-4, "{x}");
    }
    let sun = dir(0.0, 30.0);
    let (w, h, _) = VIEW;
    for j in [0, 10, h / 2 - 1, h / 2, h / 2 + 1, h - 20, h - 1] {
        for i in [0, 1, w / 2 - 1, w - 1] {
            let (u, v) = (i as f32 / (w - 1) as f32, j as f32 / (h - 1) as f32);
            let side = 1.0 - 2.0 * v;
            let e = side * side.abs() * std::f32::consts::FRAC_PI_2;
            let turn = (1.0 - 2.0 * u * u).clamp(-1.0, 1.0).acos().to_degrees();
            let (bu, bv) = view_uv(dir(turn, e.to_degrees()), sun);
            let pole = j == 0 || j == h - 1; // straight up or down: any azimuth
            assert!(pole || (bu - u).abs() * ((w - 1) as f32) < 0.05, "u {i} {j}: {bu}");
            assert!((bv - v).abs() * ((h - 1) as f32) < 0.1, "v {i} {j}: {bv}");
        }
    }
    assert_eq!(view_uv(Vec3::new(0.0, 0.0, 1.0), sun).1, 0.5, "the horizon is one row exactly");
}

#[test]
fn tables_are_built_again_only_when_their_inputs_change() {
    let mut env = Environment { atmosphere: earth(), ..Environment::default() };
    let mut light = SkyLight::NONE;
    for _ in 0..10 {
        light.update_drawn(&env, 4); // a still sun
    }
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (1, 1, 1));
    let first = light.physical.clone().expect("physical");
    for k in 0..10 {
        env.sun_dir = dir(k as f32, 30.0 + k as f32 * 0.5); // a moving sun
        light.update_drawn(&env, 4);
    }
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (1, 11, 11));
    assert!(Arc::ptr_eq(&first.tables, &light.physical.as_ref().unwrap().tables), "same medium, same tables");
    // A sun that only turns round, or climbs less than half a SUN_STEP, keeps the views; its light turns with it.
    let sh = light.sh;
    env.sun_dir = dir(100.0, 34.5 + SUN_STEP * 0.2);
    light.update_drawn(&env, 4);
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (1, 11, 11));
    assert!(light.sh[3] != sh[3], "the light turned with the sun");
    // The sun's color, the sky's brightness and the disc only rescale.
    env.atmosphere.sun = Vec3::new(2.0, 1.0, 0.5);
    env.atmosphere.brightness = 3.0;
    env.atmosphere.sun_size = 2.0;
    let before = light.sh;
    light.update_drawn(&env, 4);
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (1, 11, 11));
    assert!((light.sh[0].x - before[0].x * 6.0).abs() < 1e-4 * before[0].x * 6.0);
    // The card's update keeps no drawn view, and a changed medium builds the tables again.
    env.atmosphere.mie_scattering *= 2.0;
    light.update(&env);
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (2, 12, 11));
    assert!(light.physical.as_ref().unwrap().view.is_none());
    // Back to the gradient and to the physical sky again: the same air builds nothing.
    let physical_sh = light.sh;
    env.atmosphere.physical = false;
    light.update(&env);
    assert!(light.physical.is_none() && light.sh == SkyLight::of(&env).sh);
    env.atmosphere.physical = true;
    light.update(&env);
    assert_eq!((light.builds.tables, light.builds.ambient, light.builds.view), (2, 12, 11));
    assert_eq!(light.sh, physical_sh);
    env.atmosphere.physical = false;
    light.update(&env);
    assert_eq!(light.sh, SkyLight::of(&env).sh, "and the gradient's light again");
}

#[test]
fn any_thread_count_builds_the_same_bits() {
    let a = earth();
    let t1 = Tables::build(&a, 1);
    assert_eq!(t1, Tables::build(&a, 7));
    let sun = dir(0.0, 12.0).y;
    assert_eq!(build_view(&a, &t1, sun, (40, 21, 8), 1), build_view(&a, &t1, sun, (40, 21, 8), 5));
}

#[test]
fn the_sky_lights_a_ground_a_fifth_as_much_as_the_sun_at_forty_degrees() {
    // Clear-sky diffuse light on level ground is about 10 to 25 per cent of
    // the sun's there with the sun 40 degrees up.
    let mut env = Environment { atmosphere: earth(), sun_dir: dir(0.0, 40.0), ..Environment::default() };
    env.sun_color = crate::render::atmosphere::sun_transmittance(&env.atmosphere, env.sun_dir);
    let light = SkyLight::of(&env);
    let sky = light.irradiance(Vec3::UP) * (crate::scene::AMBIENT_FILL * std::f32::consts::PI);
    let sun = env.sun_color * env.sun_dir.y;
    let share = sum(sky) / (sum(sky) + sum(sun));
    assert!((0.08..0.3).contains(&share), "{share}: sky {sky:?} sun {sun:?}");
}

#[test]
#[ignore = "prints how far smaller sky-view tables are from a fine one; run with --ignored --nocapture"]
fn view_size_study() {
    let a = earth();
    let tables = Tables::build(&a, 16);
    for sun_height in [1.0f32, 8.0, 40.0] {
        let mu = dir(0.0, sun_height).y;
        let fine = build_view(&a, &tables, mu, (384, 217, 40), 16);
        // 8-bit levels after exposure (brightest sky near 0.8) and x / (1 + x), over a 720 x 360 panorama
        // of the upper sky plus 10 degrees below the horizon.
        let level = |c: Vec3| {
            [c.x, c.y, c.z].map(|v| {
                let v = v * 4.0;
                (255.0 * (v / (1.0 + v)).powf(1.0 / 2.2)).round()
            })
        };
        let sky = |lut: &Lut, d: Vec3| {
            let (u, v) = view_uv(d, dir(0.0, sun_height));
            lut.sample(u, v)
        };
        for size in
            [(192, 109, 20), (128, 73, 20), (96, 55, 20), (192, 109, 12), (192, 109, 30), (128, 73, 30), (128, 73, 24)]
        {
            let lut = build_view(&a, &tables, mu, size, 16);
            let (mut worst, mut sum, mut off, mut n) = (0.0f32, 0.0f32, 0, 0);
            for j in 0..360 {
                for i in 0..720 {
                    let d = dir(i as f32 * 0.5, 90.0 - j as f32 * (100.0 / 360.0));
                    let (p, q) = (level(sky(&fine, d)), level(sky(&lut, d)));
                    let m = (0..3).map(|k| (p[k] - q[k]).abs()).fold(0.0, f32::max);
                    worst = worst.max(m);
                    sum += m;
                    off += (m > 1.0) as usize;
                    n += 1;
                }
            }
            println!(
                "sun {sun_height:>4}: {size:?}: worst {worst} levels, mean {:.3}, {:.2}% of directions off by more than 1",
                sum / n as f32,
                100.0 * off as f32 / n as f32
            );
        }
    }
}

#[test]
#[ignore = "prints how long the tables take; run with --ignored --nocapture"]
fn table_build_times() {
    let a = earth();
    let time = |f: &dyn Fn()| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            f();
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        best
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let tables = Tables::build(&a, threads);
    let sun = dir(0.0, 20.0).y;
    println!(
        "tables 1 thread {:.2} ms, {threads} threads {:.2} ms",
        time(&|| drop(Tables::build(&a, 1))),
        time(&|| drop(Tables::build(&a, threads)))
    );
    for size in [VIEW, AMBIENT_VIEW, (192, 109, 20)] {
        println!(
            "view {size:?}: 1 thread {:.2} ms, {threads} threads {:.2} ms",
            time(&|| drop(build_view(&a, &tables, sun, size, 1))),
            time(&|| drop(build_view(&a, &tables, sun, size, threads)))
        );
    }
    let env = Environment { atmosphere: a, ..Environment::default() };
    let mut light = SkyLight::NONE;
    light.update(&env);
    let moved = Environment { sun_dir: dir(1.0, 21.0), ..env };
    println!(
        "moving sun, card's update (ambient view + harmonics): {:.2} ms",
        time(&|| {
            let mut l = light.clone();
            l.update(&moved);
        })
    );
    use super::aerial::{build_aerial, AERIAL, AERIAL_COARSE};
    println!(
        "aerial {:.2} ms ({threads} threads), particles' aerial {:.2} ms (1 thread)",
        time(&|| drop(build_aerial(&a, &tables, sun, AERIAL, threads))),
        time(&|| drop(build_aerial(&a, &tables, sun, AERIAL_COARSE, 1)))
    );
    let off = Environment { atmosphere: Atmosphere { aerial_scale: 0.0, ..a }, ..env };
    let moved_off = Environment { sun_dir: dir(1.0, 21.0), ..off };
    let mut light = SkyLight::NONE;
    light.update(&off);
    println!(
        "moving sun, card's update with aerial-scale 0: {:.2} ms",
        time(&|| {
            let mut l = light.clone();
            l.update(&moved_off);
        })
    );
}
