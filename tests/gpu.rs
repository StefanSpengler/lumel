//! The graphics card renderer against the CPU reference: the same scene,
//! camera and settings must give the same picture within a few levels.
//! Runs on the graphics card if the PC has one, and always on WARP
//! (Windows' software rasterizer), so it also runs on PCs without one.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::{compare, Difference};
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Material, Object, Pattern, Scene};
use lumel::texture::{Mip, Texture};
use std::sync::Arc;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;
/// The stress world, small enough for a quick test but with most of it out of view.
const STRESS: World = World::Stress { objects: 1_500 };

fn settings(view: View, boxes: bool) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes }
}

fn cpu_picture(world: World, settings: RenderSettings) -> Vec<u32> {
    let mut r = Renderer::with_settings(W, H, settings);
    r.render(&world.build(None), &world.default_camera(), TIME);
    r.pixels().to_vec()
}

fn gpu_picture(world: World, gpu: &mut GpuRenderer) -> Vec<u32> {
    gpu.render(&world.build(None), &world.default_camera(), TIME).expect("the frame draws");
    gpu.pixels().expect("the pixels read back")
}

fn open(settings: RenderSettings, software: bool) -> GpuRenderer {
    let gpu = GpuRenderer::headless(W, H, settings, GpuOptions { software, debug: false }).expect("a device opens");
    // Without a working graphics card the hardware tests quietly run on WARP;
    // LUMEL_EXPECT_GPU=1 (set by verify.ps1 on a PC with one) makes that a failure.
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    gpu
}

/// How far the card may be from the CPU: the share of pixels off by more
/// than 3 levels, and the average difference. Measured at 320x180: at most
/// 0.02% of pixels (edges the two round differently), and 0.8% with the boxes
/// on (the ends of the box lines). Leaving out the shadows, the smoothing or
/// the boxes changes 4-8% of the pixels, so each of those fails here.
fn allowed(boxes: bool) -> (f64, f64) {
    if boxes {
        (0.015, 1.5)
    } else {
        (0.005, 0.5)
    }
}

fn check(software: bool) {
    // Every view of the demo, with and without boxes; the stress world lit and by object.
    let demo = View::ALL.into_iter().flat_map(|view| [(World::Demo, view, false), (World::Demo, view, true)]);
    let stress = [(STRESS, View::Lit, false), (STRESS, View::Objects, false), (STRESS, View::Shadow, false)];
    for (world, view, boxes) in demo.chain(stress) {
        let s = settings(view, boxes);
        let mut gpu = open(s, software);
        let d: Difference = compare(&cpu_picture(world, s), &gpu_picture(world, &mut gpu), W, 3);
        let share = d.different as f64 / (W * H) as f64;
        let what = format!(
            "{} {} {view:?} boxes={boxes}: {} pixels differ, mean {:.3}",
            gpu.adapter(),
            world.name(),
            d.different,
            d.mean
        );
        let (most, mean) = allowed(boxes);
        assert!(share <= most && d.mean <= mean, "{what}");
    }
}

#[test]
fn every_view_matches_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn every_view_matches_the_cpu_on_warp() {
    check(true);
}

/// A cube whose six faces each show the whole image once, by its UVs.
const UV_CUBE: &str = "v -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\nv -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\n\
    vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
    f 1/1 2/2 3/3 4/4\nf 6/1 5/2 8/3 7/4\nf 5/1 1/2 4/3 8/4\nf 2/1 6/2 7/3 3/4\nf 4/1 3/2 7/3 8/4\nf 5/1 6/2 2/3 1/4\n";

/// A close look at images: a textured box filling much of the view (each
/// texel several pixels wide), a model placed by its UVs, a ball whose image
/// is missing, all spinning, in front of the textured world's distant objects.
fn close_up() -> (Scene, Camera) {
    let mut scene = World::Textured { objects: 400 }.build(None);
    let floor = scene.objects.pop().expect("the floor is last");
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let ball = scene.add_mesh(Mesh::uv_sphere(1.0, 16, 32));
    let model = scene.add_mesh(Mesh::from_obj(UV_CUBE).unwrap().fit(1.0));
    assert!(scene.mesh(model).has_uvs());
    let bricks = Material::matte(Vec3::ONE).textured(0, [1.0, 1.0]);
    scene.add(
        Object::new(cube, bricks).named("near box").at(-0.6, 1.0, 4.0).scaled(1.5, 1.5, 1.5).spinning(0.2, 0.5, 0.0),
    );
    let planks = Material::shiny(Vec3::ONE, 0.3, 30.0).textured(1, [1.0, 1.0]);
    scene.add(
        Object::new(model, planks).named("uv model").at(1.6, 1.2, 3.0).scaled(1.4, 1.4, 1.4).spinning(0.0, 0.7, 0.3),
    );
    let missing = Material { pattern: Pattern::Missing, ..Material::matte(Vec3::ONE) };
    scene.add(
        Object::new(ball, missing).named("missing").at(0.6, 0.6, 5.5).scaled(0.6, 0.6, 0.6).spinning(0.0, 1.0, 0.0),
    );
    scene.objects.push(floor);
    (scene, Camera::new(Vec3::new(0.0, 2.0, 8.5)).looking_at(Vec3::new(0.0, 1.0, 3.0)))
}

