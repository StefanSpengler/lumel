//! The ray traced sun shadow on Direct3D 12 against the CPU tracing the
//! same rays (`gpu12::ray_reference`), and against the shadow maps' mask.
//! Skips quietly without DXR 1.1 or without the dxc-built shader.

#![cfg(windows)]

use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::ray_reference::TracedScene;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

fn open() -> Option<D3d12Renderer> {
    let mut gpu = D3d12Renderer::headless(W, H, settings(), false).ok()?;
    if let Err(e) = gpu.set_ray_traced_shadows(true) {
        // LUMEL_EXPECT_GPU (verify.ps1 on the PC with the card): a missing shader is a failure, not a skip.
        let expected = std::env::var_os("LUMEL_EXPECT_GPU").is_some() && gpu.can_trace();
        assert!(!expected, "LUMEL_EXPECT_GPU is set and the card traces, but: {e}");
        eprintln!("no ray traced shadows here: {e}");
        return None;
    }
    Some(gpu)
}

#[test]
fn objects_that_cast_no_shadow_block_no_ray() {
    let Some(mut gpu) = open() else { return };
    let world = World::Demo;
    let mut scene = world.build(None);
    let (before, _) = mask_of(&mut gpu, &scene, world);
    for o in &mut scene.objects {
        o.casts_shadow = false;
    }
    let (mask, depth) = mask_of(&mut gpu, &scene, world);
    let cpu = TracedScene::new(&scene, TIME).mask(&gpu.last_rays().unwrap(), &depth, W);
    assert!(before.contains(&0), "the demo has shadows");
    assert!(mask.iter().all(|&v| v == 255), "no object casts a shadow, so no pixel is in one");
    assert!(cpu == mask, "the CPU leaves them out too");
}

/// The mask and depth after drawing `scene` from `world`'s camera.
fn mask_of(gpu: &mut D3d12Renderer, scene: &Scene, world: World) -> (Vec<u8>, Vec<f32>) {
    gpu.render(scene, &world.default_camera(), TIME).unwrap();
    let (mask, depth) = gpu.mask_and_depth().unwrap();
    (mask.expect("the lit view used the mask"), depth)
}

#[test]
fn the_card_traces_what_the_cpu_traces() {
    let Some(mut gpu) = open() else { return };
    for world in [World::Demo, World::Stress { objects: 600 }] {
        let scene = world.build(None);
        let (mask, depth) = mask_of(&mut gpu, &scene, world);
        let rays = gpu.last_rays().expect("a pane was traced");
        let cpu = TracedScene::new(&scene, TIME).mask(&rays, &depth, W);
        let differ = mask.iter().zip(&cpu).filter(|(a, b)| a != b).count();
        let shadowed = cpu.iter().filter(|&&v| v == 0).count();
        eprintln!("{}: {differ} of {} pixels differ from the CPU ({shadowed} in shadow)", world.name(), W * H);
        assert!(shadowed > W * H / 50, "{}: the scene has shadows to compare", world.name());
        // Rays that graze an edge can go either way in f32: at most 0.2% of the pixels.
        assert!(differ * 500 <= W * H, "{}: {differ} pixels differ", world.name());
    }
}

#[test]
fn traced_and_mapped_shadows_mostly_agree() {
    let Some(mut traced) = open() else { return };
    let mut mapped = D3d12Renderer::headless(W, H, settings(), false).unwrap();
    for world in [World::Demo, World::Stress { objects: 600 }] {
        let mut scene = world.build(None);
        scene.env.depth_prepass = true; // so the shadow maps fill the mask too
        let (rays, depth) = mask_of(&mut traced, &scene, world);
        let (maps, _) = mask_of(&mut mapped, &scene, world);
        // Only where something was drawn: the shadow maps' pass leaves the sky's mask unwritten.
        let drawn: Vec<usize> = (0..W * H).filter(|&i| depth[i] < 1.0).collect();
        let disagree = drawn.iter().filter(|&&i| (rays[i] >= 128) != (maps[i] >= 128)).count();
        let share = disagree as f64 / drawn.len() as f64;
        eprintln!("{}: traced and mapped shadows disagree on {:.2}% of pixels", world.name(), share * 100.0);
        // Shadow maps soften and shift edges by a texel or so; the shapes must still match.
        assert!(share <= 0.05, "{}: {:.2}%", world.name(), share * 100.0);
        // And the pictures differ only along shadow edges (hard traced, soft mapped):
        // measured 1.6% of the pixels on the demo, 4.1% on the stress world's many small casters.
        // The exact check is against the CPU above; this one only catches a mask gone wrong.
        let (a, b) = (traced.pixels().unwrap(), mapped.pixels().unwrap());
        let d = compare(&a, &b, W, 3);
        eprintln!("{}: the lit pictures differ on {} pixels", world.name(), d.different);
        assert!(d.different * 100 <= 5 * W * H, "{}: {} pixels", world.name(), d.different);
    }
}

#[test]
fn the_first_traced_frame_draws_like_any_later_one() {
    // The first frame builds and compacts the structures, waiting mid-frame while the ring
    // grows around it: everything it draws from must still be alive after that wait.
    let world = World::Stress { objects: 1_500 };
    let scene = world.build(None);
    let Some(mut gpu) = open() else { return };
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    let first = gpu.pixels().unwrap();
    for i in 0..4 {
        gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
    }
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(gpu.pixels().unwrap() == first);
}

