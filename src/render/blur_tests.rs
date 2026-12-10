//! Motion blur's maths (`blur.rs`) on small made-up pictures.

use super::blur::*;
use crate::camera::Camera;
use crate::math::Vec3;

fn camera(shutter: f32) -> Camera {
    let mut c = Camera::new(Vec3::new(0.0, 1.0, 5.0));
    c.film.blur.shutter = shutter;
    c
}

fn plan(source: Source) -> Plan {
    let mut c = camera(360.0);
    c.film.blur.source = source;
    c.film.blur.max_length = 0.5; // a radius of 22 pixels: nothing cut short
    let mut turned = c;
    turned.yaw += 0.05;
    Plan::of(&turned, Some(&c), true, (160, 90)).expect("something moved")
}

#[test]
fn off_still_and_cut_frames_have_no_plan() {
    let c = camera(180.0);
    assert!(Plan::of(&camera(0.0), None, true, (160, 90)).is_none(), "a shutter of 0 is off");
    assert!(Plan::of(&c, Some(&c), false, (160, 90)).is_none(), "nothing moved");
    assert!(Plan::of(&c, None, false, (160, 90)).is_none(), "no frame before");
    assert!(Plan::of(&c, Some(&c), true, (160, 90)).is_some_and(|p| p.reproject.is_none()), "only the world moved");
    let mut far = c;
    far.position.x += 3.0;
    assert!(Plan::of(&far, Some(&c), false, (160, 90)).is_none(), "a cut is not smeared");
    let mut turned = c;
    turned.yaw += 0.01;
    assert!(Plan::of(&turned, Some(&c), false, (160, 90)).is_some_and(|p| p.reproject.is_some()));
    let mut flat = c;
    flat.film.blur.max_length = 0.0;
    assert!(Plan::of(&flat, Some(&turned), true, (160, 90)).is_none(), "no length: off");
}

#[test]
fn velocity_is_the_sum_of_the_camera_and_the_objects_halved_by_the_shutter_and_cut_to_the_longest() {
    let both = plan(Source::Both);
    let (cam_only, obj_only) = (plan(Source::Camera), plan(Source::Objects));
    let (x, y, size) = (80, 45, (160, 90));
    let cam = velocity(&cam_only, (x, y), size, 0.99, [0.0, 0.0]);
    assert!(cam[0].abs() > 0.1, "a turn moves the middle sideways: {cam:?}");
    assert_eq!(velocity(&obj_only, (x, y), size, 0.99, [0.0, 0.0])[..2], [0.0, 0.0], "no object motion, none");
    let o = velocity(&obj_only, (x, y), size, 0.99, [2.0, 0.0]);
    assert!((o[0] - 2.0 * obj_only.scale).abs() < 1e-5, "an object's motion times half the shutter: {o:?}");
    let sum = velocity(&both, (x, y), size, 0.99, [2.0, 0.0]);
    assert!((sum[0] - (cam[0] + o[0])).abs() < 1e-4, "both add up");
    let long = velocity(&obj_only, (x, y), size, 0.99, [1000.0, 0.0]);
    assert!((long[0].hypot(long[1]) - obj_only.radius).abs() < 1e-3, "cut to the longest: {long:?}");
    // The sky turns with the camera (a point at infinity); depth is its linear distance.
    let sky = velocity(&cam_only, (x, y), size, f32::INFINITY, [0.0, 0.0]);
    assert!(sky[0].abs() > 0.1 && (sky[2] - cam_only.far).abs() < 1.0, "{sky:?}");
}

#[test]
fn the_jitter_is_a_fixed_function_of_the_pixel_and_stays_below_one() {
    let all: Vec<f32> = (0..64).flat_map(|y| (0..64).map(move |x| jitter(x, y))).collect();
    assert!(all.iter().all(|j| (0.0..1.0).contains(j)));
    assert_eq!(all[7 * 64 + 9], jitter(9, 7));
    let mean = all.iter().sum::<f32>() / all.len() as f32;
    assert!((mean - 0.5).abs() < 0.05, "spread over 0 to 1: {mean}");
}