/// Textured views: the textured world from its start and from its orbit, and
/// the close-up. Prints the share of pixels that differ by more than 3 levels.
fn check_textured(software: bool) {
    let world = World::Textured { objects: 1_500 };
    let views = [
        ("textured world", world.build(None), world.default_camera()),
        ("textured orbit", world.build(None), world.orbit_camera(3.0)),
        ("close-up", close_up().0, close_up().1),
    ];
    for (name, scene, camera) in views {
        let s = settings(View::Lit, false);
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let mut gpu = open(s, software);
        gpu.render(&scene, &camera, TIME).unwrap();
        let card = gpu.pixels().unwrap();
        // LUMEL_TEXTURED_PICTURES=DIR saves both pictures of each view there, to look at.
        if let Some(dir) = std::env::var_os("LUMEL_TEXTURED_PICTURES") {
            for (who, pixels) in [("cpu", cpu.pixels()), ("gpu", &card[..])] {
                let path = std::path::Path::new(&dir).join(format!("{name}-{who}-{software}.png"));
                lumel::png::save(path.to_str().unwrap(), W, H, pixels).unwrap();
            }
        }
        let d = compare(cpu.pixels(), &card, W, 3);
        let share = d.different as f64 / (W * H) as f64;
        eprintln!("{} {name}: {:.3}% of pixels differ, mean {:.3}", gpu.adapter(), share * 100.0, d.mean);
        let (most, mean) = allowed(false);
        assert!(
            share <= most && d.mean <= mean,
            "{} {name}: {} pixels differ, mean {:.3}",
            gpu.adapter(),
            d.different,
            d.mean
        );
    }
}

/// A one-color image of `w` x `h` with all its levels.
fn flat_image(w: u32, h: u32, rgb: [u8; 3]) -> Arc<Texture> {
    let mut mips = Vec::new();
    let (mut mw, mut mh) = (w, h);
    loop {
        mips.push(Mip { width: mw, height: mh, texels: vec![[rgb[0], rgb[1], rgb[2], 255]; (mw * mh) as usize] });
        if mw == 1 && mh == 1 {
            break;
        }
        (mw, mh) = ((mw / 2).max(1), (mh / 2).max(1));
    }
    Arc::new(Texture { mips })
}

#[test]
fn another_list_of_images_on_the_same_renderer_draws_like_a_fresh_one() {
    // The window keeps its renderer when a scene reloads with changed images.
    let (mut scene, camera) = close_up();
    let mut reused = open(settings(View::Lit, false), false);
    reused.render(&scene, &camera, TIME).unwrap();
    let before = reused.pixels().unwrap();
    scene.textures.reverse();
    scene.textures.push(flat_image(5, 3, [255, 0, 0]));
    reused.render(&scene, &camera, TIME).unwrap();
    let mut fresh = open(settings(View::Lit, false), false);
    fresh.render(&scene, &camera, TIME).unwrap();
    let after = reused.pixels().unwrap();
    assert!(after == fresh.pixels().unwrap(), "the old images stayed on the card");
    assert!(after != before, "the images changed places");
}

#[test]
fn a_new_image_where_a_dropped_one_was_is_still_uploaded() {
    // A live reload drops the old images before making the new ones, so a
    // new image can land at a freed one's address (about 1 reload in 30).
    let (mut scene, camera) = close_up();
    let colors = [[255, 0, 0], [0, 0, 255]];
    let pictures: Vec<Vec<u32>> = colors
        .iter()
        .map(|&rgb| {
            scene.textures = vec![flat_image(4, 4, rgb)];
            let mut fresh = open(settings(View::Lit, false), false);
            fresh.render(&scene, &camera, TIME).unwrap();
            fresh.pixels().unwrap()
        })
        .collect();
    assert!(pictures[0] != pictures[1]);
    let mut gpu = open(settings(View::Lit, false), false);
    for round in 0..300 {
        scene.textures.clear(); // the old list is gone first
        scene.textures = vec![flat_image(4, 4, colors[round % 2])];
        gpu.render(&scene, &camera, TIME).unwrap();
        assert!(gpu.pixels().unwrap() == pictures[round % 2], "reload {round}: the card kept the old image");
    }
}

