//! `shot FILE.png --edit SCENE` and `bench --edit SCENE`: the studio drawn
//! without a window, from the default settings (never the person's own),
//! so the same command gives the same picture. `--frame OBJECT` selects an
//! object and frames it first. Each prints one JSON line.

use super::input::{Input, Key};
use super::prefs::Prefs;
use super::Studio;
use crate::cli::{Backend, Cli};
use crate::json::JsonLine;
use std::time::Instant;

/// The studio on `scene`, a few steps in (the UI has laid itself out), with `--frame`'s object selected.
fn open(scene: &str, cli: &Cli) -> Result<Studio, String> {
    let mut s = Studio::open(scene, super::UI_FILE, (cli.width, cli.height), Prefs::default())?;
    s.settings.view = cli.view;
    if let Some(name) = &cli.frame {
        if !s.doc.file.objects.iter().any(|o| &o.name == name) {
            return Err(format!("--frame: {scene} has no object called '{name}'"));
        }
        s.selected = vec![name.clone()];
        s.step(&Input { keys: vec![Key::Frame], ..Input::default() });
    }
    s.step(&Input::default());
    Ok(s)
}

fn settings(cli: &Cli) -> lumel::render::RenderSettings {
    lumel::render::RenderSettings {
        shadows: cli.shadows,
        antialias: cli.antialias,
        threads: cli.threads.unwrap_or_else(|| lumel::render::RenderSettings::default().threads),
        view: cli.view,
        boxes: false,
    }
}

pub fn shot(scene: &str, path: &str, cli: &Cli) -> Result<(), String> {
    let s = open(scene, cli)?;
    let mut glyphs = lumel::text::Glyphs::default();
    let start = Instant::now();
    let (w, h) = s.size;
    match cli.backend() {
        #[cfg(windows)]
        Backend::Gpu { software } => {
            let options = lumel::gpu::GpuOptions { software, debug: false };
            let mut gpu = lumel::gpu::GpuRenderer::headless(w, h, settings(cli), options)?;
            s.draw_gpu(&mut gpu, &mut glyphs)?;
            gpu.finish()?;
            lumel::png::save(path, w, h, &gpu.pixels()?)?;
        }
        _ => {
            let mut r = lumel::render::Renderer::with_settings(w, h, settings(cli));
            s.draw_cpu(&mut r, &mut glyphs);
            lumel::png::save(path, w, h, r.pixels())?;
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let line = JsonLine::start().str("command", "shot").str("file", path).str("studio", scene);
    println!("{}", line.int("width", w).int("height", h).num("ms", ms).finish());
    Ok(())
}

/// Steps and draws the studio `cli.frames` times (the UI laid out and drawn
/// each frame, the scene in the view), and prints the time per frame.
pub fn bench(scene: &str, cli: &Cli) -> Result<(), String> {
    let mut s = open(scene, cli)?;
    let mut glyphs = lumel::text::Glyphs::default();
    let (w, h) = s.size;
    let frames = cli.frames.max(1);
    let (mut step_ms, start);
    let backend;
    match cli.backend() {
        #[cfg(windows)]
        Backend::Gpu { software } => {
            backend = "gpu";
            let options = lumel::gpu::GpuOptions { software, debug: false };
            let mut gpu = lumel::gpu::GpuRenderer::headless(w, h, settings(cli), options)?;
            s.draw_gpu(&mut gpu, &mut glyphs)?;
            gpu.finish()?;
            (step_ms, start) = (0.0, Instant::now());
            for _ in 0..frames {
                let t = Instant::now();
                s.step(&Input::default());
                step_ms += t.elapsed().as_secs_f64() * 1000.0;
                s.draw_gpu(&mut gpu, &mut glyphs)?;
            }
            gpu.finish()?;
        }
        _ => {
            backend = "cpu";
            let mut r = lumel::render::Renderer::with_settings(w, h, settings(cli));
            (step_ms, start) = (0.0, Instant::now());
            for _ in 0..frames {
                let t = Instant::now();
                s.step(&Input::default());
                step_ms += t.elapsed().as_secs_f64() * 1000.0;
                s.draw_cpu(&mut r, &mut glyphs);
            }
        }
    }
    let per = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let line = JsonLine::start().str("command", "bench").str("studio", scene).str("backend", backend);
    let line = line.int("width", w).int("height", h).int("frames", frames);
    println!("{}", line.num("ms_per_frame", per).num("ms_step", step_ms / frames as f64).finish());
    Ok(())
}
