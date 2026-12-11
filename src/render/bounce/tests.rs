use super::*;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Bounce, Material, Object};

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

/// Steps `scene` 60 times through `step` (which changes it), planning and tracing each on the
/// processor and planning on a card's probes too; both must stay at their steady slice.
fn stays_steady(mut scene: Scene, step: impl Fn(&mut Scene, usize)) {
    let sky = SkyLight::of(&scene.env);
    let (mut cpu, mut card) = (Probes::default(), Probes::default());
    cpu.update(&scene, &sky, 0.0, 4);
    assert!(matches!(card.plan(&scene, 0.0), Plan::Full { .. }));
    let layout = cpu.volume().unwrap().layout;
    let cap = (PROCESSOR_RAYS / scene.env.bounce.rays as usize).min(scene.env.bounce.update as usize);
    for k in 1..=60 {
        step(&mut scene, k);
        let time = k as f32 / 60.0;
        let before = cpu.traced;
        cpu.update(&scene, &sky, time, 4);
        assert_eq!(cpu.traced - before, cap, "step {k}: the processor traced a whole volume again");
        assert!(matches!(card.plan(&scene, time), Plan::Slice { .. }), "step {k}: the card's plan went back to Full");
        assert_eq!(cpu.volume().unwrap().layout, layout, "step {k}: laid out again");
    }
}

#[test]
fn a_posed_mesh_every_step_keeps_the_rolling_update() {
    // A skinned figure playing a clip: its mesh is posed (a new vertex revision) every step.
    let mut scene = floor_scene();
    let body = scene.add_mesh(Mesh::cube(0.5));
    scene.add(Object::new(body, Material::matte(Vec3::ONE)).at(0.5, 1.0, 0.0));
    stays_steady(scene, |s, k| {
        s.pose_mesh(body, |v| v.iter_mut().for_each(|p| p.pos.y += 0.01 * (k as f32).sin()));
    });
}

#[test]
fn a_spinner_on_an_auto_sized_box_edge_keeps_the_layout() {
    // Bounce light around every object; a long bar spinning at the floor's corner moves the box's edge.
    let mut scene = floor_scene();
    scene.objects[0] = Object::new(scene.objects[0].mesh, Material::matte(Vec3::new(0.1, 0.6, 0.1)))
        .at(0.0, -0.5, 0.0)
        .scaled(6.0, 1.0, 6.0);
    let bar = scene.objects[0].mesh;
    scene.add(
        Object::new(bar, Material::matte(Vec3::ONE)).at(3.0, 1.0, 3.0).scaled(3.0, 0.2, 0.2).spinning(0.0, 2.0, 0.0),
    );
    scene.env.bounce.size = Vec3::ZERO;
    stays_steady(scene, |_, _| {});
}

#[test]
fn a_volume_laid_out_again_keeps_the_probes_that_stay_put() {
    // An auto-sized volume whose objects grow past it: the probes that stay where they were keep their light.
    let mut scene = floor_scene();
    scene.env.bounce.size = Vec3::ZERO;
    let sky = SkyLight::of(&scene.env);
    let mut probes = Probes::default();
    probes.update(&scene, &sky, 0.0, 4);
    let old = probes.volume().unwrap().clone();
    let traced = probes.traced;
    let cube = scene.objects[0].mesh;
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(12.0, 0.5, 0.0));
    probes.update(&scene, &sky, 0.0, 4);
    let v = probes.volume().unwrap();
    assert_ne!(v.layout, old.layout, "the box grew");
    assert!(probes.traced - traced < old.layout.count(), "not every probe again");
    let mut kept = 0;
    for j in (0..old.layout.count()).filter(|&j| old.light[j][27] > 0.0) {
        let at = old.layout.position(old.layout.cell(j));
        let i = (0..v.layout.count()).find(|&i| (v.layout.position(v.layout.cell(i)) - at).length() < 1e-4).unwrap();
        // Kept, unless the rolling update has traced it again since.
        kept += (v.light[i] == old.light[j]) as usize;
    }
    assert!(kept * 2 > old.layout.count(), "{kept} of {} probes kept their light", old.layout.count());
}

#[test]
fn after_a_jump_in_the_light_the_card_updates_faster_until_every_probe_is_new() {
    let mut scene = floor_scene();
    let mut card = Probes::default();
    card.plan(&scene, 0.0);
    let count = card.volume().unwrap().layout.count();
    let update = scene.env.bounce.update as usize;
    assert!(matches!(card.plan(&scene, 0.0), Plan::Slice { count: n, .. } if n == update));
    // A slow turn of the sun (a day passing): the steady slice.
    scene.env.sun_dir = Vec3::new(0.21, 1.0, 0.1).normalize();
    assert!(matches!(card.plan(&scene, 0.0), Plan::Slice { count: n, .. } if n == update));
    // The sun jumps (time of day set): the boosted slice until a whole volume's worth is done.
    scene.env.sun_dir = Vec3::new(-0.8, 0.4, 0.2).normalize();
    let mut done = 0;
    while done < count {
        let Plan::Slice { count: n, .. } = card.plan(&scene, 0.0) else { panic!("a slice") };
        assert_eq!(n, (update * BOOST).min(count));
        done += n;
    }
    assert!(matches!(card.plan(&scene, 0.0), Plan::Slice { count: n, .. } if n == update), "back to steady");
}

/// The card's next slice in `scene`.
fn slice(card: &mut Probes, scene: &Scene) -> usize {
    let Plan::Slice { count, .. } = card.plan(scene, 0.0) else { panic!("a slice") };
    count
}

