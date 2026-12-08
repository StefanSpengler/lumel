//! The shadow cache against fresh maps: over camera paths, sun angles,
//! casters that start and stop, objects added and removed, another scene,
//! shadow settings that change and blend, the cache's size changing,
//! several cameras and any thread count, every zone's map with its layer is
//! the same bits as drawing it afresh, and every lookup is the same as with
//! the cache off.

use super::*;
use crate::mesh::Mesh;
use crate::scene::{Material, MeshId, Object};

/// A still town of boxes (some with lighter shadows, one far too long to
/// keep), boxes that move on some steps only, and spinners that never stop.
fn town(seed: u32) -> Scene {
    let mut scene = Scene::default();
    scene.env.shadow_resolution = 512;
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let ball = scene.add_mesh(Mesh::uv_sphere(0.6, 8, 12));
    let floor = scene.add_mesh(Mesh::grid(400.0, 4));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
    let mut s = seed;
    let mut rand = move |lo: f32, hi: f32| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (hi - lo) * (s >> 8) as f32 / (1 << 24) as f32
    };
    for k in 0..360 {
        let (x, z) = (rand(-90.0, 90.0), rand(-160.0, 20.0));
        let mut o = Object::new(cube, Material::matte(Vec3::ONE)).at(x, rand(0.5, 6.0), z);
        o.scale = Vec3::new(rand(0.5, 4.0), rand(1.0, 12.0), rand(0.5, 4.0));
        o.shadow_opacity = if k % 7 == 0 { 0.5 } else { 1.0 };
        scene.add(o);
    }
    for _ in 0..12 {
        let o = Object::new(ball, Material::matte(Vec3::ONE)).at(rand(-20.0, 20.0), 2.0, rand(-40.0, 0.0));
        scene.add(o.spinning(0.3, 1.0, 0.2));
    }
    let mut wall = Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 1.0, -300.0);
    wall.scale = Vec3::new(6000.0, 2.0, 1.0);
    scene.add(wall);
    scene
}

/// The first of the ten boxes that move on some steps.
const MOVERS: usize = 1;

/// After each build: the step, the scene and models it drew, the camera, a
/// renderer with no history that saw the still casters as the first did
/// before this build, and the renderers.
type Check<'a> = dyn FnMut(u64, &Scene, &[Mat4], &Camera, &SunShadows, &[(SunShadows, usize)]) + 'a;

/// Steps a run: `at(step)` changes the scene and gives the cameras (several:
/// one after another, as panes), then each renderer of `suns` (with its
/// thread count) builds and `check` looks.
fn run(
    mut scene: Scene,
    suns: &mut [(SunShadows, usize)],
    steps: u64,
    mut at: impl FnMut(u64, &mut Scene) -> Vec<Camera>,
    check: &mut Check,
) {
    for step in 0..steps {
        let cameras = at(step, &mut scene);
        scene.env.step = step;
        let time = step as f32 / 60.0;
        let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(time)).collect();
        for camera in &cameras {
            let before = SunShadows::fresh_like(&suns[0].0);
            for (sun, threads) in suns.iter_mut() {
                if cameras.len() > 1 {
                    sun.forget();
                }
                sun.build(&scene, &models, (camera, 16.0 / 9.0), time, *threads);
            }
            check(step, &scene, &models, camera, &before, suns);
        }
    }
}

/// What happens at each step of the long run.
fn story(step: u64, scene: &mut Scene, cube: MeshId) -> Vec<Camera> {
    // The movers move on steps 12-20 and 40-44 and stop where they are.
    for k in 0..10 {
        if (12..=20).contains(&step) || (40..=44).contains(&step) {
            let o = &mut scene.objects[MOVERS + k];
            o.position.x += 0.37 * (k as f32 - 4.5);
            o.position.z -= 0.21;
        }
    }
    match step {
        // Scripts add objects, then take one out of the middle (the rest move up a place).
        25 => {
            for k in 0..5 {
                scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(k as f32 * 3.0, 2.0, -10.0));
            }
        }
        33 => drop(scene.objects.remove(50)),
        // The sun turns; shadow settings change and blend.
        30 => scene.env.sun_dir = Vec3::new(0.2, 0.9, -0.3).normalize(),
        46..=49 => scene.env.shadow_softness = 0.05 + 0.03 * (step - 45) as f32,
        52 => scene.env.shadow_min_caster = [0.0, 2.0, 4.0, 0.0],
        56 => scene.env.shadow_distance = 120.0,
        60 => scene.env.shadow_resolution = 384,
        // Another scene: the same file loaded again (new meshes), a box moved.
        64 => {
            *scene = town(11);
            scene.objects[MOVERS].position.y += 3.0;
        }
        _ => {}
    }
    let s = step as f32;
    let far = if step == 27 { 700.0 } else { 0.0 }; // one jump far away and back
    let mut camera = Camera::new(Vec3::new(s * 0.31 + far, 3.0 + s * 0.02, 4.0 - s * 0.77));
    camera.rotate(s * 0.011, -0.25 + s * 0.002);
    vec![camera]
}

