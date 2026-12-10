//! The fog's medium and its light volume against closed forms and plain
//! integrals: the old fog kept to the bit, the height integral, the phase,
//! a lit uniform fog, shadows and lamps, and the same texels on any thread count.

use super::fog::{density, fogged, noise_term, optical_depth, phase};
use super::fog_volume::{column_ndc, interleave, lamps_at, slice_depth, slice_of, FogLights, FogVolume};
use crate::camera::Camera;
use crate::math::Vec3;
use crate::scene::{Environment, Fog};

fn lit_env() -> Environment {
    let mut env = Environment { fog_density: 0.05, ..Default::default() };
    env.fog = Fog { light: 1.0, distance: 40.0, ..Fog::default() };
    env
}

fn camera() -> Camera {
    Camera::new(Vec3::new(0.0, 2.0, 0.0))
}

fn built(env: &Environment, threads: usize) -> FogVolume {
    built_under(env, Vec3::ZERO, threads)
}

/// The volume with the sky's light `sky` (`fog::ambient`), of a 640x360
/// picture: each slice's light is gathered over the columns beside it, so
/// a much coarser grid mixes in the sun's phase from other ways (bounded
/// on its own in `a_small_picture_s_gather_mixes_in_little_of_other_ways`).
fn built_under(env: &Environment, sky: Vec3, threads: usize) -> FogVolume {
    built_at(env, sky, (640, 360), threads)
}

fn built_at(env: &Environment, sky: Vec3, size: (usize, usize), threads: usize) -> FogVolume {
    let mut v = FogVolume::default();
    assert!(v.build(env, &camera(), size, FogLights { sun: None, lamps: None, sky }, threads));
    v
}

#[test]
fn without_height_or_light_it_is_the_old_fog_to_the_bit() {
    let env = Environment::default();
    let (color, haze) = (Vec3::new(0.3, 0.2, 0.1), Vec3::new(0.5, 0.6, 0.7));
    for dist in [0.5f32, 7.0, 77.0, 900.0] {
        let world = Vec3::new(0.0, 0.0, -dist);
        let old = color.lerp(haze, 1.0 - (-dist * env.fog_density).exp());
        assert_eq!(fogged(&env, None, (color, haze), Vec3::ZERO, world, dist), old, "{dist} m");
    }
}

#[test]
fn the_height_integral_matches_a_fine_sum() {
    let mut env = Environment { fog_density: 0.08, ..Default::default() };
    env.fog.falloff = 0.3;
    env.fog.height = 1.5;
    let (from, to) = (Vec3::new(0.0, 0.5, 0.0), Vec3::new(30.0, 9.0, -20.0));
    let dist = (to - from).length();
    let n = 20_000;
    let sum: f32 = (0..n).map(|i| density(&env, from + (to - from) * ((i as f32 + 0.5) / n as f32))).sum::<f32>()
        * (dist / n as f32);
    let closed = optical_depth(&env, from, to, dist);
    assert!((closed - sum).abs() < 1e-3 * sum, "closed {closed}, summed {sum}");
    // A level ray: just the density there times the distance.
    let level = optical_depth(&env, from, Vec3::new(10.0, 0.5, 0.0), 10.0);
    assert!((level - 10.0 * density(&env, from)).abs() < 1e-5, "{level}");
}

/// The density's integral from `from` to `to` in f64, by a fine midpoint sum.
fn integral_f64(env: &Environment, from: Vec3, to: Vec3) -> f64 {
    let (fog, n) = (&env.fog, 200_000);
    let (y0, y1, dist) = (from.y as f64, to.y as f64, (to - from).length() as f64);
    let sum: f64 = (0..n)
        .map(|i| {
            let y = y0 + (y1 - y0) * ((i as f64 + 0.5) / n as f64);
            (-fog.falloff as f64 * (y - fog.height as f64)).min(40.0).exp()
        })
        .sum();
    sum * env.fog_density as f64 * dist / n as f64
}

