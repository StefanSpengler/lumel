//! Alpha cutouts on Vulkan against Direct3D 12 (`scenes/cutout.scene`, as
//! `tests/cutout.rs` draws it): the cut leaves, the panel and the fence in
//! the lit pass, after a prepass, in the debug views, in the sun's zones
//! and a spotlight's tile, and in the sun's shadow traced by rays. A missing
//! alpha test shows at once: the cards and the fence would be whole.

use super::pictures::{settings, H, TIME, W};
use super::pictures_screen::{file, pair, same};
use crate::camera::Camera;
use crate::compare::compare;
use crate::math::Vec3;
use crate::render::View;
use crate::scene::{Light, Scene};

/// The cutout scene with its sun's shadow drawn by `prepass`'s way, and a spot's shadow over the bushes.
fn cutout(prepass: bool, spot: bool) -> (Scene, Camera) {
    let (mut scene, camera) = file("cutout");
    scene.env.depth_prepass = prepass;
    if spot {
        let light = Light {
            brightness: 40.0,
            range: 14.0,
            shadows: true,
            ..Light::spot(Vec3::new(1.0, 5.0, 4.0), Vec3::new(-0.2, -1.0, -0.6))
        };
        scene.lights.push(light);
    }
    (scene, camera)
}

#[test]
fn vulkan_draws_cutouts_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let mut bad = Vec::new();
    let cases = [
        ("lit", cutout(false, false), View::Lit),
        ("lit, prepass", cutout(true, false), View::Lit),
        ("lit, a spot's shadow", cutout(false, true), View::Lit),
        ("depth view", cutout(false, false), View::Depth),
        ("shadow view, prepass", cutout(true, false), View::Shadow),
        ("objects view", cutout(false, false), View::Objects),
    ];
    for (name, (scene, camera), view) in cases {
        let Some((mut vk, mut d12)) = pair(settings(view), (W, H)) else { return };
        vk.render(&scene, &camera, TIME).unwrap();
        d12.render(&scene, &camera, TIME).unwrap();
        let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
        bad.extend(same(&format!("cutout {name}"), &a, &b, W).err());
        assert_eq!(vk.debug_messages(), Vec::<String>::new());
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn the_cutouts_open_holes_in_vulkans_picture() {
    let _apart = super::tests::apart(false);
    let Some(mut vk) = super::pictures::open(settings(View::Lit)) else { return };
    let (scene, camera) = cutout(false, false);
    let mut whole = scene.clone();
    for o in &mut whole.objects {
        o.material.finish_mut().cutout = 0.0;
    }
    let mut draw = |scene: &Scene| {
        vk.render(scene, &camera, TIME).unwrap();
        vk.pixels().unwrap()
    };
    let (cut, plain) = (draw(&scene), draw(&whole));
    // The same bar as `tests/cutout.rs` holds the CPU to: the cards, the fence and their shadows.
    let d = compare(&cut, &plain, W, 3);
    assert!(d.different * 10 >= W * H, "only {} pixels differ", d.different);
}

/// The sun's shadow traced through the cutouts' alpha: the same rays on both APIs.
#[test]
fn vulkan_traces_cutout_shadows_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let (mut scene, camera) = cutout(false, false);
    scene.env.sun_shadow_rays = true;
    let Some((mut vk, mut d12)) = pair(settings(View::Lit), (W, H)) else { return };
    if !vk.can_trace_shadows() || !d12.can_trace_shadows() {
        return;
    }
    vk.render(&scene, &camera, TIME).unwrap();
    d12.render(&scene, &camera, TIME).unwrap();
    assert!(vk.traced && d12.traced, "both frames trace the sun");
    let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
    same("traced cutout shadows", &a, &b, W).unwrap();
    // Alpha tested: against the same frame with every cutout whole, the shadows differ a lot.
    let mut whole = scene.clone();
    for o in &mut whole.objects {
        o.material.finish_mut().cutout = 0.0;
    }
    vk.render(&whole, &camera, TIME).unwrap();
    let d = compare(&b, &vk.pixels().unwrap(), W, 3);
    assert!(d.different * 20 >= W * H, "whole cards cast the same shadows: only {} pixels differ", d.different);
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}