/// Asserts `sun` (after `before` saw the still casters) is the same bits as
/// a fresh map, and its lookups the same as with the cache off; how many
/// of the points looked up are in some shadow.
fn same_as_fresh(
    step: u64,
    scene: &Scene,
    models: &[Mat4],
    camera: &Camera,
    before: &SunShadows,
    sun: &SunShadows,
) -> usize {
    let time = step as f32 / 60.0;
    let mut fresh = SunShadows::fresh_like(before);
    fresh.build(scene, models, (camera, 16.0 / 9.0), time, 3);
    for (zone, (a, b)) in sun.map_bits().iter().zip(&fresh.map_bits()).enumerate() {
        assert!(a == b, "step {step}, zone {zone}: the cache differs from a fresh map");
    }
    let mut off = scene.clone();
    off.env.shadow_cache = 0.0;
    let mut plain = SunShadows::default();
    plain.build(&off, models, (camera, 16.0 / 9.0), time, 3);
    // Points the camera sees (culling against the view changes only lookups it can't see).
    let (n, rays) = (Vec3::new(0.1, 0.9, 0.2).normalize(), camera.ray_basis(16.0 / 9.0));
    let mut shaded = 0;
    for k in 0..900 {
        let (sx, sy) = ((k % 30) as f32 / 14.5 - 1.0, (k / 30) as f32 / 14.5 - 1.0);
        let p = camera.position + rays.dir(sx, sy) * (1.0 + (k % 97) as f32 * 1.6);
        let lit = sun.sample(p, n);
        assert_eq!(lit.to_bits(), plain.sample(p, n).to_bits(), "step {step} at {p:?}");
        shaded += (lit < 1.0) as usize;
    }
    shaded
}

#[test]
fn the_cache_draws_the_same_bits_as_a_fresh_map_at_every_step_and_any_thread_count() {
    let scene = town(11);
    let cube = scene.objects[MOVERS].mesh;
    let mut suns = [(SunShadows::default(), 1), (SunShadows::default(), 7)];
    let (mut still_steps, mut shaded) = (0, 0);
    run(
        scene,
        &mut suns,
        70,
        |step, scene| story(step, scene, cube),
        &mut |step, scene, models, camera, before, suns| {
            assert!(suns[0].0.map_bits() == suns[1].0.map_bits(), "step {step}: 1 and 7 threads differ");
            shaded += same_as_fresh(step, scene, models, camera, before, &suns[0].0);
            still_steps += suns[0].0.cache().still.is_still(MOVERS + 20) as usize;
        },
    );
    assert!(still_steps > 40 && shaded > 3000, "{still_steps} steps with still casters, {shaded} points shaded");
}

#[test]
fn two_cameras_taking_turns_and_the_cache_growing_and_shrinking_draw_fresh_maps() {
    let scene = town(5);
    let mut suns = [(SunShadows::default(), 4)];
    let at = |step: u64, scene: &mut Scene| {
        // 0 MB, then one zone's worth (1 MiB at 512), then all of them.
        scene.env.shadow_cache = [64.0, 1.0, 0.0, 64.0, 2.5][(step / 6) as usize % 5];
        if step % 9 == 4 {
            scene.objects[MOVERS + 3].position.y += 0.5;
        }
        let s = step as f32;
        let a = Camera::new(Vec3::new(s * 0.2, 3.0, -s * 0.5));
        let mut b = Camera::new(Vec3::new(-30.0 + s * 0.1, 8.0, -60.0));
        b.rotate(1.2 + s * 0.02, -0.4);
        vec![a, b]
    };
    run(scene, &mut suns, 40, at, &mut |step, scene, models, camera, before, suns| {
        same_as_fresh(step, scene, models, camera, before, &suns[0].0);
    });
}

#[test]
fn zones_that_keep_their_map_for_later_steps_draw_the_same_bits_with_the_cache() {
    // A kept zone culls only against its map, so on and off draw the same casters.
    let scene = town(9);
    let cube = scene.objects[MOVERS].mesh;
    let mut off = (SunShadows::default(), 2);
    let mut suns = [(SunShadows::default(), 2)];
    let at = |step: u64, scene: &mut Scene| {
        scene.env.shadow_zone_refresh = [1, 2, 3, 4];
        story(step.min(24), scene, cube)
    };
    run(scene, &mut suns, 36, at, &mut |step, scene, models, camera, _, suns| {
        let mut plain = scene.clone();
        plain.env.shadow_cache = 0.0;
        off.0.build(&plain, models, (camera, 16.0 / 9.0), step as f32 / 60.0, off.1);
        let (a, b) = (suns[0].0.map_bits(), off.0.map_bits());
        for zone in 1..4 {
            assert!(a[zone] == b[zone], "step {step}, zone {zone}");
        }
    });
}