#[test]
fn two_objects_in_the_same_place_show_the_same_one_on_both() {
    // Equal depths: the first drawn wins, so both renderers must draw in one order.
    for (first, second) in [("texture bricks.png", "color 0 1 0"), ("color 0 1 0", "texture bricks.png")] {
        let text = format!(
            "lumel scene 1\nobject a\n  shape box\n  at 0 1 0\n  {first}\nobject b\n  shape box\n  at 0 1 0\n  {second}\n"
        );
        let (scene_file, problems) = lumel::scene_file::parse(&text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let scene = scene_file.build(std::path::Path::new("scenes")).unwrap();
        let camera = Camera::new(Vec3::new(1.5, 2.5, 4.0)).looking_at(Vec3::new(0.0, 1.0, 0.0));
        let s = settings(View::Lit, false);
        let mut gpu = open(s, false);
        gpu.render(&scene, &camera, TIME).unwrap();
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        let (most, mean) = allowed(false);
        let what = format!("{first} first: {} pixels differ, mean {:.3}", d.different, d.mean);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{what}");
    }
}

#[test]
fn an_image_size_past_the_cards_arrays_draws_as_missing_on_both() {
    // 17 sizes: the 17th has no array, so the near box shows the missing checker on both renderers.
    let (mut scene, camera) = close_up();
    scene.textures = (1..=17).map(|w| flat_image(w, 4, [40, 200, 40])).collect();
    let near = scene.objects.iter().position(|o| &*o.name == "near box").unwrap();
    scene.objects[near].material = scene.objects[near].material.clone().textured(16, [1.0, 1.0]);
    let s = settings(View::Lit, false);
    let mut gpu = open(s, false);
    gpu.render(&scene, &camera, TIME).expect("too many sizes is not an error");
    let mut cpu = Renderer::with_settings(W, H, s);
    cpu.render(&scene, &camera, TIME);
    let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
    let (most, mean) = allowed(false);
    assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{} differ", d.different);
    let mut missing = Renderer::with_settings(W, H, s);
    scene.objects[near].material.pattern = Pattern::Missing;
    missing.render(&scene, &camera, TIME);
    assert!(missing.pixels() == cpu.pixels(), "the CPU draws it as missing");
}

#[test]
fn finish_maps_past_the_cards_arrays_are_left_out_on_both() {
    // The 17th size, leaning and dark, as every map of the near box: left out on both renderers.
    let (mut scene, camera) = close_up();
    scene.textures = (1..=16).map(|w| flat_image(w, 4, [40, 200, 40])).collect();
    scene.textures.push(flat_image(17, 4, [218, 128, 30]));
    let near = scene.objects.iter().position(|o| &*o.name == "near box").unwrap();
    let plain = scene.objects[near].material.clone();
    scene.objects[near].material = plain.clone().with(|f| {
        (f.maps.normal, f.maps.occlusion, f.maps.metal_rough, f.maps.emissive) =
            (Some(16), Some(16), Some(16), Some(16));
        f.emissive = Vec3::ONE;
    });
    let s = settings(View::Lit, false);
    let mut gpu = open(s, false);
    gpu.render(&scene, &camera, TIME).unwrap();
    let mut cpu = Renderer::with_settings(W, H, s);
    cpu.render(&scene, &camera, TIME);
    let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
    let (most, mean) = allowed(false);
    assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{d:?}");
    // The same as without the maps (the emissive color alone glows, as with an unreadable map).
    scene.objects[near].material = plain.with(|f| f.emissive = Vec3::ONE);
    let mut without = Renderer::with_settings(W, H, s);
    without.render(&scene, &camera, TIME);
    assert!(without.pixels() == cpu.pixels(), "the CPU leaves the maps out");
}

/// A spot whose shadow a lighter caster (a see-through textured pane)
/// makes, beside the glass scene.
const SPOT_PANE: &str = "lumel scene 1\nobject lamp\n  at 0 4 0\n  light spot\n  light-shadows on\n  \
    brightness 60\n  range 10\nobject pane\n  shape box\n  at 0 2 0\n  size 2 0.1 2\n  turn 0 30 0\n  \
    texture bricks.png\n  opacity 0.4\nobject floor\n  shape box\n  at 0 -0.25 0\n  size 10 0.5 10\n";

/// See-through objects blended in order over the light, and lighter shadows
/// in the sun's map and a spot's tile: the pictures within the usual
/// tolerance, and the light before the tone map (float16) close. The CPU
/// rounds each blend toward zero as D3D11 says and WARP does; measured on an
/// RTX 3060 Ti the card's blender rounds to nearest, so behind several layers
/// the CPU's light sits below it, at most a step a blend (in "glass close"
/// 17% of channels one step, 3.6% two, 0.5% three, 0.05% four or five).
/// Past that only object edges differ, as on WARP: 0.04% of channels there,
/// on both; at most 0.1% passes.
fn check_see_through(software: bool) {
    /// The most see-through layers a pixel of these views blends.
    const LAYERS: usize = 8;
    let (glass, _) = lumel::scene_file::read("scenes/glass.scene").unwrap();
    let (spot, problems) = lumel::scene_file::parse(SPOT_PANE);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let dir = std::path::Path::new("scenes");
    let close = Camera::new(Vec3::new(-1.0, 3.0, 4.0)).looking_at(Vec3::new(-2.0, 0.5, -1.0));
    let mut top = Camera::new(Vec3::new(3.0, 7.0, 3.0)).looking_at(Vec3::ZERO);
    top.projection = lumel::camera::Projection::Orthographic;
    let views = [
        ("glass", glass.build(dir).unwrap(), glass.start_camera()),
        ("glass close", glass.build(dir).unwrap(), close),
        ("spot pane", spot.build(dir).unwrap(), Camera::new(Vec3::new(4.0, 5.0, 6.0)).looking_at(Vec3::ZERO)),
        ("spot pane above", spot.build(dir).unwrap(), top),
    ];
    for (name, scene, camera) in views {
        let s = settings(View::Lit, false);
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let mut gpu = open(s, software);
        gpu.render(&scene, &camera, TIME).unwrap();
        let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        let share = d.different as f64 / (W * H) as f64;
        let what = format!("{} {name}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
        eprintln!("{what}");
        let (most, mean) = allowed(false);
        assert!(share <= most && d.mean <= mean, "{what}");
        // The light, channel by channel, in float16 steps (all of it is 0 or above).
        let (a, b) = (cpu.light().to_vec(), gpu.light().unwrap());
        // Steps the CPU is below (-) or above (+) the card, -12 or less to 4 or more.
        let mut steps = [0usize; 17];
        for (x, y) in a.iter().zip(&b) {
            for c in 0..3 {
                let (p, q) = ((x >> (16 * c)) as u16 as i32, (y >> (16 * c)) as u16 as i32);
                steps[((p - q).clamp(-12, 4) + 12) as usize] += 1;
            }
        }
        // Rounding alone keeps the CPU at most one step a blend below the card
        // (LAYERS blends at most here) and never far above it.
        let far = (steps[..12 - LAYERS].iter().sum::<usize>() + steps[16]) as f64 / (W * H * 3) as f64;
        eprintln!("{name}: light channels by float16 steps (cpu - card, -12..4) {steps:?}");
        assert!(
            far <= 0.001,
            "{name}: {:.3}% of light channels more than {LAYERS} float16 steps below the card or 4 above",
            far * 100.0
        );
    }
}

#[test]
fn see_through_objects_and_lighter_shadows_match_the_cpu_on_the_graphics_card() {
    check_see_through(false);
}

#[test]
fn see_through_objects_and_lighter_shadows_match_the_cpu_on_warp() {
    check_see_through(true);
}

#[test]
fn textured_views_match_the_cpu_on_the_graphics_card() {
    check_textured(false);
}

#[test]
fn textured_views_match_the_cpu_on_warp() {
    check_textured(true);
}

/// The finish lines: `scenes/materials.scene` from its start (metal and
/// plastic over the whole roughness range, gold, copper, a glowing sign, a
/// point light), close to its brick wall, whose normal map bends the light
/// (projected), and close to a spinning UV cube wearing the same map (its
/// tangents from the UVs).
fn check_materials(software: bool) {
    let (file, problems) = lumel::scene_file::read("scenes/materials.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let dir = std::path::Path::new("scenes");
    let mut scene = file.build(dir).unwrap();
    let normal = scene.objects.iter().find_map(|o| o.material.finish().maps.normal);
    let bricks = scene.objects.iter().find_map(|o| match o.material.pattern {
        Pattern::Texture(t) => Some(t.index),
        _ => None,
    });
    assert!(normal.is_some() && bricks.is_some(), "the brick wall's image and normal map");
    let cube = scene.add_mesh(Mesh::from_obj(UV_CUBE).unwrap().fit(1.0));
    // The bricks' bytes also as its occlusion, metal/rough and emissive maps.
    let mapped = Material::matte(Vec3::new(0.8, 0.5, 0.3)).with(|f| {
        (f.metallic, f.roughness, f.maps.normal) = (1.0, 0.6, normal);
        (f.maps.occlusion, f.maps.metal_rough, f.maps.emissive) = (bricks, bricks, bricks);
        (f.emissive, f.emissive_brightness) = (Vec3::new(1.0, 0.6, 0.2), 0.5);
    });
    scene.add(
        Object::new(cube, mapped).named("uv mapped").at(0.0, 2.0, -2.5).scaled(1.2, 1.2, 1.2).spinning(0.3, 0.7, 0.0),
    );
    let wall = Camera::new(Vec3::new(2.5, 2.2, -2.2)).looking_at(Vec3::new(0.0, 1.8, -4.3));
    let uv = Camera::new(Vec3::new(0.8, 2.6, -0.3)).looking_at(Vec3::new(0.0, 2.0, -2.5));
    for (name, camera) in [("materials", file.start_camera()), ("brick wall", wall), ("uv mapped", uv)] {
        let s = settings(View::Lit, false);
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let mut gpu = open(s, software);
        gpu.render(&scene, &camera, TIME).unwrap();
        let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        let share = d.different as f64 / (W * H) as f64;
        let what = format!("{} {name}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
        eprintln!("{what}");
        let (most, mean) = allowed(false);
        assert!(share <= most && d.mean <= mean, "{what}");
    }
}

#[test]
fn finish_lines_and_maps_match_the_cpu_on_the_graphics_card() {
    check_materials(false);
}

#[test]
fn finish_lines_and_maps_match_the_cpu_on_warp() {
    check_materials(true);
}

#[test]
fn physics_bodies_match_the_cpu_between_steps_and_move_on_the_card() {
    use lumel::control::{Input, Player};
    use lumel::game::{advance, Game};
    let (scene_file, _) = lumel::scene_file::read("scenes/physics.scene").unwrap();
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new("scenes")).unwrap();
    let camera = Camera::new(Vec3::new(-1.0, 3.0, 4.0)).looking_at(Vec3::new(-1.0, 1.5, -3.5));
    let mut player = Player::new(camera, 0.0, false);
    let mut gpu = open(settings(View::Lit, false), false);
    let mut pictures = Vec::new();
    // Falling and rolling, then later; each seen half way between two steps.
    for steps in [12, 30] {
        for _ in 0..steps {
            advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
        }
        let time = player.time() - 0.5 / 60.0;
        let mut cpu = Renderer::with_settings(W, H, settings(View::Lit, false));
        cpu.render(game.scene(), &camera, time);
        // The same renderer each time: what it kept of last frame's places must follow the bodies.
        gpu.render(game.scene(), &camera, time).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "after {steps} steps: {d:?}");
        pictures.push(card);
    }
    assert!(pictures[0] != pictures[1], "they moved");
}

#[test]
fn a_body_turning_in_place_turns_on_the_card() {
    use lumel::control::{Input, Player};
    use lumel::game::{advance, Game};
    // No gravity: the crate stays where it is and only turns (its place on the card must still update).
    let text = "lumel scene 1\nstart 0 1 4 look 0 1 0\ngravity 0 0 0\nobject crate\n  shape box\n  at 0 1 0\n  \
                spin 0 2 0.5\n  body\n";
    let scene_file = lumel::scene_file::parse(text).0;
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let camera = scene_file.start_camera();
    let mut player = Player::new(camera, 0.0, false);
    let mut gpu = open(settings(View::Lit, false), false);
    let mut pictures = Vec::new();
    for _ in 0..2 {
        for _ in 0..20 {
            advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
        }
        let mut cpu = Renderer::with_settings(W, H, settings(View::Lit, false));
        cpu.render(game.scene(), &camera, player.time());
        gpu.render(game.scene(), &camera, player.time()).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{d:?}");
        pictures.push(card);
    }
    assert!(pictures[0] != pictures[1], "it turned");
}

#[test]
fn a_spinner_that_stops_shows_where_it_stopped() {
    // The card turns spinners itself; first drawn at time 0 its row once
    // matched a cube that never spun, so stopping it must still send its row.
    let scene = |spin: f32| {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        let o = Object::new(cube, Material::matte(Vec3::new(0.8, 0.3, 0.2))).at(0.0, 1.0, 0.0).scaled(2.0, 2.0, 2.0);
        s.add(o.spinning(0.0, spin, 0.0));
        s
    };
    let camera = Camera::new(Vec3::new(0.0, 3.0, 7.0)).looking_at(Vec3::ZERO);
    let mut stopped = open(settings(View::Lit, false), false);
    let mut spinning = scene(1.0);
    stopped.render(&spinning, &camera, 0.0).unwrap();
    stopped.render(&spinning, &camera, 1.0).unwrap();
    spinning.objects[0].spin = Vec3::ZERO;
    stopped.render(&spinning, &camera, 2.0).unwrap();
    let mut still = open(settings(View::Lit, false), false);
    still.render(&scene(0.0), &camera, 2.0).unwrap();
    assert!(stopped.pixels().unwrap() == still.pixels().unwrap(), "the stopped cube kept its last turn");
}

#[test]
fn skinned_figures_match_the_cpu_shadows_too_and_bend_on_the_card() {
    use lumel::control::{Input, Player};
    use lumel::game::{advance, Game};
    // anim.scene: a walker with a rod on its hand bone and a breathing idler.
    let (scene_file, _) = lumel::scene_file::read("scenes/anim.scene").unwrap();
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new("scenes")).unwrap();
    let camera = Camera::new(Vec3::new(0.4, 1.5, 4.2)).looking_at(Vec3::new(0.0, 0.95, 0.0));
    let mut player = Player::new(camera, 0.0, false);
    for view in [View::Lit, View::Shadow] {
        // The same renderer each time: the posed vertices must reach the card every step.
        let mut gpu = open(settings(view, false), false);
        let mut pictures = Vec::new();
        // Three frames: the first uploads, the second makes the vertices writable, the third rewrites them.
        for steps in [15, 20, 25] {
            for _ in 0..steps {
                advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
            }
            let mut cpu = Renderer::with_settings(W, H, settings(view, false));
            cpu.render(game.scene(), &camera, player.time());
            gpu.render(game.scene(), &camera, player.time()).unwrap();
            let card = gpu.pixels().unwrap();
            let d = compare(cpu.pixels(), &card, W, 3);
            let (most, mean) = allowed(false);
            assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{view:?} after {steps}: {d:?}");
            pictures.push(card);
        }
        assert!(pictures[0] != pictures[1] && pictures[1] != pictures[2], "{view:?}: the figures moved");
    }
}

#[test]
fn sliding_objects_match_the_cpu_and_move_on_the_card() {
    // Movers going back and forth, spinning too, seen while they move (culling picks their slid places).
    let text = "lumel scene 1\nstart 0 2 7 look 0 1 0\nobject lift\n  shape box\n  at -2 0.5 0\n  mover -2 3 0 1.5\n  \
        spin 0 1 0\nobject runner\n  shape ball\n  at -4 1 -2\n  size 0.6\n  mover 4 1 -2 2\n  color 0.9 0.2 0.1\n\
        object floor\n  shape grid 20 8\n  checker 0.8 0.8 0.8 0.2 0.2 0.2 1\n";
    let scene_file = lumel::scene_file::parse(text).0;
    let scene = scene_file.build(std::path::Path::new(".")).unwrap();
    let camera = scene_file.start_camera();
    let mut pictures = Vec::new();
    for time in [0.4, 1.3] {
        let mut cpu = Renderer::with_settings(W, H, settings(View::Lit, false));
        cpu.render(&scene, &camera, time);
        let mut gpu = open(settings(View::Lit, false), false);
        gpu.render(&scene, &camera, time).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "at {time}: {d:?}");
        pictures.push(card);
    }
    assert!(pictures[0] != pictures[1], "they moved");
}

