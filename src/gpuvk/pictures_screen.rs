//! Pictures of what Vulkan took over from Direct3D 12 after the first
//! passes: ambient occlusion and contact shadows, alpha cutouts, temporal
//! anti-aliasing and depth of field. Each is drawn by both on the same scene,
//! camera and settings, and must match within the limits `pictures.rs` holds
//! the first passes to (3 levels, a few pixels, a tiny mean). Skips where
//! Vulkan or Direct3D 12 can't open.

use super::pictures::{open, open_sized, settings, H, MOST_MEAN, TIME, W};
use super::VulkanRenderer;
use crate::camera::Camera;
use crate::compare::compare;
use crate::demo::World;
use crate::gpu12::{Card, D3d12Renderer};
use crate::render::{PassTimes, RenderSettings, View};
use crate::scene::{Ao, Contact, Scene};

/// A scene file built, and its start camera.
pub fn file(name: &str) -> (Scene, Camera) {
    let (file, problems) = crate::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
    assert!(problems.is_empty(), "{name}: {problems:?}");
    let mut scene = file.build(std::path::Path::new("scenes")).unwrap();
    // The tests turn occlusion on themselves (`on`), from a scene without it.
    (scene.env.ao.on, scene.env.contact.on) = (false, false);
    (scene, file.start_camera())
}

/// Both renderers at `w` x `h`, or `None` where either can't open.
pub fn pair(s: RenderSettings, (w, h): (usize, usize)) -> Option<(VulkanRenderer, D3d12Renderer)> {
    let vk = open_sized(s, (w, h))?;
    let mut d12 = D3d12Renderer::headless(w, h, s, false).ok()?;
    d12.set_bounce_on_processor(true); // as `open_sized` does for Vulkan
    Some((vk, d12))
}

/// Holds `vk`'s picture to `d12`'s: an error naming `what` when they differ more than the limits.
pub fn same(what: &str, d12: &[u32], vk: &[u32], width: usize) -> Result<(), String> {
    let d = compare(d12, vk, width, 3);
    eprintln!(
        "{what}: {} pixels differ from Direct3D 12 by more than 3, max {}, mean {:.4}",
        d.different, d.max, d.mean
    );
    match d.different > d12.len() / 2000 || d.mean > MOST_MEAN {
        true => Err(format!("{what}: {} pixels, mean {:.4}", d.different, d.mean)),
        false => Ok(()),
    }
}

/// One frame of `scene` from `camera` on both, compared.
fn frame(what: &str, scene: &Scene, camera: &Camera, view: View) -> Result<(), String> {
    let _apart = super::tests::apart(true);
    let Some((mut vk, mut d12)) = pair(settings(view), (W, H)) else { return Ok(()) };
    vk.render(scene, camera, TIME).unwrap();
    d12.render(scene, camera, TIME).unwrap();
    let result = same(what, &d12.pixels().unwrap(), &vk.pixels().unwrap(), W);
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
    result
}

pub fn on(mut scene: Scene, ao: bool, contact: bool) -> Scene {
    scene.env.ao = Ao { on: ao, ..Ao::default() };
    scene.env.contact = Contact { on: contact, ..Contact::default() };
    scene
}

