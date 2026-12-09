//! Every scene and run file in `scenes/` draws the same on Direct3D 12 as on
//! Direct3D 11, UI and text included: each scene's `shot` (its start camera,
//! its own UI), and each run's filmstrip (`play --film`, twelve frames of the
//! run with its UI, drawn on the card), and the studio editing four of them
//! (`shot --edit`). Pixels may differ by at most
//! [`TOLERANCE`] levels (the same shaders give the same bits; the limit is
//! the one `tests/gpu12.rs` uses against Direct3D 11). One `lumel batch` per
//! renderer, both at once. Only on a graphics card with Direct3D 12 (WARP's Direct3D 12
//! draws shadow edges a texel apart: `tests/gpu12.rs`). The studio's run
//! files (`scenes/studio/`) save no pictures, so they are not compared.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

const TOLERANCE: u8 = 3;
const SIZE: &str = "960x540";

/// The cases: (name, the command without its renderer and output).
fn cases() -> Vec<(String, String, &'static str)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir("scenes").unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let mut out = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let p = path.to_str().unwrap();
        if name == "area.scene" {
            continue; // Direct3D 11 draws its area lights as points: `tests/area_lights.rs` compares it with the processor
        }
        if name.ends_with(".scene") {
            out.push((name, format!("shot {{OUT}} --scene {p} --size {SIZE}"), "shot"));
        } else if name.ends_with("-run.txt") {
            out.push((name, format!("play {p} --film {{OUT}} --size {SIZE}"), "film"));
        }
    }
    // The studio editing a few scenes: its panels, text, icons and the view.
    for scene in ["demo", "lights", "ui-blocks", "city"] {
        let command = format!("shot {{OUT}} --edit scenes/{scene}.scene --size 1600x900");
        out.push((format!("{scene}.scene"), command, "studio"));
    }
    out
}

/// Runs every case on one renderer (`--gpu` or `--d3d12`) in batches, each
/// picture into `dir`. A batch stops at a line that fails (a run whose expect
/// line fails still draws its film first), so the next batch starts after it.
fn draw_all(cases: &[(String, String, &str)], renderer: &str, dir: &Path) {
    let lines: Vec<String> = (cases.iter().enumerate())
        .map(|(i, (_, command, _))| {
            let out = dir.join(format!("{i}{renderer}.png"));
            format!("{} {renderer}", command.replace("{OUT}", &format!("\"{}\"", out.display())))
        })
        .collect();
    let list = dir.join(format!("batch{renderer}.txt"));
    let (mut from, mut said) = (0, String::new());
    while from < lines.len() {
        std::fs::write(&list, lines[from..].join("\n")).unwrap();
        // Bounce light's probes on the processor in both, as `tests/gpu12.rs` does: the same
        // numbers in, the same bits out (the card's own tracer is held to it in `gpu12_bounce.rs`).
        let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
            .args(["batch", list.to_str().unwrap()])
            .env("LUMEL_BOUNCE_ON_PROCESSOR", "1")
            .output()
            .unwrap();
        if out.status.success() {
            break;
        }
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        let at = format!("batch{renderer}.txt:");
        let line: usize = (err.split(&at).nth(1).and_then(|r| r.split(':').next()).and_then(|n| n.parse().ok()))
            .unwrap_or_else(|| panic!("{renderer}: the batch failed without a line\n{err}"));
        said += &err;
        from += line;
    }
    for (i, (name, ..)) in cases.iter().enumerate() {
        let made = dir.join(format!("{i}{renderer}.png")).exists();
        assert!(made, "{name} {renderer}: no picture\n{said}");
    }
}

#[test]
fn every_scene_and_run_draws_the_same_on_direct3d_12_as_on_11() {
    match lumel::gpu12::D3d12Renderer::headless(16, 16, Default::default(), false) {
        Ok(gpu) if !gpu.software() => {}
        _ => {
            eprintln!("skipped: no graphics card with Direct3D 12 here");
            return;
        }
    }
    let dir = std::env::temp_dir().join(format!("lumel_gpu12_scenes_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases = cases();
    assert!(cases.len() > 60, "the scenes and runs were found: {}", cases.len());
    // Both at once: most of a run's time is its steps and waits, not the card.
    std::thread::scope(|s| {
        s.spawn(|| draw_all(&cases, "--gpu", &dir));
        draw_all(&cases, "--d3d12", &dir);
    });
    let mut failed = Vec::new();
    for (i, (name, _, kind)) in cases.iter().enumerate() {
        let load = |r: &str| lumel::png::load(dir.join(format!("{i}{r}.png")).to_str().unwrap()).unwrap();
        let (a, b) = (load("--gpu"), load("--d3d12"));
        let d = lumel::compare::compare(&a.pixels, &b.pixels, a.width, TOLERANCE);
        println!("{name} ({kind}): {} pixels differ, max {}", d.different, d.max);
        if d.different > 0 {
            failed.push(format!("{name} ({kind}): {} pixels, max {}, at {:?}", d.different, d.max, d.area));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failed.is_empty(), "drawn differently on Direct3D 12:\n{}", failed.join("\n"));
}
