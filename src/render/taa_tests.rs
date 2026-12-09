//! Tests of temporal anti-aliasing (`taa`): the jitter, the plan, and whole
//! frames on the CPU renderer.

use super::taa::*;
use super::{RenderSettings, Renderer};
use crate::camera::Camera;
use crate::math::{Vec3, Vec4};

fn temporal(camera: Camera) -> Camera {
    let mut c = camera;
    c.film.antialiasing = Method::Taa;
    c
}

fn renderer(w: usize, h: usize, threads: usize) -> Renderer {
    Renderer::with_settings(w, h, RenderSettings { threads, ..RenderSettings::default() })
}

/// The demo through `camera` after `frames` frames at the same time.
fn frames(camera: &Camera, (w, h): (usize, usize), frames: usize, threads: usize) -> Vec<u32> {
    let scene = crate::demo::build_scene(None);
    let mut r = renderer(w, h, threads);
    for _ in 0..frames {
        r.render(&scene, camera, 1.0);
    }
    r.pixels().to_vec()
}

#[test]
fn a_history_starts_again_after_a_frame_without_it_and_in_another_scene() {
    let scene = crate::demo::build_scene(None);
    let camera = temporal(crate::demo::default_camera());
    let mut r = renderer(64, 36, 2);
    let kept = |r: &Renderer| r.taa_history(0).map(History::frames);
    for _ in 0..5 {
        r.render(&scene, &camera, 1.0);
    }
    assert_eq!(kept(&r), Some(5));
    // A frame with anti-aliasing off, then on again from the same place: the old picture is no use.
    let mut off = camera;
    off.film.antialiasing = Method::Fxaa;
    r.render(&scene, &off, 1.0);
    r.render(&scene, &camera, 1.0);
    assert_eq!(kept(&r), Some(1), "after a frame without it");
    r.render(&scene, &camera, 1.0);
    assert_eq!(kept(&r), Some(2));
    // The same view of another scene (built again: new meshes).
    r.render(&crate::demo::build_scene(None), &camera, 1.0);
    assert_eq!(kept(&r), Some(1), "in another scene");
}

#[test]
fn the_jitter_is_a_fixed_cycle_inside_the_pixel_that_averages_to_its_middle() {
    let first: Vec<[f32; 2]> = (0..CYCLE).map(jitter).collect();
    assert_eq!(first, (CYCLE..2 * CYCLE).map(jitter).collect::<Vec<_>>(), "repeats every cycle");
    assert_eq!(jitter(0), [0.0, 1.0 / 3.0 - 0.5], "Halton (2, 3) from its first point");
    for j in &first {
        assert!(j.iter().all(|v| (-0.5..0.5).contains(v)), "{j:?}");
    }
    let mean = first.iter().fold([0.0; 2], |a, j| [a[0] + j[0] / 8.0, a[1] + j[1] / 8.0]);
    assert!(mean[0].abs() < 0.07 && mean[1].abs() < 0.07, "{mean:?}");
}

#[test]
fn a_jittered_camera_moves_the_picture_by_the_jitter_in_pixels() {
    let (w, h) = (200usize, 100usize);
    let camera = Camera::new(Vec3::new(1.0, 2.0, 5.0)).looking_at(Vec3::ZERO);
    let moved = jittered(&camera, [0.25, -0.375], (w, h));
    let screen = |c: &Camera, p: Vec3| {
        let v = (c.projection(2.0) * c.view()).transform(Vec4::point(p));
        [(v.x / v.w + 1.0) * 0.5 * w as f32, (1.0 - v.y / v.w) * 0.5 * h as f32]
    };
    for p in [Vec3::ZERO, Vec3::new(-1.0, 0.5, 1.0)] {
        let (a, b) = (screen(&camera, p), screen(&moved, p));
        assert!((b[0] - a[0] - 0.25).abs() < 1e-3 && (b[1] - a[1] + 0.375).abs() < 1e-3, "{a:?} {b:?}");
    }
}

#[test]
fn the_weights_sum_to_one_and_favour_the_sample_nearest_the_middle() {
    for n in 0..CYCLE {
        let w = weights(jitter(n));
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        let best = (0..9).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap();
        let j = jitter(n);
        // The sample whose jittered place is nearest the pixel's middle.
        let d = |k: usize| ((k % 3) as f32 - 1.0 - j[0]).powi(2) + ((k / 3) as f32 - 1.0 - j[1]).powi(2);
        assert_eq!(best, (0..9).min_by(|&a, &b| d(a).total_cmp(&d(b))).unwrap());
    }
}