#[test]
fn an_eye_far_above_the_fog_still_sees_the_fog_below_it() {
    // Far above the fog's height the height term underflows and its other half
    // overflows; their product was inf or NaN (fully hazed, or a black pixel).
    let mut env = Environment { fog_density: 0.05, ..Default::default() };
    for (falloff, eye_y) in [(0.35f32, 260.0f32), (0.35, 300.0), (0.35, 1000.0), (2.0, 50.0)] {
        env.fog.falloff = falloff;
        let (eye, ground) = (Vec3::new(0.0, eye_y, 40.0), Vec3::new(0.0, 0.0, 0.0));
        for (from, to) in [(eye, ground), (ground, eye)] {
            let dist = (to - from).length();
            let (closed, exact) = (optical_depth(&env, from, to, dist), integral_f64(&env, from, to));
            assert!(closed.is_finite(), "falloff {falloff}, eye {eye_y} m: {closed}");
            assert!(
                (closed as f64 - exact).abs() < 1e-3 * exact,
                "falloff {falloff}, eye {eye_y} m: {closed} vs {exact}"
            );
        }
        let seen = fogged(&env, None, (Vec3::ONE, Vec3::ZERO), eye, ground, (ground - eye).length());
        assert!(seen.x.is_finite() && seen.x > 0.0, "falloff {falloff}, eye {eye_y} m: the ground shows through");
    }
}

#[test]
fn the_phase_spreads_all_the_light_and_leans_forward() {
    for g in [-0.5f32, 0.0, 0.6, 0.9] {
        let n = 4000;
        // Integral over the sphere: 2 pi times the integral over cos from -1 to 1.
        let total: f32 = (0..n).map(|i| phase(g, -1.0 + 2.0 * (i as f32 + 0.5) / n as f32)).sum::<f32>()
            * (2.0 / n as f32)
            * std::f32::consts::TAU;
        assert!((total - 1.0).abs() < 0.02, "g {g}: {total}");
    }
    assert!(phase(0.6, 1.0) > 10.0 * phase(0.6, 0.0), "forward scattering looks toward the light");
}

#[test]
fn a_lit_uniform_fog_lets_through_and_scatters_what_the_closed_form_says() {
    let env = lit_env();
    let v = built(&env, 4);
    let cam = camera();
    // The middle column: a ray along the view, so distance is depth.
    let p = cam.position + cam.forward() * 30.0;
    let (light, through) = v.sample(p);
    let expect_t = (-0.05f32 * 30.0).exp();
    assert!((through - expect_t).abs() < 0.01, "through {through}, closed {expect_t}");
    let ray = (p - cam.position).normalize();
    let sun = env.sun_color * phase(env.fog.anisotropy, ray.dot(env.sun_dir));
    let expect = sun * (std::f32::consts::PI * (1.0 - expect_t)); // fog::scatter
    assert!((light - expect).length() < 0.02 * expect.length() + 1e-4, "light {light:?}, closed {expect:?}");
    // In front of the camera nothing yet; the whole way for the sky.
    let (near, t0) = v.sample(cam.position + cam.forward() * 1e-4);
    assert!(near.length() < 1e-3 && t0 > 0.999, "{near:?} {t0}");
}

#[test]
fn a_small_picture_s_gather_mixes_in_little_of_other_ways() {
    // A pane 64x36 has 7 columns by 4 rows on the medium grid: each column's
    // light comes from rays up to two columns, about 24 degrees, apart, and
    // the sun's phase differs between them. Looking toward the sun the
    // phase peaks, so the gather dulls that glow most. Points between column
    // centres are off as well, gathered or not (the texels are blended).
    let mut env = lit_env();
    let cam = camera();
    let worst = |env: &Environment| {
        let v = built_at(env, Vec3::ZERO, (64, 36), 2);
        let (t, mut worst) = ((-0.05f32 * 30.0).exp(), 0.0f32);
        for (x, y) in [(0.0f32, 0.0f32), (0.5, 0.0), (-0.6, 0.3), (0.3, -0.4)] {
            let d = (cam.forward() + Vec3::new(x, y, 0.0)).normalize();
            let p = cam.position + d * (30.0 / d.dot(cam.forward()));
            let sun = env.sun_color * phase(env.fog.anisotropy, d.dot(env.sun_dir));
            let expect = sun * (std::f32::consts::PI * (1.0 - t)); // fog::scatter
            worst = worst.max((v.sample(p).0 - expect).length() / expect.length());
        }
        worst
    };
    let away = worst(&env);
    // The sun ahead, a little up: forward scattering (g 0.6) at its strongest.
    env.sun_dir = Vec3::new(0.0, 0.2, -1.0).normalize();
    let toward = worst(&env);
    println!("worst share off: {:.2}% the default sun, {:.2}% looking into it", away * 100.0, toward * 100.0);
    // Measured: 9.88% and 22.28%; without the gather 8.56% and 7.01%.
    assert!(away < 0.11 && toward < 0.245, "{away} {toward}");
}

