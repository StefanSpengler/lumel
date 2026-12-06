//! Runs the real binary the way a script would. The key lists below are the
//! JSON output that `shot` and `bench` promise (see README.md); change them
//! only on purpose, together with the README.

use std::process::Command;

const SHOT_KEYS: [&str; 17] = [
    "command",
    "file",
    "width",
    "height",
    "threads",
    "shadows",
    "antialias",
    "view",
    "boxes",
    "triangles",
    "on_screen",
    "pixels_shaded",
    "ms",
    "ms_shadow",
    "ms_geometry",
    "ms_pixels",
    "ms_post",
];

const BENCH_KEYS: [&str; 16] = [
    "command",
    "frames",
    "width",
    "height",
    "threads",
    "shadows",
    "antialias",
    "view",
    "boxes",
    "triangles",
    "ms_per_frame",
    "fps",
    "ms_shadow",
    "ms_geometry",
    "ms_pixels",
    "ms_post",
];

fn rust3d(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rust3d")).args(args).output().expect("binary runs")
}

/// The keys of a flat one-line JSON object, in order.
fn json_keys(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .split(',')
        .map(|pair| pair.split(':').next().unwrap().trim_matches('"').to_string())
        .collect()
}

#[test]
fn shot_writes_a_png_and_prints_one_json_line() {
    let path = std::env::temp_dir().join(format!("rust3d_cli_test_{}.png", std::process::id()));
    let out = rust3d(&["shot", path.to_str().unwrap(), "--size", "64x36", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), SHOT_KEYS);
    for field in ["\"command\":\"shot\"", "\"width\":64", "\"height\":36", "\"threads\":2"] {
        assert!(stdout.contains(field), "missing {field} in {stdout}");
    }
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn bench_prints_speed_as_one_json_line() {
    let out = rust3d(&["bench", "--frames", "2", "--size", "64x36"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), BENCH_KEYS);
}

#[test]
fn inspect_reports_every_object_and_the_pixel_asked_for() {
    let out = rust3d(&["inspect", "--size", "160x90", "--pixel", "80,45", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert!(stdout.starts_with(r#"{"command":"inspect","width":160,"#), "{stdout}");
    assert_eq!(stdout.matches(r#""visible_pixels":"#).count(), 25, "one report per demo object");
    assert!(stdout.contains(r#""pixel":{"x":80,"y":45,"object":1,"name":"red sphere","#), "{stdout}");
}

#[test]
fn bad_arguments_exit_with_code_2_and_show_usage() {
    let out = rust3d(&["--size", "huge"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("WIDTHxHEIGHT") && stderr.contains("usage:"), "{stderr}");
}

#[test]
fn missing_obj_file_exits_with_code_1() {
    let out = rust3d(&["shot", "x.png", "--obj", "does-not-exist.obj"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't read"));
}
