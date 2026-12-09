use super::*;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, Object};

/// A green floor (20 m wide, its top at y 0) under a high sun, bounce light on in a 4 m box above it.
fn floor_scene() -> Scene {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let green = Material::matte(Vec3::new(0.1, 0.6, 0.1));
    scene.add(Object::new(cube, green).at(0.0, -0.5, 0.0).scaled(20.0, 1.0, 20.0));
    scene.env.sun_dir = Vec3::new(0.2, 1.0, 0.1).normalize();
    scene.env.bounce = Bounce {
        on: true,
        center: Vec3::new(0.0, 2.0, 0.0),
        size: Vec3::splat(4.0),
        rays: 64,
        update: 10,
        ..Bounce::default()
    };
    scene
}

fn updated(scene: &Scene, threads: usize) -> Probes {
    let mut probes = Probes::default();
    let sky = SkyLight::of(&scene.env);
    probes.update(scene, &sky, 0.0, threads);
    probes
}

/// Times the cottage's tracing parts (`cargo test --release cottage_speed -- --ignored --nocapture`).
#[test]
#[ignore]
fn cottage_speed() {
    let (file, _) = crate::scene_file::read("scenes/cottage.scene").unwrap();
    let scene = file.build(std::path::Path::new("scenes")).unwrap();
    let clock = std::time::Instant::now();
    let mut w = world::World::default();
    w.update(&scene, 1.0, 16);
    println!("world {:.1} ms", clock.elapsed().as_secs_f64() * 1e3);
    let dirs = trace::directions(4096);
    let at = crate::math::Vec3::new(1.0, 1.5, 5.0);
    let clock = std::time::Instant::now();
    let mut hits = 0;
    for _ in 0..25 {
        for &d in &dirs {
            hits += w.nearest(at, d, 10_000.0).is_some() as usize;
        }
    }
    let s = clock.elapsed().as_secs_f64();
    println!("nearest: {:.2} M rays/s on one thread ({hits} hits)", 25.0 * 4096.0 / s / 1e6);
    let clock = std::time::Instant::now();
    for _ in 0..25 {
        for &d in &dirs {
            std::hint::black_box(w.blocked(at, d, 10_000.0));
        }
    }
    let s = clock.elapsed().as_secs_f64();
    println!("blocked: {:.2} M rays/s on one thread", 25.0 * 4096.0 / s / 1e6);
    let sky = SkyLight::of(&scene.env);
    let mut probes = Probes::default();
    let clock = std::time::Instant::now();
    probes.update(&scene, &sky, 1.0, 16);
    println!("full update {:.1} ms, {} probes", clock.elapsed().as_secs_f64() * 1e3, probes.traced);
    let clock = std::time::Instant::now();
    probes.update(&scene, &sky, 1.0, 16);
    println!("one frame {:.2} ms", clock.elapsed().as_secs_f64() * 1e3);
}

#[test]
fn off_or_at_intensity_zero_nothing_is_traced() {
    let mut scene = floor_scene();
    scene.env.bounce.on = false;
    assert!(updated(&scene, 2).volume().is_none());
    scene.env.bounce = Bounce { on: true, intensity: 0.0, ..scene.env.bounce };
    let probes = updated(&scene, 2);
    assert!(probes.volume().is_none());
    assert_eq!(probes.traced, 0);
}

#[test]
fn with_nothing_in_reach_a_probe_holds_the_plain_sky_light() {
    // The floor far below the probes, so nearly every ray sees the sky.
    let mut scene = floor_scene();
    scene.objects[0].position = Vec3::new(0.0, -5000.0, 0.0);
    scene.env.bounce.rays = 1024;
    let probes = updated(&scene, 4);
    let v = probes.volume().unwrap();
    let sky = SkyLight::of(&scene.env);
    let up = |n: Vec3| sky.irradiance(n) * scene.env.ambient;
    let (e, keep) = v.sample(Vec3::new(0.0, 2.0, 0.0), Vec3::UP, Vec3::UP, Vec3::UP).unwrap();
    assert_eq!(keep, 1.0);
    let want = up(Vec3::UP);
    assert!((e - want).length() < 0.03 * want.length(), "{e:?} against the sky's {want:?}");
}

