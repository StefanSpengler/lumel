//! The traced sun shadow on Vulkan against the CPU tracing the same rays
//! (`gpu12::ray_reference`) and against Direct3D 12's traced shadow, as
//! `tests/gpu12_rays.rs` checks Direct3D 12. Skips where Vulkan or ray
//! queries are missing.

use super::pictures::{settings, H, TIME, W};
use super::VulkanRenderer;
use crate::compare::compare;
use crate::demo::World;
use crate::gpu12::ray_reference::TracedScene;
use crate::gpu12::D3d12Renderer;
use crate::render::View;
use crate::scene::Scene;

fn open() -> Option<VulkanRenderer> {
    let mut gpu = super::pictures::open(settings(View::Lit))?;
    if let Err(e) = gpu.set_ray_traced_shadows(true) {
        let expected = std::env::var_os("LUMEL_EXPECT_GPU").is_some() && gpu.can_trace();
        assert!(!expected, "LUMEL_EXPECT_GPU is set and the device traces, but: {e}");
        eprintln!("no Vulkan ray traced shadows here: {e}");
        return None;
    }
    Some(gpu)
}

/// The mask and depth after drawing `scene` from `world`'s camera.
fn mask_of(gpu: &mut VulkanRenderer, scene: &Scene, world: World) -> (Vec<u8>, Vec<f32>) {
    gpu.render(scene, &world.default_camera(), TIME).unwrap();
    let (mask, depth) = gpu.mask_and_depth().unwrap();
    (mask.expect("the lit view used the mask"), depth)
}

#[test]
fn vulkan_traces_what_the_cpu_traces() {
    let _apart = super::tests::apart(false);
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
        // Rays that graze an edge can go either way in f32: at most 0.2% of the pixels, as on Direct3D 12.
        assert!(differ * 500 <= W * H, "{}: {differ} pixels differ", world.name());
    }
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}

#[test]
fn vulkan_traces_what_direct3d_12_traces() {
    let _apart = super::tests::apart(true);
    let Some(mut vk) = open() else { return };
    let Ok(mut d12) = D3d12Renderer::headless(W, H, settings(View::Lit), false) else { return };
    if d12.set_ray_traced_shadows(true).is_err() {
        return;
    }
    for world in [World::Demo, World::Stress { objects: 1_500 }] {
        let scene = world.build(None);
        let camera = world.default_camera();
        vk.render(&scene, &camera, TIME).unwrap();
        d12.render(&scene, &camera, TIME).unwrap();
        let (vm, _) = vk.mask_and_depth().unwrap();
        let (dm, _) = d12.mask_and_depth().unwrap();
        let (vm, dm) = (vm.unwrap(), dm.unwrap());
        let masks = vm.iter().zip(&dm).filter(|(a, b)| a != b).count();
        let d = compare(&d12.pixels().unwrap(), &vk.pixels().unwrap(), W, 3);
        eprintln!("{}: masks differ on {masks} pixels, pictures on {} (max {})", world.name(), d.different, d.max);
        assert!(masks * 500 <= W * H, "{}: {masks} mask pixels differ", world.name());
        assert!(d.different * 500 <= W * H, "{}: {} pixels differ", world.name(), d.different);
    }
}

#[test]
fn objects_that_cast_no_shadow_block_no_ray() {
    let _apart = super::tests::apart(false);
    let Some(mut gpu) = open() else { return };
    let world = World::Demo;
    let mut scene = world.build(None);
    let (before, _) = mask_of(&mut gpu, &scene, world);
    for o in &mut scene.objects {
        o.casts_shadow = false;
    }
    let (mask, _) = mask_of(&mut gpu, &scene, world);
    assert!(before.contains(&0), "the demo has shadows");
    assert!(mask.iter().all(|&v| v == 255), "no object casts a shadow, so no pixel is in one");
}

