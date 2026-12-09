//! The fog's medium and its light volume against closed forms and plain
//! integrals: the old fog kept to the bit, the height integral, the phase,
//! a lit uniform fog, shadows and lamps, and the same texels on any thread count.

use super::fog::{density, fogged, noise_term, optical_depth, phase};
use super::fog_volume::{slice_depth, FogLights, FogVolume};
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

/// The volume with the sky's light `sky` (`fog::ambient`).
fn built_under(env: &Environment, sky: Vec3, threads: usize) -> FogVolume {
    let mut v = FogVolume::default();
    assert!(v.build(env, &camera(), (64, 36), FogLights { sun: None, lamps: None, sky }, threads));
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
    assert_eq!(slice_depth(64, 64, 50.0), 50.0);
    assert!(slice_depth(1, 64, 50.0) < 0.02);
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