#[test]
fn the_fog_is_lit_on_the_same_scale_as_surfaces() {
    // Surfaces send back their albedo times sun_color (an irradiance over π)
    // and times the sky's irradiance over π times the ambient fill. A thick
    // white fog that scatters every way alike then sends back a quarter of
    // what a white matte surface facing the sun does (E/4π against E/π),
    // and the sky's light it scatters is the fill a white matte surface
    // gets, averaged over every way it could face. Scaled otherwise, far
    // things fade toward air too bright or too dark against what stands near.
    let mut env = lit_env();
    (env.fog_density, env.fog.anisotropy, env.sun_color) = (2.0, 0.0, Vec3::ONE);
    let v = built(&env, 2);
    let (light, through) = v.sample(camera().position + camera().forward() * 39.0);
    assert!(through < 1e-6 && (light - Vec3::splat(0.25)).length() < 0.01, "{light:?}");
    let sky = super::ambient::SkyLight::of(&env);
    // The fill's mean over 20,000 ways evenly spread on the sphere (a Fibonacci spiral).
    let n = 20_000;
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    let sum = (0..n).fold(Vec3::ZERO, |sum, i| {
        let y = 1.0 - (2 * i + 1) as f32 / n as f32;
        let (r, a) = ((1.0 - y * y).sqrt(), golden * i as f32);
        sum + sky.irradiance(Vec3::new(r * a.cos(), y, r * a.sin()))
    });
    let want = sum * env.ambient * (1.0 / n as f32);
    let got = super::fog::ambient(&env, &sky);
    assert!((got - want).length() < 1e-3 * want.length(), "{got:?} against {want:?}");
}

#[test]
fn past_the_volume_the_rest_fades_in_closed_form() {
    let mut env = lit_env();
    env.sun_color = Vec3::ZERO;
    let v = built(&env, 2);
    let cam = camera();
    // A white surface in a black fog: what is left is what the fog lets through.
    let (color, haze) = (Vec3::ONE, Vec3::new(0.3, 0.6, 0.9));
    for dist in [20.0f32, 39.0, 41.0, 200.0] {
        let world = cam.position + cam.forward() * dist;
        let through = fogged(&env, Some(&v), (color, haze), cam.position, world, dist).x;
        let expect = (-0.05 * dist).exp();
        assert!((through - expect).abs() < 0.01, "{dist} m: {through} against {expect}");
    }
    // Lit by the sky and the sun: a black surface far past the reach is the
    // fog's own colour, as one just inside is the sky's light and the sun's
    // scattered so far; nothing jumps at the reach.
    env.sun_color = Vec3::new(0.0, 4.0, 0.0);
    let v = built_under(&env, Vec3::new(0.5, 0.0, 0.0), 2);
    let seen = |dist: f32| {
        let world = cam.position + cam.forward() * dist;
        fogged(&env, Some(&v), (Vec3::ZERO, haze), cam.position, world, dist)
    };
    let own = super::fog::color(&env, &v, cam.forward());
    assert!((seen(400.0) - own).length() < 0.01 * own.length(), "{:?} against {own:?}", seen(400.0));
    let (inside, past) = (seen(39.9), seen(40.1));
    assert!((inside - past).length() < 0.01 * own.length(), "{inside:?} then {past:?}");
}

#[test]
fn the_same_texels_on_any_thread_count_and_every_build() {
    let mut env = lit_env();
    env.fog.noise = 0.8;
    env.fog.falloff = 0.1;
    let one = built(&env, 1);
    for threads in [2, 7] {
        assert!(one.texels == built(&env, threads).texels, "{threads} threads");
    }
}

#[test]
fn the_noise_is_fixed_and_stays_near_one() {
    let fog = Fog { noise: 0.5, noise_size: 2.0, ..Fog::default() };
    let mut sum = 0.0;
    for i in 0..1000 {
        let p = Vec3::new(i as f32 * 0.37, (i % 13) as f32 * 0.9, -(i as f32) * 0.21);
        let n = noise_term(&fog, p);
        assert!((0.5..=1.5).contains(&n), "{n}");
        assert_eq!(n, noise_term(&fog, p), "the same point, the same number");
        sum += n;
    }
    assert!((sum / 1000.0 - 1.0).abs() < 0.1, "mean {}", sum / 1000.0);
    assert_eq!(noise_term(&Fog::default(), Vec3::ONE), 1.0, "no noise: exactly 1");
}