#[test]
fn one_lamp_of_many_turning_on_swapping_or_moving_boosts_the_update() {
    // Eight equal lamps, the last off: as one summed light, one more lamp is only an eighth more.
    let mut scene = floor_scene();
    for i in 0..8 {
        let mut lamp = crate::scene::Light::point(Vec3::new(-1.5 + i as f32 * 0.4, 1.0, 0.0));
        lamp.brightness = if i == 7 { 0.0 } else { 10.0 };
        scene.lights.push(lamp);
    }
    let mut card = Probes::default();
    card.plan(&scene, 0.0);
    let layout = card.volume().unwrap().layout;
    let (count, update) = (layout.count(), scene.env.bounce.update as usize);
    let boosted = (update * BOOST).min(count);
    assert_eq!(slice(&mut card, &scene), update);
    // Runs the boost out and a round more, then the light is steady again.
    let settle = |card: &mut Probes, scene: &Scene| {
        let mut done = 0;
        while done < 2 * count {
            done += slice(card, scene);
        }
        assert_eq!(slice(card, scene), update, "back to steady");
    };
    scene.lights[7].brightness = 10.0;
    assert_eq!(slice(&mut card, &scene), boosted, "one lamp of eight turned on");
    settle(&mut card, &scene);
    scene.lights[7].brightness = 0.0;
    assert_eq!(slice(&mut card, &scene), boosted, "one lamp of eight turned off");
    settle(&mut card, &scene);
    // Which lamp is off swaps: the sum stays the same.
    scene.lights[7].brightness = 10.0;
    scene.lights[3].brightness = 0.0;
    assert_eq!(slice(&mut card, &scene), boosted, "a different lamp off");
    settle(&mut card, &scene);
    // One lamp moves by half the probe spacing, or reaches twice as far: the sum stays the same.
    scene.lights[1].at.x += 0.5 * layout.step.x;
    assert_eq!(slice(&mut card, &scene), boosted, "a lamp moved");
    settle(&mut card, &scene);
    scene.lights[2].range *= 2.0;
    assert_eq!(slice(&mut card, &scene), boosted, "a lamp reaches further");
    settle(&mut card, &scene);
    // A lamp drifting a little each frame is not a jump.
    scene.lights[1].at.x += 0.05 * layout.step.x;
    assert_eq!(slice(&mut card, &scene), update, "a small drift");
}

#[test]
fn a_lamp_flickering_every_frame_keeps_the_card_near_its_steady_update() {
    let mut scene = floor_scene();
    scene.env.bounce.size = Vec3::new(16.0, 4.0, 16.0);
    scene.env.bounce.update = 64;
    scene.lights.push(crate::scene::Light::point(Vec3::new(0.0, 1.0, 0.0)));
    let mut card = Probes::default();
    card.plan(&scene, 0.0);
    let count = card.volume().unwrap().layout.count();
    assert!(count > 64 * BOOST, "a volume a boost takes frames to cover ({count} probes)");
    // Half its light one frame, all of it the next: a jump every frame, for 300 frames.
    let mut total = 0;
    for frame in 0..300 {
        scene.lights[0].brightness = if frame % 2 == 0 { 5.0 } else { 10.0 };
        total += slice(&mut card, &scene);
    }
    let average = total as f32 / 300.0;
    assert!(average < 64.0 * 1.25, "the card's average slice {average:.1} (steady 64, boosted {})", 64 * BOOST);
}

#[test]
fn bounce_light_follows_a_jump_of_the_sun_within_one_round_of_updates() {
    // After the sun jumps, a volume updated in turn matches one traced fresh in the new light
    // once every probe has been updated twice (light bouncing again reads the round before).
    let mut scene = floor_scene();
    scene.env.bounce.update = 4;
    let mut probes = Probes::default();
    probes.update(&scene, &SkyLight::of(&scene.env), 0.0, 4);
    scene.env.sun_dir = Vec3::new(-0.7, 0.3, 0.6).normalize();
    scene.env.sun_color = scene.env.sun_color * 0.4;
    let sky = SkyLight::of(&scene.env);
    let count = probes.volume().unwrap().layout.count();
    let rounds = 2 * count.div_ceil(4);
    for _ in 0..rounds {
        probes.update(&scene, &sky, 0.0, 4);
    }
    let fresh = updated(&scene, 4);
    let (a, b) = (probes.volume().unwrap(), fresh.volume().unwrap());
    let up = Vec3::UP;
    for p in [Vec3::new(0.0, 0.5, 0.0), Vec3::new(1.2, 1.5, -0.8), Vec3::new(-1.0, 3.0, 1.0)] {
        let ((x, _), (y, _)) = (a.sample(p, up, -up, up).unwrap(), b.sample(p, up, -up, up).unwrap());
        assert!((x - y).length() <= 0.05 * y.length(), "{p:?}: {x:?} against fresh {y:?} after {rounds} frames");
    }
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

#[test]
fn indexed_lamps_match_the_same_local_lighting() {
    let mut scene = floor_scene();
    scene.lights.push(crate::scene::Light::point(Vec3::UP));
    let one = updated(&scene, 1);
    for i in 0..64 {
        scene.lights.push(crate::scene::Light::point(Vec3::new(500.0 + i as f32, 1.0, 0.0)));
    }
    assert!(placed_lamps(&scene, 0.0).len() >= 32);
    let many = updated(&scene, 2);
    let sample = |p: &Probes| p.volume().unwrap().sample(Vec3::UP, Vec3::UP, Vec3::UP, Vec3::UP).unwrap();
    assert_eq!(sample(&one), sample(&many));
}
