//! Whole-frame tests: render the demo world and check what comes out.

use lumel::camera::Camera;
use lumel::demo;
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Material, Object, Scene};

#[test]
fn triangles_sharing_an_edge_leave_no_holes() {
    // A tiled floor seen from 80 angles. The camera looks down at the floor,
    // so every pixel in the bottom half of the image must be covered.
    let mut scene = Scene::default();
    let floor = scene.add_mesh(Mesh::grid(120.0, 48));
    scene.add(Object::new(floor, Material::matte(Vec3::splat(0.5))).no_shadow());
    let settings = RenderSettings { shadows: false, antialias: false, threads: 4, ..RenderSettings::default() };
    let (w, h) = (640, 360);
    let mut renderer = Renderer::with_settings(w, h, settings);
    let mut holes = 0;
    for i in 0..80 {
        let angle = i as f32 * 0.37;
        let eye = Vec3::new(angle.sin() * 3.0, 1.0 + (i % 5) as f32 * 0.35, angle.cos() * 3.0);
        let camera = Camera::new(eye).looking_at(Vec3::new(angle.cos() * 2.0, 0.0, -angle.sin() * 2.0));
        renderer.render(&scene, &camera, 0.0);
        holes += renderer.depth()[w * h / 2..].iter().filter(|d| d.is_infinite()).count();
    }
    assert_eq!(holes, 0, "pixels on shared edges were drawn by neither triangle");
}

const W: usize = 192;
const H: usize = 108;

fn render(settings: RenderSettings) -> Renderer {
    let mut r = Renderer::with_settings(W, H, settings);
    r.render(&demo::build_scene(None), &demo::default_camera(), 1.0);
    r
}

fn all_on(threads: usize) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads, ..RenderSettings::default() }
}

fn channels(p: u32) -> (u32, u32, u32) {
    ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff)
}

fn total_brightness(pixels: &[u32]) -> u64 {
    pixels.iter().map(|&p| channels(p)).map(|(r, g, b)| (r + g + b) as u64).sum()
}

#[test]
fn same_picture_for_any_thread_count() {
    let one = render(all_on(1));
    for threads in [2, 3, 8] {
        assert!(one.pixels() == render(all_on(threads)).pixels(), "{threads} threads differ from 1");
    }
}

#[test]
fn demo_frame_has_sky_on_top_ground_below_and_the_red_sphere_in_the_middle() {
    let r = render(all_on(4));
    assert!(r.depth()[..W].iter().all(|d| d.is_infinite()), "top row is sky");
    assert!(r.depth()[(H - 1) * W..].iter().all(|d| d.is_finite()), "bottom row is ground");
    let (red, green, blue) = channels(r.pixels()[(H / 2) * W + W / 2]);
    assert!(red > green + 40 && red > blue + 40, "centre is the red sphere, got {red},{green},{blue}");
    let sky_top = channels(r.pixels()[W / 2]);
    assert!(sky_top.2 > sky_top.0, "sky is blue at the top, got {sky_top:?}");
}

#[test]
fn debug_views_are_exact_and_the_same_for_any_thread_count() {
    for view in View::ALL.into_iter().filter(|&v| v != View::Lit) {
        let one = render(RenderSettings { view, ..all_on(1) });
        assert!(one.pixels() == render(RenderSettings { view, ..all_on(5) }).pixels(), "{view:?}");
        assert!(one.pixels()[..W].iter().all(|&p| p == 0), "{view:?}: nothing drawn = black");
    }
    let objects = render(RenderSettings { view: View::Objects, ..all_on(4) });
    let mut colors: Vec<u32> = objects.pixels().to_vec();
    colors.sort_unstable();
    colors.dedup();
    // Black plus one flat color per visible object, never anti-aliased blends.
    assert!((6..=26).contains(&colors.len()), "{} colors", colors.len());
}

#[test]
fn boxes_overlay_draws_on_top_of_the_picture() {
    let plain = render(all_on(4));
    let boxed = render(RenderSettings { boxes: true, ..all_on(4) });
    let changed = plain.pixels().iter().zip(boxed.pixels()).filter(|(a, b)| a != b).count();
    assert!(changed > 500, "{changed} pixels changed");
    assert!(plain.depth() == boxed.depth(), "the overlay does not touch depth");
}

#[test]
fn shadows_darken_the_picture() {
    let lit = total_brightness(render(RenderSettings { shadows: false, ..all_on(4) }).pixels());
    let shadowed = total_brightness(render(all_on(4)).pixels());
    assert!(shadowed < lit, "{shadowed} should be below {lit}");
}

#[test]
fn antialiasing_only_touches_edges() {
    let sharp = render(RenderSettings { antialias: false, ..all_on(4) });
    let smooth = render(all_on(4));
    let (a, b) = (sharp.pixels(), smooth.pixels());
    let changed = a.iter().zip(b).filter(|(a, b)| a != b).count();
    assert!(changed > 0, "some edge pixels are smoothed");
    // The demo at this size is mostly far checkerboard, all edges: 5321
    // pixels (26%) with the Neutral curve and bloom, 4661 before them.
    assert!(changed < W * H * 3 / 10, "most pixels stay the same, {changed} changed");
    // An edge: the pixel and its four diagonal neighbours differ by at least
    // 1/32 in brightness (FXAA's smallest edge). No pixel off one changes.
    let luma = |p: u32| {
        let (r, g, b) = channels(p);
        (r as f32 * 0.299 + g as f32 * 0.587 + b as f32 * 0.114) / 255.0
    };
    let at =
        |x: isize, y: isize| luma(a[y.clamp(0, H as isize - 1) as usize * W + x.clamp(0, W as isize - 1) as usize]);
    for (i, _) in a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b) {
        let (x, y) = ((i % W) as isize, (i / W) as isize);
        let near = [at(x, y), at(x - 1, y - 1), at(x + 1, y - 1), at(x - 1, y + 1), at(x + 1, y + 1)];
        let range = near.iter().fold(f32::MIN, |m, &v| m.max(v)) - near.iter().fold(f32::MAX, |m, &v| m.min(v));
        assert!(range >= 1.0 / 32.0 * 0.999, "({x}, {y}) changed off an edge (brightness range {range})");
    }
}

#[test]
fn every_pixel_is_written_each_frame() {
    // A second frame from a different view must not keep pixels from the first.
    let scene = demo::build_scene(None);
    let mut reused = Renderer::with_settings(W, H, all_on(4));
    reused.render(&scene, &demo::default_camera(), 1.0);
    let other_view =
        lumel::camera::Camera::new(lumel::math::Vec3::new(5.0, 8.0, -12.0)).looking_at(lumel::math::Vec3::ZERO);
    reused.render(&scene, &other_view, 2.0);
    let mut fresh = Renderer::with_settings(W, H, all_on(4));
    fresh.render(&scene, &other_view, 2.0);
    assert!(reused.pixels() == fresh.pixels());
}
