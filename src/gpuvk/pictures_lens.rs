//! Temporal anti-aliasing and depth of field on Vulkan against Direct3D 12,
//! on the demo world with the cameras `tests/taa.rs` and `tests/dof.rs` use:
//! the same frames (still, and turning) and the same lenses (set focus,
//! autofocus, a bladed aperture, an odd size), within `pictures.rs`'s limits.

use super::pictures::{settings, TIME};
use super::pictures_screen::{pair, same};
use crate::camera::Camera;
use crate::compare::compare;
use crate::demo::World;
use crate::render::taa::Method;
use crate::render::View;

fn temporal(turn: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.yaw += turn;
    c.film.antialiasing = Method::Taa;
    c
}

/// A 68 mm lens at f/1.4 focused at 3 m (`tests/dof.rs`).
fn lens(autofocus: bool, blades: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.fov_y = 20f32.to_radians();
    let d = &mut c.film.dof;
    (d.on, d.f_stop, d.focus_distance, d.max_blur) = (true, 1.4, 3.0, 0.05);
    (d.autofocus, d.blades, d.blade_rotation) = (autofocus, blades, 15.0);
    c
}

#[test]
fn vulkan_resolves_temporal_frames_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let scene = World::Demo.build(None);
    let mut bad = Vec::new();
    for (frames, turn) in [(8, 0.0), (10, 0.004)] {
        let Some((mut vk, mut d12)) = pair(settings(View::Lit), (320, 180)) else { return };
        for i in 0..frames {
            let camera = temporal(turn * i as f32);
            vk.render(&scene, &camera, TIME).unwrap();
            d12.render(&scene, &camera, TIME).unwrap();
        }
        assert_eq!(vk.taa_frames(0), frames as u64, "the history blends every frame");
        let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
        bad.extend(same(&format!("{frames} temporal frames turning {turn}"), &a, &b, 320).err());
        assert_eq!(vk.debug_messages(), Vec::<String>::new());
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn the_histories_start_again_after_a_frame_without_and_in_another_scene() {
    let _apart = super::tests::apart(false);
    let scene = World::Demo.build(None);
    let Some(mut vk) = super::pictures::open(settings(View::Lit)) else { return };
    let mut off = temporal(0.0);
    off.film.antialiasing = Method::Fxaa;
    let other = World::Demo.build(None);
    let steps = [(&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&scene, temporal(0.0), 3)]
        .into_iter()
        .chain([(&scene, off, 0), (&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&other, temporal(0.0), 1)]);
    for (k, (world, camera, frames)) in steps.enumerate() {
        vk.render(world, &camera, TIME).unwrap();
        if frames > 0 {
            assert_eq!(vk.taa_frames(0), frames, "step {k}");
        }
    }
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}

#[test]
fn a_temporal_camera_changes_vulkans_picture() {
    let _apart = super::tests::apart(false);
    let scene = World::Demo.build(None);
    let Some(mut taa) = super::pictures::open(settings(View::Lit)) else { return };
    let mut fxaa = super::pictures::open(settings(View::Lit)).expect("opened once already");
    for _ in 0..8 {
        taa.render(&scene, &temporal(0.0), TIME).unwrap();
    }
    fxaa.render(&scene, &World::Demo.default_camera(), TIME).unwrap();
    let d = compare(&taa.pixels().unwrap(), &fxaa.pixels().unwrap(), 320, 3);
    assert!(d.different > 100, "only {} pixels differ", d.different);
}

#[test]
fn vulkan_draws_depth_of_field_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let scene = World::Demo.build(None);
    let mut bad = Vec::new();
    for (camera, (w, h)) in
        [(lens(false, 0.0), (320, 180)), (lens(true, 6.0), (320, 180)), (lens(false, 5.0), (321, 181))]
    {
        let Some((mut vk, mut d12)) = pair(settings(View::Lit), (w, h)) else { return };
        vk.render(&scene, &camera, TIME).unwrap();
        d12.render(&scene, &camera, TIME).unwrap();
        let d = camera.film.dof;
        let name = format!("{w}x{h} autofocus {} blades {}", d.autofocus, d.blades);
        let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
        bad.extend(same(&name, &a, &b, w).err());
        assert_eq!(vk.debug_messages(), Vec::<String>::new());
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn depth_of_field_blurs_vulkans_picture_and_the_card_trait_says_it_draws_it() {
    let _apart = super::tests::apart(false);
    let scene = World::Demo.build(None);
    let Some(mut vk) = super::pictures::open(settings(View::Lit)) else { return };
    let panes = [crate::render::Pane::full(lens(false, 0.0))];
    assert_eq!(crate::gpu12::depth_of_field_warning(&vk, &panes), None, "Vulkan draws it");
    vk.render(&scene, &lens(false, 0.0), TIME).unwrap();
    let blurred = vk.pixels().unwrap();
    let mut sharp = lens(false, 0.0);
    sharp.film.dof.on = false;
    vk.render(&scene, &sharp, TIME).unwrap();
    let d = compare(&blurred, &vk.pixels().unwrap(), 320, 3);
    assert!(d.different > 1000, "only {} pixels differ", d.different);
}

/// Two temporal panes, then one: the pane that is gone gives its two history targets back, on
/// both APIs (`taa.rs` trims them as the pane count shrinks).
#[test]
fn the_histories_of_panes_that_are_gone_are_released() {
    use crate::camera::Viewport;
    use crate::render::Pane;
    let _apart = super::tests::apart(true);
    let scene = World::Demo.build(None);
    let Some((mut vk, mut d12)) = pair(settings(View::Lit), (320, 180)) else { return };
    let half = |x| Viewport { x, y: 0.0, width: 0.5, height: 1.0 };
    let two = [
        Pane { viewport: half(0.0), ..Pane::full(temporal(0.0)) },
        Pane { viewport: half(0.5), ..Pane::full(temporal(0.1)) },
    ];
    let one = [Pane::full(temporal(0.0))];
    for _ in 0..3 {
        vk.render_panes(&scene, &two, TIME).unwrap();
        d12.render_panes(&scene, &two, TIME).unwrap();
    }
    vk.finish().unwrap();
    d12.finish().unwrap();
    assert_eq!(vk.taa_frames(1), 3, "the second pane has a history");
    let (vk_two, d12_two) = (vk.usage().resources, d12.usage().resources);
    for _ in 0..3 {
        vk.render_panes(&scene, &one, TIME).unwrap();
        d12.render_panes(&scene, &one, TIME).unwrap();
    }
    vk.finish().unwrap();
    d12.finish().unwrap();
    assert_eq!(vk.usage().resources, vk_two - 2, "Vulkan keeps the gone pane's two history targets");
    assert_eq!(d12.usage().resources, d12_two - 2, "Direct3D 12 keeps the gone pane's two history targets");
    assert_eq!(vk.taa_frames(1), 0, "the gone pane's history is gone too");
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}