#[test]
fn vulkan_draws_ambient_occlusion_and_contact_shadows_as_direct3d_12() {
    let demo = World::Demo.build(None);
    let cam = World::Demo.default_camera();
    let mut cases: Vec<(String, Scene, Camera, &[View])> = vec![
        ("demo ao".into(), on(demo.clone(), true, false), cam, &[View::Lit, View::Ao]),
        ("demo contact".into(), on(demo.clone(), false, true), cam, &[View::Lit, View::Contact]),
        ("demo both".into(), on(demo, true, true), cam, &[View::Lit]),
    ];
    for name in ["showcase", "materials"] {
        let (scene, camera) = file(name);
        cases.push((name.into(), on(scene, true, true), camera, &[View::Lit, View::Ao, View::Contact]));
    }
    let mut bad = Vec::new();
    for (name, scene, camera, views) in cases {
        for &view in views {
            bad.extend(frame(&format!("{name} {view:?}"), &scene, &camera, view).err());
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn occlusion_and_contact_shadows_change_vulkans_picture_and_only_when_on() {
    let _apart = super::tests::apart(false);
    let (scene, camera) = file("showcase");
    let Some(mut vk) = open(settings(View::Lit)) else { return };
    let mut draw = |scene: &Scene| {
        vk.render(scene, &camera, TIME).unwrap();
        vk.pixels().unwrap()
    };
    let plain = draw(&scene);
    let mut zero = on(scene.clone(), true, true);
    zero.env.ao.intensity = 0.0;
    zero.env.contact.intensity = 0.0;
    // Intensity 0 draws the passes' own result of 1 everywhere: the picture doesn't move.
    assert_eq!(compare(&plain, &draw(&zero), W, 0).different, 0, "intensity 0");
    let both = draw(&on(scene, true, true));
    assert!(compare(&plain, &both, W, 3).different > W * H / 100, "they must darken somewhere");
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}

/// Prints what each feature costs on the card on both APIs: the average pass times with it on
/// and off (`cargo test --release card_times -- --ignored --nocapture`).
#[test]
#[ignore = "prints card times, judges nothing"]
fn card_times_of_what_vulkan_took_over() {
    let _apart = super::tests::apart(true);
    let (showcase, cam) = file("showcase");
    let mut cases: Vec<(&str, Scene, Camera, Scene, Camera)> = Vec::new();
    cases.push(("ao and contact", on(showcase.clone(), true, true), cam, showcase, cam));
    let (cut, cut_cam) = file("cutout");
    let mut whole = cut.clone();
    for o in &mut whole.objects {
        o.material.finish_mut().cutout = 0.0;
    }
    cases.push(("cutouts", cut, cut_cam, whole, cut_cam));
    let demo = World::Demo.build(None);
    let plain = World::Demo.default_camera();
    let mut taa = plain;
    taa.film.antialiasing = crate::render::taa::Method::Taa;
    cases.push(("temporal", demo.clone(), taa, demo.clone(), plain));
    let mut lens = plain;
    lens.fov_y = 20f32.to_radians();
    let d = &mut lens.film.dof;
    (d.on, d.f_stop, d.focus_distance, d.max_blur) = (true, 1.4, 3.0, 0.05);
    let mut sharp = lens;
    sharp.film.dof.on = false;
    cases.push(("depth of field", demo.clone(), lens, demo.clone(), sharp));
    cases.push(("fog", super::pictures_fog::foggy_demo(), plain, demo, plain));
    let (bounce, bounce_cam) = file("showcase");
    let mut dark = bounce.clone();
    dark.env.bounce.on = false;
    cases.push(("bounce light", bounce, bounce_cam, dark, bounce_cam));
    for (name, scene, camera, base_scene, base_camera) in cases {
        let Some((mut vk, mut d12)) = pair(settings(View::Lit), (W, H)) else { return };
        // The probes traced by each card's ray queries, not the processor.
        vk.set_bounce_on_processor(false);
        d12.set_bounce_on_processor(false);
        for (what, scene, camera) in [("off", &base_scene, &base_camera), ("on", &scene, &camera)] {
            let (v, d) = (times(&mut vk, scene, camera, 200), times(&mut d12, scene, camera, 200));
            let total = |t: PassTimes| t.shadow + t.geometry + t.pixels + t.post;
            eprintln!(
                "{name} {what}: Vulkan {:.3} ms (shadow {:.3}, geometry {:.3}, scene {:.3}, post {:.3}); \
                 Direct3D 12 {:.3} ms (shadow {:.3}, geometry {:.3}, scene {:.3}, post {:.3})",
                total(v),
                v.shadow,
                v.geometry,
                v.pixels,
                v.post,
                total(d),
                d.shadow,
                d.geometry,
                d.pixels,
                d.post
            );
        }
    }
}

/// Averages of `frames` frames on a card whose first frames warmed it up.
fn times(card: &mut impl Card, scene: &Scene, camera: &Camera, frames: usize) -> PassTimes {
    let panes = [crate::render::Pane::full(*camera)];
    for _ in 0..8 {
        card.render_panes(scene, &panes, TIME).unwrap();
    }
    card.finish().unwrap();
    card.take_average_times();
    for _ in 0..frames {
        card.render_panes(scene, &panes, TIME).unwrap();
        card.finish().unwrap();
    }
    card.take_average_times().unwrap_or_default()
}
