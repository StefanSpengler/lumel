//! Runs the real binary the way a script would. The key lists below are the
//! JSON output that `shot` and `bench` promise (see README.md); change them
//! only on purpose, together with the README.

use std::process::Command;

const SHOT_KEYS: [&str; 21] = [
    "command",
    "file",
    "width",
    "height",
    "threads",
    "shadows",
    "antialias",
    "view",
    "boxes",
    "time",
    "camera",
    "looking",
    "warnings",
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

/// The top-level keys of a one-line JSON object, in order. Skips whatever is
/// inside nested arrays, objects and strings.
fn json_keys(line: &str) -> Vec<String> {
    let (mut keys, mut depth, mut in_string, mut escaped) = (Vec::new(), 0, false, false);
    let mut current = String::new();
    let mut expecting_key = false;
    for c in line.trim().chars() {
        if in_string {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ if depth == 1 && expecting_key => current.push(c),
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' | '[' => {
                depth += 1;
                expecting_key = depth == 1;
            }
            '}' | ']' => depth -= 1,
            ',' if depth == 1 => expecting_key = true,
            ':' if depth == 1 && expecting_key => {
                keys.push(std::mem::take(&mut current));
                expecting_key = false;
            }
            _ => {}
        }
    }
    keys
}

#[test]
fn json_keys_skips_nested_values() {
    assert_eq!(json_keys(r#"{"a":[1,{"x":2}],"b":"c,d:e","f":{"g":1}}"#), ["a", "b", "f"]);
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
fn doctor_finds_nothing_in_the_demo_and_explains_what_it_finds() {
    let out = rust3d(&["doctor"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), ["command", "time", "camera", "objects", "problems", "warnings"]);
    assert!(stdout.contains(r#""problems":0,"warnings":[]"#), "{stdout}");

    // From 1 km away most objects are beyond the camera's far limit.
    let out = rust3d(&["doctor", "--camera", "0,1,1000"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#"{"kind":"too_far","object":0,"name":"orange cube","problem":"#), "{stdout}");
}

#[test]
fn shot_counts_warnings_and_tells_a_person_on_stderr() {
    let path = std::env::temp_dir().join(format!("rust3d_cli_warn_{}.png", std::process::id()));
    let out = rust3d(&["shot", path.to_str().unwrap(), "--size", "32x18", "--camera", "0,1,1000"]);
    std::fs::remove_file(&path).ok();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains(r#""warnings":0"#), "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("warning: orange cube is"));
}

#[test]
fn frame_points_the_camera_at_an_object_by_name() {
    let out = rust3d(&["inspect", "--size", "160x90", "--frame", "GOLD RING", "--pixel", "80,45", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""name":"gold ring","visible_pixels":"#), "{stdout}");
    let ring = stdout.split(r#""name":"gold ring","#).nth(1).unwrap();
    assert!(ring.contains(r#""blocked":0.0"#), "the framed ring is not hidden: {ring}");

    let out = rust3d(&["shot", "x.png", "--frame", "teapot"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no object 'teapot'") && stderr.contains("1 red sphere"), "{stderr}");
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