#[test]
fn a_green_floor_tints_what_faces_it_and_the_light_is_brighter_than_the_ground_color_alone() {
    let scene = floor_scene();
    let probes = updated(&scene, 4);
    let v = probes.volume().unwrap();
    let down = Vec3::new(0.0, -1.0, 0.0);
    let (e, _) = v.sample(Vec3::new(0.0, 1.0, 0.0), down, down, down).unwrap();
    assert!(e.y > 2.0 * e.x && e.y > 2.0 * e.z, "light from below is green: {e:?}");
    // The plain sky light from below is the sky's ground color, a dim brown.
    let sky = SkyLight::of(&scene.env).irradiance(down) * scene.env.ambient;
    assert!(e.y > sky.y, "the sunlit floor gives more than the fake ground: {e:?} {sky:?}");
}

#[test]
fn a_probe_inside_a_closed_box_counts_nothing() {
    let mut scene = floor_scene();
    let cube = scene.objects[0].mesh;
    // A hollow-free solid block filling the volume's middle: the probes inside see only its back faces.
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 2.0, 0.0).scaled(3.9, 3.9, 3.9));
    let probes = updated(&scene, 2);
    let v = probes.volume().unwrap();
    assert!(v.light.iter().all(|p| p[27] == 0.0), "every probe is inside the block");
}

#[test]
fn the_same_scene_gives_the_same_numbers_on_any_thread_count() {
    let scene = floor_scene();
    let (a, b) = (updated(&scene, 1), updated(&scene, 7));
    assert_eq!(a.volume(), b.volume());
}

#[test]
fn later_frames_update_a_slice_in_order_and_a_new_spacing_starts_again() {
    let mut scene = floor_scene();
    let sky = SkyLight::of(&scene.env);
    let mut probes = Probes::default();
    probes.update(&scene, &sky, 0.0, 2);
    let count = probes.volume().unwrap().layout.count();
    assert_eq!(probes.traced, count * 2, "two passes: light bounces twice");
    probes.update(&scene, &sky, 0.0, 2);
    assert_eq!(probes.traced, count * 2 + 10);
    let revision = probes.revision;
    scene.env.bounce.update = 0;
    probes.update(&scene, &sky, 0.0, 2);
    assert_eq!((probes.traced, probes.revision), (count * 2 + 10, revision), "a bake: no more updates");
    scene.env.bounce.spacing = 2.0;
    probes.update(&scene, &sky, 0.0, 2);
    assert_eq!(probes.traced, count * 2 + 10 + probes.volume().unwrap().layout.count() * 2);
}

#[test]
fn the_processor_traces_at_most_its_rays_a_frame_and_the_card_the_whole_slice() {
    let mut scene = floor_scene();
    scene.env.bounce.update = 64;
    scene.env.bounce.rays = 256;
    let sky = SkyLight::of(&scene.env);
    let mut probes = Probes::default();
    probes.update(&scene, &sky, 0.0, 2);
    let full = probes.traced;
    probes.update(&scene, &sky, 0.0, 2);
    assert_eq!(probes.traced - full, super::PROCESSOR_RAYS / 256, "8 probes of 256 rays");
    let mut card = Probes::default();
    card.plan(&scene, 0.0);
    assert_eq!(card.plan(&scene, 0.0), Plan::Slice { first: 0, count: 64, bounce_again: true });
}

#[test]
fn a_brighter_intensity_brightens_only_the_bounced_part() {
    let mut scene = floor_scene();
    let down = Vec3::new(0.0, -1.0, 0.0);
    let at = Vec3::new(0.0, 1.0, 0.0);
    let one = updated(&scene, 2).volume().unwrap().sample(at, down, down, down).unwrap().0;
    scene.env.bounce.intensity = 2.0;
    let two = updated(&scene, 2).volume().unwrap().sample(at, down, down, down).unwrap().0;
    assert!(two.y > 1.8 * one.y && two.y < 2.2 * one.y, "{one:?} {two:?}");
}