#[test]
fn the_plan_starts_fresh_holds_still_in_place_and_resets_on_a_cut() {
    let camera = temporal(Camera::new(Vec3::new(0.0, 1.0, 5.0)));
    let mut h = History::default();
    let p = h.plan(&camera, (64, 32));
    assert_eq!((p.alpha, p.reproject), (1.0, None), "the first frame is the picture as drawn");
    h.advance();
    let p = h.plan(&camera, (64, 32));
    assert_eq!((p.alpha, p.reproject), (0.5, None), "still: an exact average, read in place");
    h.advance();
    let turned = Camera { yaw: 0.05, ..camera };
    let p = h.plan(&turned, (64, 32));
    assert!(p.reproject.is_some() && (p.alpha - 1.0 / 3.0).abs() < 1e-6);
    // The reprojection takes a point's place now to its place the frame before.
    let m = p.reproject.unwrap();
    let point = Vec3::new(0.3, 0.8, -2.0);
    let clip = |c: &Camera| (c.projection(2.0) * c.view()).transform(Vec4::point(point));
    let (now, was) = (clip(&turned), clip(&camera));
    let back = m.transform(Vec4::new(now.x / now.w, now.y / now.w, now.z / now.w, 1.0));
    assert!((back.x / back.w - was.x / was.w).abs() < 1e-4 && (back.y / back.w - was.y / was.w).abs() < 1e-4);
    h.advance();
    let cut = Camera { position: Vec3::new(0.0, 1.0, 9.0), ..turned };
    assert_eq!(h.plan(&cut, (64, 32)).alpha, 1.0, "moved 4 m in a frame: a cut");
    assert_eq!(h.plan(&cut, (64, 40)).alpha, 1.0, "a new size: fresh again");
}

#[test]
fn settled_edges_come_closer_to_a_supersampled_picture_than_one_frame() {
    let camera = crate::demo::default_camera();
    let (w, h) = (96, 54);
    // Reference: four times the pixels each way, averaged down (no anti-aliasing).
    let mut big = renderer(w * 4, h * 4, 3);
    big.settings.antialias = false;
    big.render(&crate::demo::build_scene(None), &camera, 1.0);
    let reference: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let mut s = [0.0; 3];
            for k in 0..16 {
                let p = big.pixels()[(y * 4 + k / 4) * w * 4 + x * 4 + k % 4];
                for (c, sh) in s.iter_mut().zip([16, 8, 0]) {
                    *c += ((p >> sh) & 255) as f32 / 16.0;
                }
            }
            s
        })
        .collect();
    let error = |pixels: &[u32]| -> f32 {
        let diff =
            |(p, r): (&u32, &[f32; 3])| (0..3).map(|c| (((p >> (16 - 8 * c)) & 255) as f32 - r[c]).abs()).sum::<f32>();
        pixels.iter().zip(&reference).map(diff).sum::<f32>() / (w * h) as f32
    };
    let mut plain = renderer(w, h, 3);
    plain.settings.antialias = false;
    plain.render(&crate::demo::build_scene(None), &camera, 1.0);
    let settled = frames(&temporal(camera), (w, h), CYCLE as usize, 3);
    let (none, taa) = (error(plain.pixels()), error(&settled));
    assert!(taa < none * 0.8, "temporal {taa} against none {none}");
}

#[test]
fn the_same_frames_give_the_same_pixels_on_any_thread_count() {
    let camera = temporal(crate::demo::default_camera());
    let a = frames(&camera, (64, 36), 5, 1);
    assert_eq!(a, frames(&camera, (64, 36), 5, 4));
    assert_ne!(a, frames(&crate::demo::default_camera(), (64, 36), 5, 1), "it changes the picture");
}

#[test]
fn a_moving_camera_follows_the_picture_without_smearing_it() {
    let scene = crate::demo::build_scene(None);
    let camera = crate::demo::default_camera();
    let (w, h) = (96, 54);
    let mut r = renderer(w, h, 3);
    for i in 0..12 {
        r.render(&scene, &temporal(Camera { yaw: camera.yaw + i as f32 * 0.01, ..camera }), 1.0);
    }
    let end = Camera { yaw: camera.yaw + 0.11, ..camera };
    let mut still = renderer(w, h, 3);
    for _ in 0..CYCLE {
        still.render(&scene, &temporal(end), 1.0);
    }
    let differ = r.pixels().iter().zip(still.pixels()).filter(|(a, b)| {
        (0..3).any(|c| (((**a >> (8 * c)) & 255) as i32 - ((**b >> (8 * c)) & 255) as i32).abs() > 24)
    });
    assert!(differ.count() < w * h / 50, "the turning camera's picture is the still one's");
}
