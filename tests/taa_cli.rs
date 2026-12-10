//! Temporal anti-aliasing through the real binary: a shot through a
//! temporal camera draws frames before it to settle, and its `ms` is still
//! the time of its own frame.

use std::process::Command;

/// The number after `"key":` in one JSON line.
fn num(line: &str, key: &str) -> f64 {
    let at = line.find(&format!("\"{key}\":")).unwrap_or_else(|| panic!("no {key} in {line}")) + key.len() + 3;
    let end = line[at..].find([',', '}']).unwrap() + at;
    line[at..end].parse().unwrap()
}

#[test]
#[cfg(windows)]
fn bench_draws_a_scene_cameras_depth_of_field_on_the_card() {
    // A scene camera's film with depth of field, benched on the card (which film bench takes:
    // `headless.rs`'s own test).
    let dir = std::env::temp_dir().join(format!("lumel-taa-cli-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("dof.scene");
    let text = "lumel scene 1\nstart 0 1.6 6 look 0 1 0\ncamera eyes\n  mode first-person\n  depth-of-field on\n\
                object box\n  shape box\n  at 0 0.5 0\n";
    std::fs::write(&scene, text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["bench", "--scene", scene.to_str().unwrap(), "--size", "160x90", "--frames", "3", "--gpu", "--software"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("depth of field"), "Direct3D 12 draws it: {err}");
}

#[test]
fn a_temporal_shot_times_its_own_frame_not_the_warm_up() {
    let dir = std::env::temp_dir().join(format!("lumel-taa-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (scene, png) = (dir.join("taa.scene"), dir.join("taa.png"));
    let mut text = String::from(
        "lumel scene 1\nstart 0 1.6 6 look 0 1 0\ncamera eyes\n  mode first-person\n  anti-aliasing taa\n",
    );
    for i in 0..6 {
        text += &format!(
            "object box {i}\n  shape box\n  at {} 0.5 {}\n  turn 0 {} 0\n",
            i as f32 - 2.5,
            -(i % 2) as f32,
            i * 15
        );
    }
    std::fs::write(&scene, text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["shot", png.to_str().unwrap(), "--scene", scene.to_str().unwrap(), "--size", "480x270"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let line = String::from_utf8(out.stdout).unwrap();
    let passes: f64 = ["ms_shadow", "ms_geometry", "ms_pixels", "ms_post"].iter().map(|k| num(&line, k)).sum();
    // The 7 warm-up frames each take about as long as the passes: timed with them, ms was about 8 times.
    let ms = num(&line, "ms");
    assert!(ms < passes * 2.0 + 10.0, "{ms} ms for a frame whose passes took {passes} ms: {line}");
}