#[test]
fn slices_are_fine_near_and_end_at_the_reach() {
    assert_eq!(slice_depth(0, 64, 50.0), 0.0);
    assert!((slice_depth(64, 64, 50.0) - 50.0).abs() < 1e-3);
    assert!(slice_depth(1, 64, 50.0) < 0.11, "{}", slice_depth(1, 64, 50.0));
    // Past a couple of metres each slice is about the same share of its depth.
    let share = |k: usize| (slice_depth(k + 1, 48, 64.0) - slice_depth(k, 48, 64.0)) / slice_depth(k + 1, 48, 64.0);
    assert!((share(30) - share(46)).abs() < 0.02, "{} {}", share(30), share(46));
    for k in 0..=48 {
        let t = slice_of(slice_depth(k, 48, 64.0), 64.0) * 48.0;
        assert!((t - k as f32).abs() < 1e-3, "slice end {k} found at {t}");
    }
}

#[test]
fn any_three_columns_side_by_side_sample_their_slice_a_third_apart() {
    for (col, row) in [(0, 0), (1, 0), (5, 7), (11, 2)] {
        let mut three: Vec<f32> = (0..3).map(|i| interleave(col + i, row)).collect();
        three.sort_by(f32::total_cmp);
        for pair in three.windows(2) {
            assert!((pair[1] - pair[0] - 1.0 / 3.0).abs() < 1e-6, "{three:?} at {col},{row}");
        }
        // The rows' thirds differ, so what is left does not line up down the picture.
        let mut block: Vec<f32> = (0..9).map(|i| interleave(col + i % 3, row + i / 3)).collect();
        block.sort_by(f32::total_cmp);
        block.dedup();
        assert_eq!(block.len(), 9, "block at {col},{row}");
    }
}

/// A uniform fog lit only by a spot at `at` shining along `dir` with a hard
/// cone edge, full inside 20 degrees and nothing past it, in a 320x180 picture.
fn hard_beam(at: Vec3, dir: Vec3) -> (Environment, super::clusters::LightGrid) {
    let mut env = lit_env();
    env.sun_color = Vec3::ZERO;
    let (scale, offset) = (2000.0, -0.94 * 2000.0);
    let lamp = super::lights::Lamp {
        at,
        range: 40.0,
        dir,
        scale,
        color: Vec3::splat(100.0),
        offset,
        inv_range2: 1.0 / 1600.0,
        shadow: None,
        index: 0,
        volume: 1.0,
    };
    let mut lamps = super::clusters::LightGrid::default();
    lamps.build(&[lamp], &camera(), BEAM_SIZE.0 as f32 / BEAM_SIZE.1 as f32);
    (env, lamps)
}

const BEAM_SIZE: (usize, usize) = (320, 180);

/// Each column's light, the whole way through the volume built with `grid`.
fn beam_volume(env: &Environment, lamps: &super::clusters::LightGrid, grid: (usize, usize, usize, usize)) -> Vec<f32> {
    let spots = super::spot_shadows::SpotShadows::default();
    let lights = FogLights { sun: None, lamps: Some((lamps, &spots)), sky: Vec3::ZERO };
    let mut v = FogVolume::default();
    assert!(v.build_grid(env, (&camera(), BEAM_SIZE), grid, lights, 4));
    let (cols, rows, slices, _) = grid;
    (0..cols * rows).map(|i| v.texels[i * (slices + 1) + slices][0]).collect()
}

/// The same columns' light by a plain sum along each centre ray, 4,000
/// steps to the reach: no slices and no gather, so the truth the grid is held to.
fn beam_marched(env: &Environment, lamps: &super::clusters::LightGrid, (cols, rows): (usize, usize)) -> Vec<f32> {
    let spots = super::spot_shadows::SpotShadows::default();
    let lights = FogLights { sun: None, lamps: Some((lamps, &spots)), sky: Vec3::ZERO };
    let cam = camera();
    let rays = cam.ray_basis(BEAM_SIZE.0 as f32 / BEAM_SIZE.1 as f32);
    let (n, tint) = (4000, super::fog::scatter(&env.fog));
    let dz = env.fog.distance / n as f32;
    (0..cols * rows)
        .map(|i| {
            let (x, y) = (column_ndc(i % cols, cols), -column_ndc(i / cols, rows));
            let d = rays.forward + rays.right * x + rays.up * y;
            let (len, dir) = (d.length(), d.normalize());
            let (mut light, mut kept) = (0.0f32, 1.0f32);
            for j in 0..n {
                let p = cam.position + d * ((j as f32 + 0.5) * dz);
                let e = (-density(env, p) * dz * len).exp();
                light += lamps_at(&lights, p, dir, env.fog.anisotropy).x * kept * (1.0 - e);
                kept *= e;
            }
            light * tint.x
        })
        .collect()
}

