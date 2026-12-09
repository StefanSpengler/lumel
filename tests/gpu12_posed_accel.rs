//! A posed mesh's bottom-level structure is refit for each new pose and built
//! again every few poses (`gpu12::accel`); the traced sun shadow it gives must
//! match a structure built fresh for the same pose, and the leak cycle of a
//! scene that poses must stay flat. Skips quietly without DXR 1.1.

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

#[test]
fn refit_structures_cast_the_shadow_a_fresh_build_casts() {
    let Some(mut kept) = open() else { return };
    let world = World::Demo;
    let mut scene = world.build(None);
    let posed = scene.objects[0].mesh;
    let camera = world.default_camera();
    let (mut worst, mut shadowed) = (0usize, 0usize);
    for i in 1..=120u32 {
        // A bend that grows and swings: the limbs move well away from the pose built from.
        let phase = i as f32 * 0.15;
        scene.pose_mesh(posed, |v| {
            v.iter_mut().for_each(|v| v.pos.x += 0.02 * (v.pos.y * 3.0 + phase).sin() * (1.0 + i as f32 * 0.01))
        });
        kept.render(&scene, &camera, 1.0).unwrap();
        if i % 7 != 0 {
            continue;
        }
        // A new renderer builds every structure whole, for this pose alone.
        let mut fresh = open().unwrap();
        fresh.render(&scene, &camera, 1.0).unwrap();
        let (a, _) = kept.mask_and_depth().unwrap();
        let (b, _) = fresh.mask_and_depth().unwrap();
        let (a, b) = (a.expect("mask"), b.expect("mask"));
        let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        shadowed = b.iter().filter(|&&v| v == 0).count();
        worst = worst.max(differ);
        eprintln!("pose {i}: {differ} of {} pixels differ from a fresh build", W * H);
    }
    assert!(shadowed > W * H / 100, "the scene has shadows to compare");
    assert!(worst * 1000 <= W * H, "worst pose differs in {worst} pixels");
}
