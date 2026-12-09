//! Ray tracing acceleration structures on Direct3D 12: one bottom-level
//! structure per mesh, one top-level structure over the objects, rebuilt or
//! refit each frame. Prints build and refit times at 1k, 10k and 50k
//! objects, and checks that nothing alive grows over scene switches. A card
//! without hardware ray tracing (or without Direct3D 12) skips quietly.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};

fn open() -> Option<D3d12Renderer> {
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let gpu = D3d12Renderer::headless(320, 180, s, false).ok()?;
    if !gpu.can_trace() {
        eprintln!("{}: no hardware ray tracing, nothing to check", gpu.adapter());
        return None;
    }
    Some(gpu)
}

#[test]
fn structures_build_and_refit_at_1k_10k_and_50k_objects() {
    let Some(mut gpu) = open() else { return };
    for objects in [1_000, 10_000, 50_000] {
        let world = World::Stress { objects };
        let scene = world.build(None);
        let first = gpu.build_accel(&scene, 0.0, false).unwrap();
        assert!(first.blas_count > 0 && first.compacted == first.blas_count, "{objects}: {first:?}");
        assert_eq!(first.instances, scene.objects.len(), "every object is an instance");
        // Built for fast build: about 186 bytes an object here (fast trace takes 346).
        let per_object = first.tlas_bytes / objects as u64;
        assert!(per_object < 256, "{objects}: {per_object} bytes an object; is the top level built for fast trace?");
        // The meshes are built once: the next frames only rebuild or refit the top level.
        let mut rebuild = Vec::new();
        let mut refit = Vec::new();
        for i in 1..=7 {
            let t = gpu.build_accel(&scene, i as f32 / 10.0, false).unwrap();
            assert_eq!(t.blas_count, 0, "{objects}: no mesh changed");
            rebuild.push(t.tlas_ms);
            refit.push(gpu.build_accel(&scene, i as f32 / 10.0 + 0.05, true).unwrap().tlas_ms);
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        eprintln!(
            "{} objects: {} meshes built in {:.3} ms ({} compacted), {:.1} MB; top level rebuild {:.3} ms, refit {:.3} ms (median of 7)",
            scene.objects.len(),
            first.blas_count,
            first.blas_ms,
            first.compacted,
            first.bytes as f64 / 1e6,
            median(&mut rebuild),
            median(&mut refit),
        );
    }
}

#[test]
fn a_pose_rebuilds_only_the_posed_mesh() {
    let Some(mut gpu) = open() else { return };
    let mut scene = World::Demo.build(None);
    let all = gpu.build_accel(&scene, 0.0, false).unwrap();
    assert!(all.blas_count > 1, "{all:?}");
    let posed = scene.objects[0].mesh;
    for i in 1..=3 {
        scene.pose_mesh(posed, |v| v.iter_mut().for_each(|v| v.pos.y *= 1.0 + 0.01 * i as f32));
        let t = gpu.build_accel(&scene, 0.0, true).unwrap();
        assert_eq!((t.blas_count, t.compacted), (1, 0), "pose {i}: only the posed mesh, and not compacted");
    }
    let still = gpu.build_accel(&scene, 0.5, true).unwrap();
    assert_eq!(still.blas_count, 0, "nothing changed");
    assert_eq!(still.bytes, gpu.build_accel(&scene, 0.6, true).unwrap().bytes, "a refit makes nothing new");
}

#[test]
fn structures_do_not_pile_up_over_scene_switches() {
    let Some(mut gpu) = open() else { return };
    let worlds = [World::Demo, World::Stress { objects: 2_000 }, World::Textured { objects: 300 }];
    let mut after_warm_up = None;
    for round in 0..8 {
        for w in worlds {
            // Built anew: another meshes id, so every structure is made again.
            let scene = w.build(None);
            gpu.build_accel(&scene, round as f32, round % 2 == 1).unwrap();
            gpu.render(&scene, &w.default_camera(), round as f32).unwrap();
        }
        gpu.finish().unwrap();
        let usage = gpu.usage();
        match after_warm_up {
            None if round == 2 => after_warm_up = Some(usage),
            Some(first) => assert_eq!(usage, first, "round {round}: something grew"),
            None => {}
        }
    }
}