/// The medium grid's columns against the marched truth, as shares of the
/// brightest column: the error's root mean square, and how far each
/// column's error stands off the mean of its two neighbours' along the row
/// (stripes a column wide; a smooth spread barely moves it).
fn beam_errors(at: Vec3, dir: Vec3, grid: (usize, usize, usize, usize)) -> (f32, f32) {
    let (env, lamps) = hard_beam(at, dir);
    let (cols, rows) = (grid.0, grid.1);
    let (fast, truth) = (beam_volume(&env, &lamps, grid), beam_marched(&env, &lamps, (cols, rows)));
    let brightest = truth.iter().fold(0.0, |a: f32, &b| a.max(b));
    assert!(brightest > 0.05, "the beam lights the fog: {brightest}");
    let errs: Vec<f32> = fast.iter().zip(&truth).map(|(f, t)| (f - t) / brightest).collect();
    let rms = (errs.iter().map(|e| e * e).sum::<f32>() / errs.len() as f32).sqrt();
    let flips = (0..rows)
        .flat_map(|r| (1..cols - 1).map(move |c| r * cols + c))
        .map(|i| (errs[i] - (errs[i - 1] + errs[i + 1]) * 0.5).abs())
        .sum::<f32>()
        / (rows * (cols - 2)) as f32;
    (rms, flips)
}

#[test]
fn hard_edged_beams_leave_no_stripes_and_little_light_beside_them() {
    // Each column's ray crosses a beam's edges somewhere inside a slice.
    // Points at the same depths in every column caught an edge or missed it
    // by turns: stripes a column wide (the cottage's windows at dusk). The
    // gather that evens them out spreads light sideways by a column, which
    // a shaft standing up in the view shows at its sides. Both against a
    // plain sum along each column's ray, on the medium grid of a 320x180
    // picture, a beam across the view and a shaft down through it.
    let grid = (32, 18, 48, 2);
    let across = beam_errors(Vec3::new(16.0, 2.0, -10.0), Vec3::new(-1.0, 0.0, 0.0), grid);
    let down = beam_errors(Vec3::new(1.5, 12.0, -12.0), Vec3::new(0.0, -1.0, 0.0), grid);
    println!("across: rms {:.3}%, stripes {:.3}%", across.0 * 100.0, across.1 * 100.0);
    println!("down: rms {:.3}%, stripes {:.3}%", down.0 * 100.0, down.1 * 100.0);
    // Measured (rms, stripes, in % of the brightest column), across then down:
    //   this grid:                         0.842, 0.168   2.185, 0.712
    //   five columns gathered, not three:  1.635, 0.185   4.337, 0.928 (fails: twice the spread)
    //   the old fixed points, 64 even slices, 12-pixel columns:
    //                                      0.333, 0.195   0.632, 0.265 (fails: stripes across)
    //   these points without the gather:   0.436, 0.182   0.497, 0.136
    // The old grid errs less here by root mean square: on these razor-edged
    // beams the gather's spread costs more than the stripes it takes away.
    assert!(across.0 < 0.0093 && down.0 < 0.024, "spread sideways: rms {across:?} {down:?}");
    assert!(across.1 < 0.00185 && down.1 < 0.0079, "stripes: {across:?} {down:?}");
}

#[test]
fn no_light_or_an_orthographic_camera_builds_nothing() {
    let mut v = FogVolume::default();
    let lights = || FogLights { sun: None, lamps: None, sky: Vec3::ZERO };
    let none = Environment { fog_density: 0.0, ..lit_env() };
    assert!(!v.build(&none, &camera(), (64, 36), lights(), 1), "fog-light on a fog of density 0");
    assert!(!v.build(&Environment::default(), &camera(), (64, 36), lights(), 1));
    let flat = Camera { projection: crate::camera::Projection::Orthographic, ..camera() };
    assert!(!v.build(&lit_env(), &flat, (64, 36), lights(), 1));
}
