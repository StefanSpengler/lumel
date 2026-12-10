//! `scenes/textured.scene` and its images: the PNGs in `scenes/` are the
//! textured world's images made in code (`lumel::demo::images`), saved by
//! this test (`UPDATE_PICTURES=1` writes them again), and the scene draws
//! them on both renderers, with its missing image as the magenta checker.

use lumel::render::{RenderSettings, Renderer};
use lumel::scene_file::read;
use std::path::Path;

const NAMES: [&str; 4] = ["bricks", "planks", "tiles", "rings"];

#[test]
fn the_scene_images_are_the_generated_ones() {
    for (name, texture) in NAMES.iter().zip(lumel::demo::images()) {
        let m = &texture.mips[0];
        let png = lumel::png::encode_rgba(m.width, m.height, &m.texels);
        let path = format!("scenes/{name}.png");
        if std::env::var_os("UPDATE_PICTURES").is_some() {
            std::fs::write(&path, &png).unwrap();
        }
        let on_disk = std::fs::read(&path).unwrap_or_default();
        assert!(on_disk == png, "{path} differs from the generator; run with UPDATE_PICTURES=1 to write it");
        // Read back through the import step, it is the same picture.
        let imported = lumel::texture::import::import(&on_disk).unwrap();
        assert_eq!(imported.mips[0], *m, "{path}");
    }
}

#[test]
fn the_textured_scene_shows_its_images_and_the_missing_checker() {
    let (scene_file, problems) = read("scenes/textured.scene").unwrap();
    let kinds: Vec<_> = problems.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, ["missing_texture"], "only the image missing on purpose");
    let scene = scene_file.build(Path::new("scenes")).unwrap();
    assert_eq!(scene.textures.len(), 5, "four images and the missing one, each once");
    assert_eq!(scene.textures.iter().filter(|t| t.mips.is_empty()).count(), 1);
    let mut cpu = Renderer::with_settings(320, 180, RenderSettings { threads: 4, ..RenderSettings::default() });
    let camera = scene_file.start_camera();
    cpu.render(&scene, &camera, 1.0);
    let magenta = cpu.pixels().iter().filter(|&&p| {
        let (r, g, b) = (p >> 16 & 255, p >> 8 & 255, p & 255);
        r > 120 && b > 120 && g < r / 3
    });
    assert!(magenta.count() > 50, "the missing image shows as magenta");

    #[cfg(windows)]
    {
        let mut gpu = lumel::gpu12::D3d12Renderer::headless(320, 180, cpu.settings, false).unwrap();
        gpu.render(&scene, &camera, 1.0).unwrap();
        let d = lumel::compare::compare(cpu.pixels(), &gpu.pixels().unwrap(), 320, 3);
        println!("{}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
        // Measured on the RTX 3060 Ti (2026-12-10): 75 pixels, a mean of 0.112; about 10% over.
        assert!(d.different <= 83 && d.mean <= 0.124, "{} pixels differ, mean {}", d.different, d.mean);
    }
}
