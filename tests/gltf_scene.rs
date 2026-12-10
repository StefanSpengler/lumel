//! `scenes/models.scene` and its glTF models (`scenes/models/`, made by
//! `src/gltf/examples.rs`): it checks clean, both renderers draw the textured
//! multi-material models the same, the gizmo faces the way glTF says (red
//! +X to the right, green +Y up, blue +Z toward a camera in front), and a
//! property set on a model object reaches every drawn part.

use lumel::camera::Camera;
use lumel::math::{Vec3, Vec4};
use lumel::render::{RenderSettings, Renderer};
use lumel::scene_file::read;
use std::path::Path;

const W: usize = 320;
const H: usize = 180;

fn cpu() -> Renderer {
    Renderer::with_settings(W, H, RenderSettings { threads: 4, ..RenderSettings::default() })
}

#[test]
fn the_models_scene_checks_clean_and_draws_the_same_on_both_renderers() {
    let (scene_file, problems) = read("scenes/models.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let scene = scene_file.build(Path::new("scenes")).unwrap();
    assert_eq!(scene.textures.len(), 2, "the gizmo's F and the crate's JPEG, once for all four crates");
    let camera = scene_file.start_camera();
    let mut cpu = cpu();
    cpu.render(&scene, &camera, 1.0);
    #[cfg(windows)]
    {
        let mut gpu = lumel::gpu12::D3d12Renderer::headless(W, H, cpu.settings, false).unwrap();
        gpu.render(&scene, &camera, 1.0).unwrap();
        let d = lumel::compare::compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        println!("{}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
        // Measured on the RTX 3060 Ti (2026-12-10): 64 pixels, a mean of 0.047; about 10% over.
        assert!(d.different <= 71 && d.mean <= 0.052, "{} pixels differ, mean {}", d.different, d.mean);
    }
}

/// The pixel where world point `p` lands, through `camera`.
fn pixel(camera: &Camera, p: Vec3) -> (usize, usize) {
    let clip = (camera.projection(W as f32 / H as f32) * camera.view()).transform(Vec4::point(p));
    let (x, y) = (clip.x / clip.w, clip.y / clip.w);
    (((x + 1.0) * 0.5 * W as f32) as usize, ((1.0 - y) * 0.5 * H as f32) as usize)
}

#[test]
fn the_gizmo_faces_the_way_gltf_says() {
    let (scene_file, _) = read("scenes/models.scene").unwrap();
    let scene = scene_file.build(Path::new("scenes")).unwrap();
    // In front of the model (glTF's front is +Z), a little right and above.
    let camera = Camera::new(Vec3::new(0.8, 1.6, 3.2)).looking_at(Vec3::new(0.3, 1.1, 0.0));
    let mut cpu = cpu();
    cpu.render(&scene, &camera, 0.0);
    let at = |p: Vec3| {
        let (x, y) = pixel(&camera, p);
        let c = cpu.pixels()[y * W + x];
        [(c >> 16 & 255) as i32, (c >> 8 & 255) as i32, (c & 255) as i32]
    };
    let gizmo = Vec3::new(0.0, 0.9, 0.0);
    let red = at(gizmo + Vec3::new(1.1, 0.0, 0.0));
    let green = at(gizmo + Vec3::new(0.0, 1.1, 0.0));
    let blue = at(gizmo + Vec3::new(0.0, 0.0, 0.8));
    assert!(red[0] > red[1] + 60 && red[0] > red[2] + 60, "the +X arm is red: {red:?}");
    assert!(green[1] > green[0] + 40 && green[1] > green[2] + 40, "the +Y arm is green: {green:?}");
    assert!(blue[2] > blue[0] + 40 && blue[2] > blue[1] + 20, "the +Z arm is blue: {blue:?}");
    let (rx, _) = pixel(&camera, gizmo + Vec3::new(1.1, 0.0, 0.0));
    let (_, gy) = pixel(&camera, gizmo + Vec3::new(0.0, 1.1, 0.0));
    let (cx, cy) = pixel(&camera, gizmo);
    assert!(rx > cx && gy < cy, "red is to the right of the centre, green above it");
}

#[test]
fn a_property_set_on_a_model_reaches_every_drawn_part() {
    use lumel::control::command::Command;
    let (scene_file, _) = read("scenes/models.scene").unwrap();
    let mut game = lumel::game::Game::from_scene_file(&scene_file, Path::new("scenes")).unwrap();
    let parts = |game: &lumel::game::Game, name: &str| -> Vec<lumel::scene::Object> {
        let scene = game.scene();
        let i = scene.find(name).unwrap();
        let count = scene.parts_of(scene.objects[i].mesh).len();
        scene.objects[i + 1..=i + count].to_vec()
    };
    assert_eq!(parts(&game, "gizmo").len(), 4, "white, red, green and blue");
    game.run(&Command::parse_line("set object gizmo color 0.5 0.5 0.5").unwrap()).unwrap();
    game.run(&Command::parse_line("set object gizmo at 3 1 0").unwrap()).unwrap();
    for part in parts(&game, "gizmo") {
        assert_eq!(part.position, Vec3::new(3.0, 1.0, 0.0), "every part moved with it");
        assert!(
            part.material.color.x <= 0.5 && part.material.color.y <= 0.5,
            "every part is tinted: {:?}",
            part.material.color
        );
    }
    let red = parts(&game, "gizmo")[1].material.color;
    assert!((red.x - 0.425).abs() < 1e-5, "red 0.85 times the tint 0.5: {red:?}");
}
