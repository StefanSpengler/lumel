//! Every scene and run file in `scenes/` draws on Direct3D 12 as the CPU
//! reference draws it, UI and text included: each scene's `shot` (its start
//! camera, its own UI), and each run's filmstrip (`play --film`, twelve
//! frames of the run with its UI), and the studio editing four of them
//! (`shot --edit`). Against the CPU: at most [`MOST`] of the pixels off by
//! more than [`TOLERANCE`] levels, a mean under [`MEAN`]. And each drawn
//! again at half the size (to keep the saved pictures small) against what
//! the card drew before (`saved/mod.rs`): no pixel more than 3 levels off,
//! the check Direct3D 11 did until it was retired. One `lumel batch` per
//! renderer and size, all at once. Only on a graphics card with Direct3D 12.
//! The studio's run files (`scenes/studio/`) save no pictures, so they are
//! not compared.

#![cfg(windows)]

#[path = "saved/mod.rs"]
mod saved;

use std::path::{Path, PathBuf};
use std::process::Command;

const TOLERANCE: u8 = 3;
/// The worst against the CPU on the RTX 3060 Ti (2026-12-10), with 10% over: `showcase.scene`'s
/// shot, 0.438% of its pixels; a mean of 0.276 (`camera-blocks.scene`'s shot). Both renderers
/// draw the same input the same way every time, so this moves only when a picture does.
const MOST: f64 = 0.0048;
const MEAN: f64 = 0.30;
const SIZE: &str = "960x540";

/// Known differences from the CPU, each capped just above what it measures:
/// (name, kind, most share of pixels). `camera-blocks.scene`: its floor's
/// front face lies exactly on a checker line (z = 10, tiles of 2), so each
/// renderer's rounding of the position picks either tile per pixel: noise on
/// both, different noise (5,684 pixels, 1.10%; the same on Direct3D 11).
/// Gone once the checker is read just inside the surface.
const KNOWN: [(&str, &str, f64); 1] = [("camera-blocks.scene", "shot", 0.012)];

/// The cases: (name, the command without its renderer and output).
fn cases() -> Vec<(String, String, &'static str)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir("scenes").unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let mut out = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let p = path.to_str().unwrap();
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

/// Runs every case on one renderer (`--gpu`, or `--cpu`: no flag), at half
/// the size with `half`, in batches, each picture into `dir`. A batch stops at
/// a line that fails (a run whose expect line fails still draws its film
/// first), so the next batch starts after it.
fn draw_all(cases: &[(String, String, &str)], (renderer, half): (&str, bool), dir: &Path) {
    let flag = if renderer == "--cpu" { "" } else { renderer };
    let label = format!("{renderer}{}", if half { "-half" } else { "" });
    let lines: Vec<String> = (cases.iter().enumerate())
        .map(|(i, (_, command, _))| {
            let out = dir.join(format!("{i}{label}.png"));
            let command = match half {
                true => command.replace(SIZE, "480x270").replace("1600x900", "800x450"),
                false => command.clone(),
            };
            format!("{} {flag}", command.replace("{OUT}", &format!("\"{}\"", out.display())))
        })
        .collect();
    let list = dir.join(format!("batch{label}.txt"));
    let (mut from, mut said) = (0, String::new());
    while from < lines.len() {
        std::fs::write(&list, lines[from..].join("\n")).unwrap();
        // Bounce light's probes on the processor in both, as `tests/gpu12.rs` does: the same
        // numbers in, the same bits out (the card's own tracer is held to it in `gpu12_bounce.rs`).
        let mut batch = Command::new(env!("CARGO_BIN_EXE_lumel"));
        batch.args(["batch", list.to_str().unwrap()]).env("LUMEL_BOUNCE_ON_PROCESSOR", "1");
        if renderer == "--gpu" {
            // The card is here (checked first): a line that would draw on the processor or WARP fails.
            batch.env("LUMEL_EXPECT_GPU", "1");
        }
        let out = batch.output().unwrap();
        if out.status.success() {
            break;
        }
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        let at = format!("batch{label}.txt:");
        let line: usize = (err.split(&at).nth(1).and_then(|r| r.split(':').next()).and_then(|n| n.parse().ok()))
            .unwrap_or_else(|| panic!("{label}: the batch failed without a line\n{err}"));
        said += &err;
        from += line;
    }
    for (i, (name, ..)) in cases.iter().enumerate() {
        let made = dir.join(format!("{i}{label}.png")).exists();
        assert!(made, "{name} {label}: no picture\n{said}");
    }
}

#[test]
fn every_scene_and_run_draws_on_direct3d_12_as_on_the_cpu_and_as_before() {
    let adapter = match lumel::gpu12::D3d12Renderer::headless(16, 16, Default::default(), false) {
        Ok(gpu) if !gpu.software() => gpu.adapter().to_string(),
        _ => {
            eprintln!("skipped: no graphics card with Direct3D 12 here");
            return;
        }
    };
    let dir = std::env::temp_dir().join(format!("lumel_gpu12_scenes_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases = cases();
    assert!(cases.len() > 60, "the scenes and runs were found: {}", cases.len());
    // All at once: most of a run's time is its steps and waits, not the card.
    std::thread::scope(|s| {
        s.spawn(|| draw_all(&cases, ("--cpu", false), &dir));
        s.spawn(|| draw_all(&cases, ("--gpu", true), &dir));
        draw_all(&cases, ("--gpu", false), &dir);
    });
    let (mut failed, mut changed) = (Vec::new(), Vec::new());
    for (i, (name, _, kind)) in cases.iter().enumerate() {
        let load = |r: &str| lumel::png::load(dir.join(format!("{i}{r}.png")).to_str().unwrap()).unwrap();
        let (a, b) = (load("--cpu"), load("--gpu"));
        let d = lumel::compare::compare(&a.pixels, &b.pixels, a.width, TOLERANCE);
        let share = d.different as f64 / a.pixels.len() as f64;
        println!("{name} ({kind}): {:.3}% of pixels differ, mean {:.3}, max {}", share * 100.0, d.mean, d.max);
        let most = KNOWN.iter().find(|k| k.0 == name.as_str() && k.1 == *kind).map_or(MOST, |k| k.2);
        if share > most || d.mean > MEAN {
            failed.push(format!("{name} ({kind}): {} pixels, mean {:.3}, at {:?}", d.different, d.mean, d.area));
        }
        let half = load("--gpu-half");
        changed.extend(saved::CARD.check(&adapter, &format!("scenes-{name}-{kind}"), &half.pixels, half.width).err());
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failed.is_empty(), "drawn differently on Direct3D 12:\n{}", failed.join("\n"));
    saved::assert_none(&changed, "gpu12_scenes");
}