#[test]
fn traced_frames_make_the_sun_maps_only_for_see_through_objects() {
    let Some(mut gpu) = open() else { return };
    let world = World::Stress { objects: 600 };
    let mut scene = world.build(None);
    assert!(scene.objects.iter().all(|o| !o.translucent()), "the stress world starts solid");
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(!gpu.has_sun_maps(), "nothing samples them, so they are never made");
    // A see-through object still samples the maps, so they are made for it.
    scene.objects[0].opacity = 0.5;
    assert!(scene.objects[0].translucent());
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(gpu.has_sun_maps());
    // Off again, the late-made maps draw as a renderer's that never traced.
    gpu.set_ray_traced_shadows(false).unwrap();
    let mut plain = D3d12Renderer::headless(W, H, settings(), false).unwrap();
    plain.render(&scene, &world.default_camera(), TIME).unwrap();
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(gpu.pixels().unwrap() == plain.pixels().unwrap());
}

/// A scene file asks for traced shadows with `sun-shadow-rays on`; a card that can't
/// trace draws it with the shadow maps instead, exactly as with the line off.
#[test]
fn a_scene_file_turns_the_traced_shadows_on() {
    let text = |rays: &str| {
        format!(
            "lumel scene 1\nstart 0 3.2 9.5 look 0 1 0\nsun-shadow-rays {rays}\n\nobject ball\n  shape ball\n  \
             at 0 1 0\n  size 2\n  color 0.9 0.2 0.1\n\nobject floor\n  shape box\n  at 0 -0.1 0\n  size 20 0.2 20\n"
        )
    };
    let build = |rays: &str| {
        let (file, problems) = lumel::scene_file::parse(&text(rays));
        assert!(problems.is_empty(), "{problems:?}");
        let scene = file.build(std::path::Path::new("scenes")).unwrap();
        assert_eq!(scene.env.sun_shadow_rays, rays == "on");
        (scene, file.start_camera())
    };
    let picture = |gpu: &mut D3d12Renderer, rays: &str| {
        let (scene, camera) = build(rays);
        gpu.render(&scene, &camera, TIME).unwrap();
        gpu.pixels().unwrap()
    };
    for software in [false, true] {
        let Ok(mut gpu) = D3d12Renderer::headless(W, H, settings(), software) else { continue };
        let off = picture(&mut gpu, "off");
        assert!(gpu.last_rays().is_none(), "off traces nothing");
        let on = picture(&mut gpu, "on");
        if gpu.can_trace_shadows() {
            assert!(gpu.last_rays().is_some(), "{}: the file's line traces", gpu.adapter());
            // Forced on from outside draws the same as the file asking.
            let mut forced = open().expect("the card traces");
            assert!(picture(&mut forced, "off") == on, "the same rays either way");
            assert!(on != off, "traced and mapped edges differ somewhere");
        } else {
            assert!(gpu.last_rays().is_none() && on == off, "{}: no tracing, so the maps draw it", gpu.adapter());
        }
    }
}

/// A refit may move instances, never point one at another structure or switch it off
/// (DXR's rule): an object whose mesh went empty, or whose structure was retired, has
/// the top level built anew, and the traced shadow still matches the CPU's.
#[test]
fn an_instance_losing_its_structure_rebuilds_the_top_level() {
    let Some(mut gpu) = open() else { return };
    let world = World::Demo;
    let a = world.build(None);
    // The same scene with the first shadow caster on a mesh of its own.
    let caster = a.objects.iter().position(|o| o.casts_shadow).expect("the demo casts shadows");
    let with_mesh = |mesh: lumel::mesh::Mesh| {
        let mut s = a.clone();
        let id = s.add_mesh(mesh);
        s.objects[caster].mesh = id;
        s
    };
    let emptied = with_mesh(lumel::mesh::Mesh::default());
    let boxed = with_mesh(lumel::mesh::Mesh::cube(1.0));
    let traced = |gpu: &mut D3d12Renderer, scene: &Scene| {
        let (mask, depth) = mask_of(gpu, scene, world);
        let cpu = TracedScene::new(scene, TIME).mask(&gpu.last_rays().unwrap(), &depth, W);
        let differ = mask.iter().zip(&cpu).filter(|(a, b)| a != b).count();
        assert!(differ * 500 <= W * H, "{differ} pixels differ from the CPU");
        gpu.top_refit_last().expect("traced")
    };
    traced(&mut gpu, &a);
    assert!(traced(&mut gpu, &a), "the same scene again: refit");
    // Same object count, no structure built: the caster's instance goes inactive.
    assert!(!traced(&mut gpu, &emptied), "an instance switched off: built anew");
    assert!(traced(&mut gpu, &emptied));
    traced(&mut gpu, &boxed);
    assert!(traced(&mut gpu, &boxed));
    // Back to fewer meshes: the box's structure is retired, the caster points at its old mesh.
    assert!(!traced(&mut gpu, &a), "a structure retired: built anew");
}

#[test]
fn tracing_grows_nothing_and_turns_off_cleanly() {
    let Some(mut gpu) = open() else { return };
    let world = World::Stress { objects: 1_500 };
    let scene = world.build(None);
    for i in 0..6 {
        gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
    }
    gpu.finish().unwrap();
    let warm = gpu.usage();
    for i in 6..30 {
        gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
    }
    gpu.finish().unwrap();
    assert_eq!(gpu.usage(), warm, "nothing grows while tracing");
    gpu.set_ray_traced_shadows(false).unwrap();
    gpu.render(&scene, &world.default_camera(), TIME).unwrap();
    let mut plain = D3d12Renderer::headless(W, H, settings(), false).unwrap();
    plain.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(gpu.pixels().unwrap() == plain.pixels().unwrap(), "off draws as if it had never been on");
}
