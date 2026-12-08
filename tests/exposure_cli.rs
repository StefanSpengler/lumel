//! The film example through the real binary, as an agent uses it:
//! `scenes/exposure.scene` checks clean, `exposure-run.txt` passes its
//! expects, and its film (auto exposure adapting from frame to frame) is the
//! same picture twice; a shot through an auto-exposed camera is brighter in
//! the dark room than the same camera without it.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn temp(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("lumel-exposure-cli-{}-{name}", std::process::id()));
    path.to_string_lossy().into_owned()
}

#[test]
fn the_exposure_run_adapts_the_same_way_twice() {
    let out = stdout(&lumel(&["check", "scenes/exposure.scene"]));
    assert!(out.contains(r#""errors":0,"warnings":0"#), "exposure.scene checks clean: {out}");
    let mut films = Vec::new();
    for run in 0..2 {
        let film = temp(&format!("film{run}.png"));
        let out = stdout(&lumel(&["play", "scenes/exposure-run.txt", "--film", &film]));
        assert!(out.contains(r#""expects":8,"expects_failed":0"#), "{out}");
        films.push(std::fs::read(&film).unwrap());
        let _ = std::fs::remove_file(&film);
    }
    assert!(films[0] == films[1], "the same run gives the same film, auto exposure and all");
}

#[test]
fn a_shot_inside_through_the_auto_exposed_camera_is_brighter() {
    // A closed room (a hollow box: six slabs), through the scene's own
    // first-person camera with auto exposure on (snapped), and without it.
    let mut fixed = String::from(
        "lumel scene 1\nstart 0 1.6 0 0 0\nsun-brightness 3\nambient-brightness 0.05\n\
         camera eyes\n  mode first-person\n  auto-exposure on\n",
    );
    for (i, (at, size)) in [
        ("0 -0.25 0", "8 0.5 8"),
        ("0 3.75 0", "8 0.5 8"),
        ("-4 1.75 0", "0.5 4 8"),
        ("4 1.75 0", "0.5 4 8"),
        ("0 1.75 -4", "8 4 0.5"),
        ("0 1.75 4", "8 4 0.5"),
    ]
    .iter()
    .enumerate()
    {
        fixed += &format!("object slab {i}\n  shape box\n  at {at}\n  size {size}\n  color 0.8 0.74 0.66\n");
    }
    let fixed = fixed.as_str();
    let auto = brightness("auto", fixed);
    let plain = brightness("plain", &fixed.replace("  auto-exposure on\n", ""));
    assert!(auto > plain * 2, "auto exposure opens up the dark room: {auto} vs {plain}");
}

/// The summed green of a small shot of `scene_text` through its live camera.
fn brightness(name: &str, scene_text: &str) -> u64 {
    let (scene, png) = (temp(&format!("{name}.scene")), temp(&format!("{name}.png")));
    std::fs::write(&scene, scene_text).unwrap();
    stdout(&lumel(&["shot", &png, "--scene", &scene, "--size", "64x36"]));
    let image = lumel::png::load(&png).unwrap();
    let _ = (std::fs::remove_file(&scene), std::fs::remove_file(&png));
    assert_eq!((image.width, image.height), (64, 36));
    image.pixels.iter().map(|p| ((p >> 8) & 0xff) as u64).sum()
}
