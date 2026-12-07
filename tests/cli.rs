//! Runs the real binary the way a script would. The key lists below are the
//! JSON output that `shot` and `bench` promise (see README.md); change them
//! only on purpose, together with the README.

use std::process::Command;

const SHOT_KEYS: [&str; 23] = [
    "command",
    "file",
    "width",
    "height",
    "renderer",
    "adapter",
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

const BENCH_KEYS: [&str; 22] = [
    "command",
    "frames",
    "width",
    "height",
    "renderer",
    "adapter",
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
    "cpu_ms_per_frame",
    "wall_ms_per_frame",
    "scene",
    "objects",
];

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("binary runs")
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
    let path = std::env::temp_dir().join(format!("lumel_cli_test_{}.png", std::process::id()));
    let out = lumel(&["shot", path.to_str().unwrap(), "--size", "64x36", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), SHOT_KEYS);
    for field in
        ["\"command\":\"shot\"", "\"width\":64", "\"height\":36", r#""renderer":"cpu","adapter":null"#, "\"threads\":2"]
    {
        assert!(stdout.contains(field), "missing {field} in {stdout}");
    }
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn bench_prints_speed_as_one_json_line() {
    let out = lumel(&["bench", "--frames", "2", "--size", "64x36"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), BENCH_KEYS);
}

#[cfg(windows)]
#[test]
fn shot_and_bench_on_the_graphics_card_print_the_same_keys() {
    let path = TempFile::new("gpu.png");
    let out = lumel(&["shot", path.path(), "--size", "64x36", "--gpu"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(json_keys(&stdout), SHOT_KEYS);
    assert!(stdout.contains(r#""renderer":"gpu","adapter":""#), "{stdout}");
    assert!(stdout.contains(r#""on_screen":null,"pixels_shaded":null"#), "the card doesn't count these: {stdout}");
    assert_eq!(&std::fs::read(&path.0).unwrap()[..8], b"\x89PNG\r\n\x1a\n");

    let out = lumel(&["bench", "--frames", "2", "--size", "64x36", "--software"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(json_keys(&stdout), BENCH_KEYS);
    assert!(stdout.contains(r#""renderer":"gpu","adapter":"Microsoft Basic Render Driver""#), "{stdout}");
}

#[test]
fn a_big_world_keeps_stderr_short_but_counts_every_warning() {
    // 2,000 stress objects: most lie outside the sun's shadow box, each one a warning.
    let path = TempFile::new("crowd.png");
    let out = lumel(&["shot", path.path(), "--size", "32x18", "--scene", "stress", "--objects", "2000"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.lines().count() <= 20, "{} lines on stderr", stderr.lines().count());
    let summary = stderr.lines().find(|l| l.contains("more outside_shadow_area warnings")).expect("a summary line");
    let more: usize = summary.split_whitespace().nth(3).unwrap().parse().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let count: usize = stdout.split(r#""warnings":"#).nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!(count > 1_000 && more == count - 3, "the JSON still counts all {count}; {summary}");
}

#[test]
fn the_stress_world_draws_and_benches_on_both_renderers() {
    let path = TempFile::new("stress.png");
    let mut runs = vec![vec!["bench", "--frames", "2", "--size", "64x36", "--scene", "stress", "--objects", "300"]];
    runs.push(vec!["shot", path.path(), "--size", "64x36", "--scene", "stress", "--objects", "300"]);
    if cfg!(windows) {
        let gpu: Vec<Vec<&str>> = runs.iter().map(|r| [&r[..], &["--gpu"]].concat()).collect();
        runs.extend(gpu);
    }
    for args in runs {
        let out = lumel(&args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        if args[0] == "bench" {
            assert_eq!(json_keys(&stdout), BENCH_KEYS);
            assert!(stdout.contains(r#""scene":"stress","objects":301}"#), "300 objects and the floor: {stdout}");
            assert!(!stdout.contains(r#""cpu_ms_per_frame":null"#) || !cfg!(windows), "{stdout}");
        } else {
            assert_eq!(json_keys(&stdout), SHOT_KEYS);
        }
    }
}

#[test]
fn inspect_reports_every_object_and_the_pixel_asked_for() {
    let out = lumel(&["inspect", "--size", "160x90", "--pixel", "80,45", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert!(stdout.starts_with(r#"{"command":"inspect","width":160,"#), "{stdout}");
    assert_eq!(stdout.matches(r#""visible_pixels":"#).count(), 25, "one report per demo object");
    assert!(stdout.contains(r#""pixel":{"x":80,"y":45,"object":1,"name":"red sphere","#), "{stdout}");
}

#[test]
fn doctor_finds_nothing_in_the_demo_and_explains_what_it_finds() {
    let out = lumel(&["doctor"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), ["command", "time", "camera", "objects", "problems", "warnings"]);
    assert!(stdout.contains(r#""problems":0,"warnings":[]"#), "{stdout}");

    // From 1 km away most objects are beyond the camera's far limit.
    let out = lumel(&["doctor", "--camera", "0,1,1000"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#"{"kind":"too_far","object":0,"name":"orange cube","problem":"#), "{stdout}");
}

#[test]
fn shot_counts_warnings_and_tells_a_person_on_stderr() {
    let path = std::env::temp_dir().join(format!("lumel_cli_warn_{}.png", std::process::id()));
    let out = lumel(&["shot", path.to_str().unwrap(), "--size", "32x18", "--camera", "0,1,1000"]);
    std::fs::remove_file(&path).ok();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains(r#""warnings":0"#), "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("warning: orange cube is"));
}

#[test]
fn frame_points_the_camera_at_an_object_by_name() {
    let out = lumel(&["inspect", "--size", "160x90", "--frame", "GOLD RING", "--pixel", "80,45", "--threads", "2"]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""name":"gold ring","visible_pixels":"#), "{stdout}");
    let ring = stdout.split(r#""name":"gold ring","#).nth(1).unwrap();
    assert!(ring.contains(r#""blocked":0.0"#), "the framed ring is not hidden: {ring}");

    let out = lumel(&["shot", "x.png", "--frame", "teapot"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no object 'teapot'") && stderr.contains("1 red sphere"), "{stderr}");
}

/// A file in the temp folder, unique to this test run, removed when dropped.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        TempFile(std::env::temp_dir().join(format!("lumel_{}_{name}", std::process::id())))
    }
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

#[test]
fn play_replays_a_script_exactly_with_a_trace_and_a_film() {
    let script = TempFile::new("fly.txt");
    std::fs::write(
        &script.0,
        "# fly forward, look around\nhold W 30\nturn 90 0 30\nhold W Shift 30\npress V\nwait 2\n",
    )
    .unwrap();
    let mut runs = Vec::new();
    for run in 0..2 {
        let (trace, film) = (TempFile::new(&format!("trace{run}.jsonl")), TempFile::new(&format!("film{run}.png")));
        let args = ["play", script.path(), "--trace", trace.path(), "--film", film.path(), "--size", "320x180"];
        let out = lumel(&args);
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
        let keys = ["command", "script", "frames", "seconds", "start", "end", "looking", "travelled", "trace", "film"];
        assert_eq!(json_keys(&stdout), [&keys[..], &["problems", "flags"]].concat());
        assert!(stdout.contains(r#""frames":92,"seconds":1.53,"#), "{stdout}");
        let trace_text = std::fs::read_to_string(&trace.0).unwrap();
        assert_eq!(trace_text.lines().count(), 93, "one line per frame, the start included");
        assert!(trace_text.lines().nth(61).unwrap().contains(r#""keys":["W","Shift"],"pressed":[]"#));
        assert!(trace_text.lines().nth(91).unwrap().contains(r#""keys":[],"pressed":["V"]"#));
        // The two runs write to different files; everything else must match.
        let json_path = |f: &TempFile| f.path().replace('\\', "\\\\");
        let stdout = stdout.replace(&json_path(&trace), "TRACE").replace(&json_path(&film), "FILM");
        runs.push((stdout, trace_text, std::fs::read(&film.0).unwrap()));
    }
    assert!(runs[0] == runs[1], "the same script gives the same result every time");
}

#[test]
fn play_replays_a_script_in_the_world_it_names() {
    let trace_of = |text: &str, extra: &[&str]| {
        let (script, trace) = (TempFile::new("world.txt"), TempFile::new("world.jsonl"));
        std::fs::write(&script.0, text).unwrap();
        let out = lumel(&[&["play", script.path(), "--trace", trace.path()], extra].concat());
        assert!(out.status.success(), "{text}: {}", String::from_utf8_lossy(&out.stderr));
        std::fs::read_to_string(&trace.0).unwrap()
    };
    let flight = "hold W 30\n";
    let demo = trace_of(flight, &[]);
    let stress = trace_of(&format!("world stress 300\n{flight}"), &[]);
    assert_ne!(stress, demo, "the stress world starts from its own camera");
    assert_eq!(
        trace_of(flight, &["--scene", "stress", "--objects", "300"]),
        stress,
        "--scene for a script without one"
    );
    assert_eq!(trace_of(&format!("world demo\n{flight}"), &[]), demo);

    let script = TempFile::new("mismatch.txt");
    std::fs::write(&script.0, format!("world stress 300\n{flight}")).unwrap();
    let out = lumel(&["play", script.path(), "--scene", "stress", "--objects", "5"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("doesn't match the script"));
}

#[test]
fn play_flags_flying_through_the_floor_and_names_bad_lines() {
    let script = TempFile::new("down.txt");
    std::fs::write(&script.0, "hold Q 60\n").unwrap();
    let out = lumel(&["play", script.path()]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""kind":"through","object":24,"name":"floor","#), "{stdout}");

    std::fs::write(&script.0, "wait 5\nhold W forever\n").unwrap();
    let out = lumel(&["play", script.path()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 2: hold needs a whole number"));
}

#[test]
fn diff_says_how_two_pictures_differ_and_draws_where() {
    let (a, b, red) = (TempFile::new("a.png"), TempFile::new("b.png"), TempFile::new("red.png"));
    for (file, time) in [(&a, "1"), (&b, "1.05")] {
        assert!(lumel(&["shot", file.path(), "--size", "160x90", "--time", time]).status.success());
    }
    let out = lumel(&["diff", a.path(), a.path()]);
    assert!(String::from_utf8(out.stdout).unwrap().contains(r#""same":true,"different":0,"#));

    let out = lumel(&["diff", a.path(), b.path(), "--out", red.path()]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let keys =
        ["command", "a", "b", "width", "height", "tolerance", "same", "different", "percent", "max", "mean", "area"];
    assert_eq!(json_keys(&stdout), [&keys[..], &["out"]].concat());
    assert!(stdout.contains(r#""same":false"#), "the objects spin between the two times: {stdout}");
    assert_eq!(&std::fs::read(&red.0).unwrap()[..4], b"\x89PNG");

    let small = TempFile::new("small.png");
    assert!(lumel(&["shot", small.path(), "--size", "16x9"]).status.success());
    let out = lumel(&["diff", a.path(), small.path()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("is 160x90 but"));
}

#[test]
fn bad_arguments_exit_with_code_2_and_show_usage() {
    let out = lumel(&["--size", "huge"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("WIDTHxHEIGHT") && stderr.contains("usage:"), "{stderr}");
}

#[test]
fn missing_obj_file_exits_with_code_1() {
    let out = lumel(&["shot", "x.png", "--obj", "does-not-exist.obj"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't read"));
}
