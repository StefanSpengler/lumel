//! A posed mesh's bottom-level structure is refit for each new pose and built
//! again every few poses (`gpu12::accel`); the traced sun shadow it gives must
//! match a structure built fresh for the same pose. Skips quietly without DXR 1.1.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};

const W: usize = 320;
const H: usize = 180;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

fn open() -> Option<D3d12Renderer> {
    let mut gpu = D3d12Renderer::headless(W, H, settings(), false).ok()?;
    gpu.set_ray_traced_shadows(true).ok()?;
    Some(gpu)
}

fn mask(gpu: &mut D3d12Renderer, scene: &lumel::scene::Scene, camera: &lumel::camera::Camera) -> Vec<u8> {
    gpu.render(scene, camera, 1.0).unwrap();
    gpu.mask_and_depth().unwrap().0.expect("the lit view used the mask")
}

fn differ(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn refit_structures_cast_the_shadow_a_fresh_build_casts() {
    let Some(mut kept) = open() else { return };
    let world = World::Demo;
    let mut scene = world.build(None);
    let rest = mask(&mut open().unwrap(), &scene, &world.default_camera());
    let posed = scene.objects[0].mesh;
    let camera = world.default_camera();
    let tolerance = W * H / 1000;
    let (mut worst, mut shadowed, mut moved) = (0usize, 0usize, 0usize);
    for i in 1..=120u32 {
        // A bend that grows and swings: the shadow moves well away from the rest pose's.
        let phase = i as f32 * 0.15;
        scene.pose_mesh(posed, |v| {
            v.iter_mut().for_each(|v| v.pos.x += 0.3 * (v.pos.y * 3.0 + phase).sin() * (1.0 + i as f32 * 0.01))
        });
        kept.render(&scene, &camera, 1.0).unwrap();
        if i % 7 != 0 {
            continue;
        }
        // A new renderer builds every structure whole, for this pose alone.
        let b = mask(&mut open().unwrap(), &scene, &camera);
        let a = kept.mask_and_depth().unwrap().0.expect("mask");
        shadowed = b.iter().filter(|&&v| v == 0).count();
        worst = worst.max(differ(&a, &b));
        moved = moved.max(differ(&rest, &a));
        eprintln!("pose {i}: {} differ from a fresh build, {} from the rest pose", differ(&a, &b), differ(&rest, &a));
    }
    let (updates, rebuilds) = kept.posed_builds().expect("structures were built");
    eprintln!("{updates} refits, {rebuilds} rebuilds");
    assert!(updates > 0 && rebuilds > 0, "both paths ran: {updates} refits, {rebuilds} rebuilds");
    assert!(shadowed > W * H / 100, "the scene has shadows to compare");
    assert!(moved > 10 * tolerance, "the pose moves the shadow ({moved} pixels), or this proves nothing");
    assert!(worst <= tolerance, "worst pose differs from a fresh build in {worst} pixels");
}