/// A 1D strip as a picture of one row: `light` and `vel` read from it.
fn row(
    n: usize,
    light: impl Fn(usize) -> [f32; 3],
    vel: impl Fn(usize) -> [f32; 3],
) -> impl Fn(usize) -> ([f32; 3], [f32; 3]) {
    move |x| (light(x.min(n - 1)), vel(x.min(n - 1)))
}

#[test]
fn a_tile_without_smear_keeps_the_light_and_even_motion_keeps_a_flat_colour() {
    let p = plan(Source::Both);
    let flat = |_: usize| [0.3, 0.5, 0.7];
    let moving = |_: usize| [6.0, 0.0, 10.0];
    let r = row(64, flat, moving);
    let g = |near: [f32; 2]| gather(&p, (32, 0), (64, 1), near, |x, _| r(x).0, |x, _| r(x).1);
    assert_eq!(g([0.1, 0.0]), [0.3, 0.5, 0.7], "under half a pixel: as it was");
    let out = g([6.0, 0.0]);
    assert!((0..3).all(|i| (out[i] - [0.3, 0.5, 0.7][i]).abs() < 1e-4), "a flat colour stays: {out:?}");
}

#[test]
fn a_still_object_in_front_stays_sharp_and_a_moving_one_spreads_over_what_is_behind() {
    let p = plan(Source::Both);
    let near = [8.0, 0.0];
    // Left half a bright, still object 2 m away; right half a dark background 20 m away smearing at 8 pixels.
    let light = |x: usize| if x < 32 { [1.0; 3] } else { [0.0; 3] };
    let still_front = |x: usize| if x < 32 { [0.0, 0.0, 2.0] } else { [8.0, 0.0, 20.0] };
    let at = |x| gather(&p, (x, 0), (64, 1), near, |i, _| light(i), |i, _| still_front(i));
    assert_eq!(at(30), [1.0; 3], "the still object's last pixels are sharp: no halo of the background");
    assert!(at(33)[0] < 0.2, "the smeared background doesn't take the still object's light as its own... much");
    // The same picture, the object smearing and the background still: the object spreads over the background.
    let moving_front = |x: usize| if x < 32 { [8.0, 0.0, 2.0] } else { [0.0, 0.0, 20.0] };
    let spread = gather(&p, (36, 0), (64, 1), near, |i, _| light(i), |i, _| moving_front(i));
    assert!(spread[0] > 0.05, "a smeared object covers the pixels beside it: {spread:?}");
}

#[test]
fn source_names_round_trip() {
    for s in Source::ALL {
        assert_eq!(Source::from_name(s.name()), Some(s));
    }
    assert_eq!(Source::from_name("nonsense"), None);
    assert_eq!(Blur::default().shutter, 0.0, "off by default");
}

#[test]
fn the_tile_a_pixel_reads_stays_within_one_tile_of_its_own_and_in_the_picture() {
    let (w, h) = (100usize, 70usize);
    let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut other = 0;
    for y in 0..h {
        for x in 0..w {
            let (tx, ty) = near_tile((x, y), (w, h));
            let (ox, oy) = (x / TILE, y / TILE);
            assert!(
                tx < tw && ty < th && tx.abs_diff(ox) <= 1 && ty.abs_diff(oy) <= 1,
                "({x}, {y}) reads ({tx}, {ty})"
            );
            other += usize::from((tx, ty) != (ox, oy));
        }
    }
    assert!(other > w * h / 4, "the jitter moves a good share of the pixels to a neighbour's tile: {other}");
}

#[test]
fn the_taps_follow_the_pixels_own_motion_where_it_is_as_long_as_the_tiles() {
    assert_eq!(blend([8.0, 0.0], [1.0, 0.0]), [8.0, 0.0], "a nearly still pixel follows the tile");
    let same = blend([8.0, 0.0], [7.9, 0.5]);
    assert!((same[0] - 7.9).abs() < 0.2 && (same[1] - 0.5).abs() < 0.2, "{same:?}");
    assert_eq!(blend([8.0, 0.0], [-8.0, 0.0]), [8.0, 0.0], "the other way round: the tile's");
}
