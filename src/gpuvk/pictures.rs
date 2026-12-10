//! Pictures: the Vulkan renderer against Direct3D 12 on the
//! same scenes, cameras and settings as `tests/gpu12.rs`. Skips where Vulkan
//! can't open (a failure with `LUMEL_EXPECT_GPU`).

use super::VulkanRenderer;
use crate::camera::Camera;
use crate::compare::compare;
use crate::demo::World;
use crate::gpu12::D3d12Renderer;
use crate::render::{RenderSettings, View};
use crate::scene::Scene;

pub const W: usize = 320;
pub const H: usize = 180;
pub const TIME: f32 = 1.0;

pub fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

/// A Vulkan renderer, or `None` (and a note) where Vulkan can't open here.
pub fn open(s: RenderSettings) -> Option<VulkanRenderer> {
    open_sized(s, (W, H))
}

/// [`open`] at another picture size.
pub fn open_sized(s: RenderSettings, (w, h): (usize, usize)) -> Option<VulkanRenderer> {
    match VulkanRenderer::headless(w, h, s) {
        Ok(r) => Some(r),
        Err(e) if std::env::var_os("LUMEL_EXPECT_GPU").is_some() => {
            panic!("LUMEL_EXPECT_GPU is set but Vulkan didn't open: {e}")
        }
        Err(e) => {
            eprintln!("vulkan skipped: {e}");
            None
        }
    }
}

/// The scenes compared: built-in worlds and scene files, each from its start camera.
pub fn scenes() -> Vec<(String, Scene, Camera)> {
    let mut out: Vec<(String, Scene, Camera)> = Vec::new();
    for world in [World::Demo, World::Stress { objects: 1_500 }, World::Textured { objects: 600 }] {
        out.push((world.name().to_string(), world.build(None), world.default_camera()));
    }
    let mut prepass = World::Demo.build(None);
    prepass.env.depth_prepass = true;
    out.push(("demo prepass".into(), prepass, World::Demo.default_camera()));
    for (turn, height) in [(-40.0f32, 45.0f32), (30.0, 5.0), (-10.0, -2.0)] {
        let mut sky = World::Demo.build(None);
        let (st, ct) = turn.to_radians().sin_cos();
        let (sh, ch) = height.to_radians().sin_cos();
        sky.env.sun_dir = crate::math::Vec3::new(ch * st, sh, -ch * ct);
        sky.env.atmosphere.physical = true;
        sky.env.atmosphere.sun = crate::math::Vec3::splat(1.6);
        sky.env.sun_color = crate::math::Vec3::splat(1.6) * height.clamp(0.0, 1.0);
        out.push((format!("physical sky {height}"), sky, World::Demo.default_camera()));
    }
    for name in ["lights", "materials", "showcase", "glass", "particles", "exposure", "far-shadows"] {
        let (file, problems) = crate::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
        assert!(problems.is_empty(), "{name}: {problems:?}");
        let mut scene = file.build(std::path::Path::new("scenes")).unwrap();
        // Vulkan draws no bounce light yet: the pictures are compared without it.
        scene.env.bounce.on = false;
        out.push((name.into(), scene, file.start_camera()));
    }
    out
}

/// Saves a picture for a look, into the temp folder (`LUMEL_SAVE_PICTURES`).
fn save(name: &str, pixels: &[u32]) {
    if std::env::var_os("LUMEL_SAVE_PICTURES").is_some() {
        let path = std::env::temp_dir().join(format!("lumel-vk-{}.png", name.replace(' ', "-")));
        crate::png::save(path.to_str().unwrap(), W, H, pixels).unwrap();
    }
}

/// The same shaders compiled to SPIR-V instead of DXIL round a few values differently: on this
/// card 21 of the 22 pictures match Direct3D 12 within 3 levels everywhere, and the low sun's
/// differs on 2 pixels of the horizon (max 13 levels). The limits leave room for a few such
/// pixels per picture and catch any pass gone wrong (a missing pass moves thousands).
const MOST_PIXELS: usize = W * H / 2000;
pub const MOST_MEAN: f64 = 0.02;

#[test]
fn vulkan_draws_what_direct3d_12_and_the_cpu_draw() {
    let _apart = super::tests::apart(true);
    let mut bad = Vec::new();
    for (name, scene, camera) in scenes() {
        let views: &[View] = match name.as_str() {
            "demo" | "stress" => &[View::Lit, View::Depth, View::Shadow, View::Objects, View::Cascades],
            _ => &[View::Lit],
        };
        for &view in views {
            let s = settings(view);
            let Some(mut vk) = open(s) else { return };
            let Ok(mut d12) = D3d12Renderer::headless(W, H, s, false) else { return };
            vk.render(&scene, &camera, TIME).unwrap();
            d12.render(&scene, &camera, TIME).unwrap();
            let b = vk.pixels().unwrap();
            save(&format!("{name}-{view:?}-vk"), &b);
            let d = compare(&d12.pixels().unwrap(), &b, W, 3);
            eprintln!(
                "{name} {view:?}: {} pixels differ from Direct3D 12 by more than 3, max {}, mean {:.4}, in {:?}",
                d.different, d.max, d.mean, d.area
            );
            if d.different > MOST_PIXELS || d.mean > MOST_MEAN {
                bad.push(format!("{name} {view:?} vs Direct3D 12: {} pixels, mean {:.4}", d.different, d.mean));
            }
            // And the CPU reference: measured on the RTX 3060 Ti (2026-12-10), at worst 129 pixels
            // (the showcase) and a mean of 0.396 (the demo's cascades); about 10% over.
            let mut cpu = crate::render::Renderer::with_settings(W, H, s);
            cpu.render(&scene, &camera, TIME);
            let c = compare(cpu.pixels(), &b, W, 3);
            eprintln!("{name} {view:?}: {} pixels differ from the CPU, mean {:.4}", c.different, c.mean);
            if c.different > 142 || c.mean > 0.436 {
                bad.push(format!("{name} {view:?} vs the CPU: {} pixels, mean {:.4}", c.different, c.mean));
            }
            assert_eq!(vk.debug_messages(), Vec::<String>::new());
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