#[test]
fn the_first_traced_frame_draws_like_any_later_one() {
    // The first frame builds and compacts the structures, waiting mid-frame while the ring
    // grows around it: everything it draws from must still be alive after that wait.
    let world = World::Stress { objects: 1_500 };
    let scene = world.build(None);
    let _apart = super::tests::apart(false);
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
fn tracing_grows_nothing_and_turns_off_cleanly() {
    let _apart = super::tests::apart(false);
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
    let mut plain = super::pictures::open(settings(View::Lit)).unwrap();
    plain.render(&scene, &world.default_camera(), TIME).unwrap();
    assert!(gpu.pixels().unwrap() == plain.pixels().unwrap(), "off draws as if it had never been on");
}

#[test]
fn every_frame_in_flight_traces_its_own_moment() {
    // Frames go out back to back (the card up to FRAMES behind) while the crates spin, so
    // each frame refits the one top-level structure an earlier frame may still be tracing.
    // Each frame's mask and depth are copied out without waiting, then checked at the end.
    use super::memory::Usage;
    use crate::sys::vulkan::BUFFER_TRANSFER_DST;
    let _apart = super::tests::apart(false);
    let Some(mut gpu) = open() else { return };
    let world = World::Stress { objects: 600 };
    let scene = world.build(None);
    let camera = world.default_camera();
    let mut kept = Vec::new();
    for i in 0..8 {
        let time = TIME + i as f32 * 0.37;
        gpu.render(&scene, &camera, time).unwrap();
        let rays = gpu.last_rays().expect("a pane was traced");
        let (mask, depth) =
            (gpu.targets_ref().mask.expect("the lit view uses the mask").id, gpu.targets_ref().depth.id);
        let mask_back = gpu.gpu.buffer((W * H) as u64, BUFFER_TRANSFER_DST, Usage::Readback).unwrap();
        let depth_back = gpu.gpu.buffer((W * H * 4) as u64, BUFFER_TRANSFER_DST, Usage::Readback).unwrap();
        gpu.copy_image_out(mask, mask_back.handle).unwrap();
        gpu.copy_image_out(depth, depth_back.handle).unwrap();
        kept.push((time, rays, mask_back, depth_back));
    }
    gpu.finish().unwrap();
    let mut masks: Vec<Vec<u8>> = Vec::new();
    for (time, rays, mask_back, depth_back) in kept {
        // SAFETY: both readback buffers hold what their copies wrote (the card finished above).
        let mask = unsafe { std::slice::from_raw_parts(mask_back.mapped(), W * H) }.to_vec();
        let depth = unsafe { std::slice::from_raw_parts(depth_back.mapped().cast::<f32>(), W * H) }.to_vec();
        gpu.gpu.free_buffer(mask_back);
        gpu.gpu.free_buffer(depth_back);
        let cpu = TracedScene::new(&scene, time).mask(&rays, &depth, W);
        let differ = mask.iter().zip(&cpu).filter(|(a, b)| a != b).count();
        assert!(differ * 500 <= W * H, "time {time}: {differ} pixels differ from the CPU");
        masks.push(mask);
    }
    assert!(masks.windows(2).all(|m| m[0] != m[1]), "the shadows move from frame to frame");
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}

#[test]
fn a_build_reports_its_structures() {
    let _apart = super::tests::apart(false);
    let Some(mut gpu) = open() else { return };
    let world = World::Stress { objects: 600 };
    let scene = world.build(None);
    let first = gpu.build_accel(&scene, TIME, false).unwrap();
    assert!(first.blas_count > 0 && first.instances == scene.objects.len(), "{first:?}");
    assert!(first.compacted > 0 && first.bytes > 0 && first.blas_ms >= 0.0, "{first:?}");
    // Nothing changed: no bottom level is built again, the top level is refit.
    let again = gpu.build_accel(&scene, TIME + 1.0, true).unwrap();
    assert_eq!(again.blas_count, 0, "{again:?}");
    assert_eq!(gpu.structures_alive(), first.blas_count + 1);
}