#[test]
fn a_rolled_camera_matches_the_cpu_and_tilts_the_picture() {
    // Roll goes into the view only (camera::Camera::view and ray_basis): sky, shadows and culling follow it.
    let world = World::Demo;
    let scene = world.build(None);
    let start = world.default_camera();
    let s = settings(View::Lit, false);
    let mut pictures = Vec::new();
    for roll in [0.0, 0.35, -1.2] {
        let camera = Camera { roll, ..start };
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let mut gpu = open(s, false);
        gpu.render(&scene, &camera, TIME).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "roll {roll}: {d:?}");
        pictures.push(cpu.pixels().to_vec());
    }
    assert_eq!(pictures[0], cpu_picture(world, s), "roll 0 is the old picture exactly");
    assert!(pictures[1] != pictures[0] && pictures[2] != pictures[1], "rolling tilts it");
}

#[test]
fn a_new_scene_on_the_same_renderer_draws_like_a_fresh_one() {
    // The window keeps its renderer when a scene reloads: fewer and different meshes.
    let small = "lumel scene 1\nstart 0 2 7 look 0 1 0\nobject floor\n  shape grid 30 20\n\
        object ball\n  shape ball\n  at 1 1 0\n";
    let scene_file = lumel::scene_file::parse(small).0;
    let b = scene_file.build(std::path::Path::new(".")).unwrap();
    let camera = scene_file.start_camera();
    let mut reused = open(settings(View::Lit, false), false);
    gpu_picture(World::Demo, &mut reused);
    reused.render(&b, &camera, TIME).unwrap();
    let mut fresh = open(settings(View::Lit, false), false);
    fresh.render(&b, &camera, TIME).unwrap();
    assert!(reused.pixels().unwrap() == fresh.pixels().unwrap(), "the old scene's meshes stayed on the card");
    // As many meshes as before, one of them different: a smaller floor.
    let scene_file = lumel::scene_file::parse(&small.replace("grid 30 20", "grid 6 20")).0;
    let c = scene_file.build(std::path::Path::new(".")).unwrap();
    reused.render(&c, &camera, TIME).unwrap();
    let mut fresh = open(settings(View::Lit, false), false);
    fresh.render(&c, &camera, TIME).unwrap();
    let (old, new) = (reused.pixels().unwrap(), fresh.pixels().unwrap());
    assert!(old == new, "the old floor stayed on the card");
}

