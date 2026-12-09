//! Tests of depth of field (`dof`): the lens maths, the aperture's shape and
//! the picture it makes: bokeh, no halos round sharp edges, near blur over
//! what is behind it.

use super::dof::*;
use super::half;
use crate::camera::Camera;
use crate::math::Vec3;

const W: usize = 96;
const H: usize = 64;

fn camera(f_stop: f32, focus: f32) -> Camera {
    let mut c = Camera::new(Vec3::ZERO);
    // A 50 mm lens on a 24 mm sensor height.
    c.fov_y = 2.0 * (12.0f32 / 50.0).atan();
    c.film.dof = Dof { on: true, f_stop, focus_distance: focus, max_blur: 0.2, ..Dof::default() };
    c
}

/// The depth-buffer value of distance `z` for `camera`.
fn depth_of(camera: &Camera, z: f32) -> f32 {
    let (n, f) = (camera.near, camera.far);
    ((f + n - 2.0 * f * n / z) / (f - n) + 1.0) * 0.5
}

fn light(c: [f32; 3]) -> u64 {
    half::to_half(c[0]) as u64 | (half::to_half(c[1]) as u64) << 16 | (half::to_half(c[2]) as u64) << 32
}

/// The light after depth of field, the picture given by `at(x, y)` (colour, distance).
fn blurred(camera: &Camera, at: impl Fn(usize, usize) -> ([f32; 3], f32), threads: usize) -> Vec<[f32; 3]> {
    let mut l: Vec<u64> = (0..W * H).map(|i| light(at(i % W, i / W).0)).collect();
    let d: Vec<f32> = (0..W * H).map(|i| depth_of(camera, at(i % W, i / W).1)).collect();
    let plan = Plan::of(camera, (W, H)).expect("on");
    apply(&mut l, &d, (W, H), &plan, &mut Buffers::default(), threads);
    l.iter().map(|&p| half::unpack(p)).collect()
}

#[test]
fn the_circle_of_confusion_is_the_thin_lens_in_pixels() {
    let c = camera(2.0, 5.0);
    let plan = Plan::of(&c, (W, 720)).unwrap();
    // A = 25 mm, F = 50 mm, P = 5 m, z = 10 m: 0.126 mm on the sensor, 3.79 pixels across of 720.
    let want = 0.025 * 0.05 * 5.0 / (10.0 * 4.95) / 0.024 * 720.0 * 0.5;
    assert!((plan.coc(10.0, 5.0) - want).abs() < 1e-3, "{} vs {want}", plan.coc(10.0, 5.0));
    assert_eq!(plan.coc(5.0, 5.0), 0.0, "sharp at the focus");
    assert!(plan.coc(2.0, 5.0) < 0.0, "in front: negative");
    assert!(Plan::of(&Camera::new(Vec3::ZERO), (W, H)).is_none(), "off by default");
}

#[test]
fn the_aperture_has_its_blades_and_rings() {
    assert_eq!(samples(3, 0, 0.0).len(), 49);
    assert_eq!(samples(5, 0, 0.0).len(), MAX_SAMPLES);
    let hexagon = samples(1, 6, 0.0);
    let reach = |s: &[f32; 3]| (s[0] * s[0] + s[1] * s[1]).sqrt();
    let (lo, hi) = hexagon[1..].iter().map(reach).fold((9.0f32, 0.0f32), |(a, b), r| (a.min(r), b.max(r)));
    assert!(lo >= 30f32.to_radians().cos() - 1e-4 && hi <= 1.0 + 1e-4, "{lo} {hi}");
    assert!(samples(1, 0, 0.0)[1..].iter().all(|s| (reach(s) - 1.0).abs() < 1e-5), "round");
}

#[test]
fn autofocus_at_an_edge_holds_through_every_jitter() {
    // A near post (2 m) on the left, a far wall (20 m) on the right; each of
    // temporal anti-aliasing's 8 jitters moves the edge up to half a pixel
    // across the autofocus point's pixel (the picture's centre, 48).
    let mut c = camera(1.4, 5.0);
    c.film.dof.autofocus = true;
    let plan = Plan::of(&c, (W, H)).unwrap();
    assert_eq!(plan.autofocus, Some([48, 32]));
    let focus: Vec<f32> = (0..8)
        .map(|n| {
            let edge = 48.5 + super::taa::jitter(n)[0];
            let d: Vec<f32> =
                (0..W * H).map(|i| depth_of(&c, if ((i % W) as f32 + 0.5) < edge { 2.0 } else { 20.0 })).collect();
            focus(&plan, &d, (W, H))
        })
        .collect();
    assert!(focus.iter().all(|&f| (f - 2.0).abs() < 0.01), "the focus jumped: {focus:?}");
}

#[test]
fn a_far_highlight_spreads_into_a_disc_of_its_blur() {
    let c = camera(0.7, 0.6);
    let plan = Plan::of(&c, (W, H)).unwrap();
    let r = plan.coc(50.0, 0.6);
    let out = blurred(&c, |x, y| (if (x, y) == (48, 32) { [400.0; 3] } else { [0.0; 3] }, 50.0), 2);
    let lit = out.iter().filter(|c| c[0] > 0.05).count() as f32;
    let disc = std::f32::consts::PI * r * r;
    assert!(r > 4.0 && lit > disc * 0.5 && lit < disc * 2.0, "{lit} pixels lit, a disc of radius {r} is {disc}");
}

#[test]
fn a_sharp_edge_keeps_its_colour_in_front_of_a_blurred_background() {
    // Left: in focus at 2 m, red; right: far behind, bright white.
    let c = camera(1.4, 2.0);
    let scene = |x: usize, _| if x < W / 2 { ([1.0, 0.0, 0.0], 2.0) } else { ([20.0; 3], 60.0) };
    let out = blurred(&c, scene, 3);
    for y in 0..H {
        for x in 0..W / 2 - 1 {
            let p = out[y * W + x];
            assert!(p[1] < 0.02 && (p[0] - 1.0).abs() < 0.02, "white bled onto the sharp side at {x},{y}: {p:?}");
        }
    }
}

#[test]
fn a_blurred_foreground_spreads_over_the_sharp_background() {
    // A near white square (0.5 m) over a black wall in focus at 3 m.
    let c = camera(1.4, 3.0);
    let near = |x: usize, y: usize| (36..60).contains(&x) && (20..44).contains(&y);
    let out = blurred(&c, |x, y| if near(x, y) { ([1.0; 3], 0.5) } else { ([0.0; 3], 3.0) }, 2);
    let outside = out[32 * W + 33][0];
    assert!(outside > 0.05, "three pixels outside the square: {outside}");
    let same = blurred(&c, |x, y| if near(x, y) { ([1.0; 3], 0.5) } else { ([0.0; 3], 3.0) }, 1);
    assert_eq!(out, same, "any thread count, the same light");
}
