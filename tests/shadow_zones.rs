//! The opt-in shadow zone settings (`shadow-zone-scale`, `shadow-min-caster`,
//! `shadow-zone-refresh`): the card draws them as the CPU does frame after
//! frame, a run of steps gives the same pixels every time, and each one
//! changes the picture only when it is set.

use lumel::demo::World;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const STRESS: World = World::Stress { objects: 1_500 };

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

/// The stress world with every zone setting on.
fn tuned() -> Scene {
    let mut scene = STRESS.build(None);
    scene.env.shadow_zone_scale = [1.0, 0.75, 0.5, 0.25];
    scene.env.shadow_min_caster = [0.0, 1.0, 2.0, 4.0];
    scene.env.shadow_zone_refresh = [1, 2, 3, 4];
    scene
}

/// Steps 1 to 9, the camera creeping round the orbit and the world moving
/// with the step: the pictures, each after its step.
fn run(scene: &mut Scene, mut draw: impl FnMut(&Scene, f32) -> Vec<u32>) -> Vec<Vec<u32>> {
    (1..10u64)
        .map(|step| {
            scene.env.step = step;
            draw(scene, step as f32 / 60.0)
        })
        .collect()
}

fn cpu_run(scene: &mut Scene) -> Vec<Vec<u32>> {
    let mut r = Renderer::with_settings(W, H, settings());
    run(scene, |scene, time| {
        r.render(scene, &STRESS.orbit_camera(2.0 + time * 0.05), time);
        r.pixels().to_vec()
    })
}

#[test]
fn a_run_of_steps_gives_the_same_pixels_every_time_and_each_setting_shows() {
    let first = cpu_run(&mut tuned());
    assert!(first == cpu_run(&mut tuned()), "the same steps, other pixels");
    let plain = cpu_run(&mut STRESS.build(None));
    for (k, scene) in [0, 1, 2].map(|k| {
        let mut scene = STRESS.build(None);
        match k {
            0 => scene.env.shadow_zone_scale = [0.25; 4],
            1 => scene.env.shadow_min_caster = [16.0; 4],
            _ => scene.env.shadow_zone_refresh = [4; 4],
        }
        (k, scene)
    }) {
        let mut scene = scene;
        let pictures = cpu_run(&mut scene);
        // Refresh keeps the first frame's maps on later steps; the others change every frame.
        let changed = pictures.iter().zip(&plain).filter(|(a, b)| a != b).count();
        assert!(changed > 0, "setting {k} changed no picture");
        if k == 2 {
            assert!(pictures[0] == plain[0], "step 1 draws every zone");
        }
    }
}

#[test]
fn inspecting_between_frames_changes_no_later_frame() {
    let draw = |inspect_at: Option<u64>| {
        let mut scene = STRESS.build(None);
        scene.env.shadow_zone_refresh = [4; 4];
        let mut r = Renderer::with_settings(W, H, settings());
        run(&mut scene, |scene, time| {
            // A still camera, so only the steps decide which zones draw; the world moves.
            let camera = STRESS.orbit_camera(2.0);
            r.render(scene, &camera, time);
            if inspect_at == Some(scene.env.step) {
                r.inspect(scene, &camera, time);
            }
            r.pixels().to_vec()
        })
    };
    assert!(draw(Some(5)) == draw(None), "an inspect at step 5 changed the frames after it");
}

#[cfg(windows)]
#[test]
fn culling_off_on_the_card_draws_the_zone_settings_the_same() {
    use lumel::gpu12::D3d12Renderer;
    let scene = tuned();
    let camera = STRESS.orbit_camera(3.0);
    let mut pictures = Vec::new();
    for cull in [true, false] {
        let mut gpu = D3d12Renderer::headless(W, H, settings(), false).expect("a device");
        gpu.set_culling(cull);
        gpu.render(&scene, &camera, 3.0).expect("the frame draws");
        pictures.push(gpu.pixels().expect("the pixels read back"));
    }
    assert!(pictures[0] == pictures[1], "culling off drew casters below a zone's smallest size");
}

#[cfg(windows)]
#[test]
fn the_card_draws_the_zone_settings_as_the_cpu_does_step_after_step() {
    use lumel::compare::compare;
    use lumel::gpu12::D3d12Renderer;
    let cpu = cpu_run(&mut tuned());
    for software in [false, true] {
        let mut gpu = D3d12Renderer::headless(W, H, settings(), software).expect("a device");
        let card = run(&mut tuned(), |scene, time| {
            gpu.render(scene, &STRESS.orbit_camera(2.0 + time * 0.05), time).expect("the frame draws");
            gpu.pixels().expect("the pixels read back")
        });
        for (step, (a, b)) in cpu.iter().zip(&card).enumerate() {
            let d = compare(a, b, W, 3);
            println!("{} step {}: {} pixels differ, mean {:.3}", gpu.adapter(), step + 1, d.different, d.mean);
            // Edges the two round differently. Measured (2026-12-10): at worst 167 pixels, mean
            // 0.074 on the RTX 3060 Ti; 167, 0.092 on WARP. About 10% over.
            let most = if software { (184, 0.102) } else { (184, 0.082) };
            assert!(
                d.different <= most.0 && d.mean <= most.1,
                "{} step {}: {} differ, mean {}",
                gpu.adapter(),
                step + 1,
                d.different,
                d.mean
            );
        }
    }
}