#[test]
fn culling_never_changes_the_picture() {
    // From inside the world, looking out over it, with its edges in view: most
    // objects are culled, and many sit right on the edge of a view.
    for (world, time) in [(STRESS, 3.0), (World::Demo, 7.0)] {
        let scene = world.build(None);
        let camera = world.orbit_camera(time);
        for view in [View::Lit, View::Objects] {
            let mut culled = open(settings(view, false), false);
            culled.render(&scene, &camera, time).unwrap();
            let mut everything = open(settings(view, false), false);
            everything.set_culling(false);
            everything.render(&scene, &camera, time).unwrap();
            let same = culled.pixels().unwrap() == everything.pixels().unwrap();
            assert!(same, "{} {view:?}: culling changed pixels", world.name());
        }
    }
}

/// Counts the heap allocations each thread makes, to prove a frame makes none.
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Counting;

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|a| a.set(a.get() + 1));
            System.alloc(layout)
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout)
        }
    }

    /// Allocations made on this thread so far.
    pub fn allocations() -> usize {
        ALLOCATIONS.with(|a| a.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

#[test]
fn a_frame_allocates_nothing_once_the_scene_has_been_drawn() {
    let textured = World::Textured { objects: 1_500 };
    // Lit as most frames are, with the depth prepass and shadow mask, and writing the motion.
    for (world, view, prepass) in [
        (STRESS, View::Lit, false),
        (textured, View::Lit, false),
        (STRESS, View::Lit, true),
        (STRESS, View::Motion, false),
    ] {
        let mut scene = world.build(None);
        scene.env.depth_prepass = prepass;
        let mut gpu = open(settings(view, false), false);
        gpu.render(&scene, &world.orbit_camera(0.0), 0.0).unwrap();
        let before = counting::allocations();
        // All the way round: what is in view changes completely.
        for i in 1..=60 {
            let time = i as f32 / 2.0;
            gpu.render(&scene, &world.orbit_camera(time), time).unwrap();
        }
        let made = counting::allocations() - before;
        assert_eq!(made, 0, "{} {view:?} prepass {prepass}: allocations in 60 frames", world.name());
    }
}

#[test]
fn a_big_world_culled_on_the_card_regroups_only_when_its_groups_change() {
    use lumel::render::Pane;
    use lumel::scene::Light;
    // A color animated each frame changes a row, not the card's groups, so
    // the frame allocates nothing (listing the groups again would).
    let mut scene = STRESS.build(None);
    let mut gpu = open(settings(View::Lit, false), false);
    gpu.render(&scene, &STRESS.orbit_camera(0.0), 0.0).unwrap();
    let before = counting::allocations();
    for i in 1..=30 {
        let time = i as f32 / 2.0;
        scene.objects[3].material.color = Vec3::new(time / 15.0, 0.5, 0.2);
        gpu.render(&scene, &STRESS.orbit_camera(time), time).unwrap();
    }
    assert_eq!(counting::allocations() - before, 0, "a color changing: allocations in 30 frames");
    // A shadowed spot culls the first pane on the CPU (whose spot frames
    // allocate on their own), the second on the card: no more than one pane.
    let spot = Light::spot(Vec3::new(0.0, 6.0, 0.0), Vec3::new(0.0, -1.0, -0.2));
    scene.lights.push(Light { brightness: 30.0, range: 12.0, cone: [20.0, 30.0], shadows: true, ..spot });
    let panes = |time: f32| [Pane::full(STRESS.orbit_camera(time)), Pane::full(STRESS.orbit_camera(time + 9.0))];
    let made = |count: usize| {
        let mut gpu = open(settings(View::Lit, false), false);
        gpu.render_panes(&scene, &panes(0.0)[..count], 0.0).unwrap();
        let before = counting::allocations();
        for i in 1..=30 {
            let time = i as f32 / 2.0;
            gpu.render_panes(&scene, &panes(time)[..count], time).unwrap();
        }
        counting::allocations() - before
    };
    let (one, two) = (made(1), made(2));
    assert_eq!(two, one, "the pane culled on the card after one culled on the CPU allocates");
}

#[test]
fn the_same_frame_twice_gives_the_same_pixels() {
    let mut gpu = open(settings(View::Lit, true), false);
    let first = gpu_picture(World::Demo, &mut gpu);
    assert!(first == gpu_picture(World::Demo, &mut gpu));
}

#[test]
fn a_resized_renderer_draws_like_a_new_one() {
    let s = settings(View::Lit, false);
    let mut resized = GpuRenderer::headless(64, 36, s, GpuOptions::default()).unwrap();
    gpu_picture(World::Demo, &mut resized);
    resized.resize(W, H).unwrap();
    assert_eq!((resized.width(), resized.height()), (W, H));
    assert!(gpu_picture(World::Demo, &mut resized) == gpu_picture(World::Demo, &mut open(s, false)));
}

#[test]
fn the_debug_layer_reports_nothing() {
    // Without the Windows "Graphics Tools" feature the layer is missing, the
    // device opens without it, and there is simply nothing to report.
    // More frames than the timer keeps in flight, so reused queries are covered too.
    // The stress world too: many objects, most of them culled; boxes only on the demo.
    // And the textured world: its arrays, sampler and sizes bound.
    let options = GpuOptions { software: false, debug: true };
    for (world, boxes) in [(World::Demo, true), (STRESS, false), (World::Textured { objects: 300 }, false)] {
        let mut gpu = GpuRenderer::headless(W, H, settings(View::Lit, boxes), options).unwrap();
        let scene = world.build(None);
        for i in 0..20 {
            let time = i as f32 / 2.0;
            gpu.render(&scene, &world.orbit_camera(time), time).unwrap();
        }
        gpu.finish().unwrap();
        gpu_picture(world, &mut gpu);
        assert_eq!(gpu.debug_messages(), Vec::<String>::new(), "{}", world.name());
    }
}

/// `scenes/showcase.scene` stepped through its day: a morning, a golden
/// evening and the night its script's lamps light. Textures with all their
/// finish maps, metals, glazes, glowing glass, point lights and the moving
/// sun's shadows, together, from its start.
fn check_showcase(software: bool) {
    use lumel::control::{Input, Player};
    use lumel::game::{advance, Game};
    let (file, problems) = lumel::scene_file::read("scenes/showcase.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let mut game = Game::from_scene_file(&file, std::path::Path::new("scenes")).unwrap();
    let camera = file.start_camera();
    let mut player = Player::new(camera, 0.0, false);
    let s = settings(View::Lit, false);
    let mut gpu = open(s, software);
    // Both renderers draw the same frames in turn: bounce light's probes update a slice a frame,
    // so a renderer's light depends on the frames it drew before.
    let mut cpu = Renderer::with_settings(W, H, s);
    let mut pictures = Vec::new();
    for (name, seconds) in [("morning", 3.0), ("evening", 47.0), ("night", 64.0)] {
        while player.time() < seconds {
            advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
        }
        // Jumped there in one go: the frames a game would draw meanwhile, so bounce light
        // follows: a round of every probe at the processor's slice (the card's is larger).
        let slice = lumel::render::PROCESSOR_RAYS / game.scene().env.bounce.rays.max(1) as usize;
        cpu.render(game.scene(), &camera, player.time());
        gpu.render(game.scene(), &camera, player.time()).unwrap();
        for _ in 0..cpu.bounce_probes().div_ceil(slice) {
            cpu.render(game.scene(), &camera, player.time());
            gpu.render(game.scene(), &camera, player.time()).unwrap();
        }
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let what = format!("{} showcase {name}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
        eprintln!("{what}");
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "{what}");
        pictures.push(card);
    }
    assert!(pictures[0] != pictures[1] && pictures[1] != pictures[2], "the day moved");
}

#[test]
fn the_showcase_through_its_day_matches_the_cpu_on_the_graphics_card() {
    check_showcase(false);
}

#[test]
fn the_showcase_through_its_day_matches_the_cpu_on_warp() {
    check_showcase(true);
}
