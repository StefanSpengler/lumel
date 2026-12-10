//! Runs the real binary the way a script would. The key lists below are the
//! JSON output that `shot` and `bench` promise (see `src/json.rs` and
//! docs/guide.md); change them only on purpose, together with those.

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

const BENCH_KEYS: [&str; 38] = [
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
    "ms_step",
    "startup_ms",
    "working_set_mb",
    "peak_working_set_mb",
    "private_mb",
    "handles",
    "gpu_memory_mb",
    "frame_ms_p50",
    "frame_ms_p99",
    "frame_ms_worst",
    "worst_frame",
    "worst_step_ms",
    "worst_draw_ms",
    "worst_gpu_ms",
    "worst_busy_ms",
    "worst_cause",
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

#[test]
fn bench_and_play_write_every_frames_times_when_asked() {
    let times = TempFile::new("frame_times.txt");
    let out = lumel(&["bench", "--frames", "5", "--size", "64x36", "--times", times.path()]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(&times.0).unwrap();
    assert_eq!(text.lines().next(), Some("frame step_ms draw_ms gpu_ms busy_ms load"));
    let frames: Vec<&str> = text.lines().skip(1).map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(frames, ["0", "1", "2", "3", "4"]);

    // play prints its frame times only when asked, and --frames stops it early.
    let out = lumel(&["play", "scenes/hub-run.txt", "--frames", "40", "--times", times.path()]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""frames":40,"#) && stdout.contains(r#""frame_ms_p99":"#), "{stdout}");
    let text = std::fs::read_to_string(&times.0).unwrap();
    assert_eq!(text.lines().count(), 42, "a header, the start and 40 steps");
    assert!(text.lines().nth(1).unwrap().ends_with(" 1"), "the start loads the world: {text}");
    let out = lumel(&["play", "scenes/hub-run.txt", "--frames", "40"]);
    assert!(!String::from_utf8(out.stdout).unwrap().contains("frame_ms"), "the plain play line stays the same");
    let out = lumel(&["shot", "x.png", "--times", times.path()]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--times only works with bench and play"));
}

#[test]
fn batch_runs_each_line_and_names_the_line_that_fails() {
    let list = TempFile::new("batch_list.txt");
    std::fs::write(&list.0, "# two runs\nbench --frames 2 --size 32x18\n\nbench --frames 3 --size 32x18\n").unwrap();
    let out = lumel(&["batch", list.path()]);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let frames: Vec<bool> = [r#""frames":2,"#, r#""frames":3,"#].iter().map(|f| stdout.contains(f)).collect();
    assert_eq!((stdout.lines().count(), frames), (2, vec![true, true]), "{stdout}");

    std::fs::write(&list.0, "bench --frames 1 --size 32x18\nbench --nope\n").unwrap();
    let out = lumel(&["batch", list.path()]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains(":2: unknown argument '--nope'"));
    std::fs::write(&list.0, "edit\n").unwrap();
    assert!(String::from_utf8_lossy(&lumel(&["batch", list.path()]).stderr).contains("not the window, edit or batch"));
}

#[cfg(windows)]
#[test]
fn soak_runs_for_its_seconds_and_reports_memory_and_handles() {
    let out = lumel(&["soak", "--seconds", "3", "--size", "64x36", "--scene", "scenes/shapes.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with(r#"{"command":"soak","scene":"scenes/shapes.scene","seconds":"#), "{stdout}");
    assert!(stdout.contains(r#""steady":null"#), "3 seconds is too short to judge: {stdout}");
    for key in ["private_mb_per_minute", "handles_per_minute", "peak_working_set_mb"] {
        assert!(stdout.contains(key), "{key}: {stdout}");
    }
    let samples: usize = stdout.split(r#""samples":"#).nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!((3..=5).contains(&samples), "one a second: {stdout}");
    assert_eq!(lumel(&["shot", "x.png", "--seconds", "3"]).status.code(), Some(2), "--seconds is not for shot");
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

/// `lumel ARGS` with `LUMEL_RENDERER_FAIL=fail`, and `LUMEL_EXPECT_GPU` set or not.
#[cfg(windows)]
fn failing(args: &[&str], fail: &str, expect_gpu: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lumel"));
    command.args(args).env("LUMEL_RENDERER_FAIL", fail);
    match expect_gpu {
        true => command.env("LUMEL_EXPECT_GPU", "1"),
        false => command.env_remove("LUMEL_EXPECT_GPU"),
    };
    command.output().expect("binary runs")
}

#[cfg(windows)]
#[test]
fn the_card_failing_to_start_draws_on_the_processor_and_says_so() {
    let path = TempFile::new("fallback.png");
    let out = failing(&["shot", path.path(), "--size", "64x36", "--gpu"], "d3d12", false);
    let (stdout, stderr) = (String::from_utf8(out.stdout).unwrap(), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(stderr.contains("Direct3D 12 couldn't start") && stderr.contains("processor"), "{stderr}");
    assert!(stdout.contains(r#""renderer":"cpu","adapter":null"#), "{stdout}");
    assert_eq!(&std::fs::read(&path.0).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
}

#[cfg(windows)]
#[test]
fn a_card_without_direct3d_12_draws_on_warp_and_says_so() {
    let path = TempFile::new("warp.png");
    let out = failing(&["shot", path.path(), "--size", "64x36", "--gpu"], "d3d12-card", false);
    let (stdout, stderr) = (String::from_utf8(out.stdout).unwrap(), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "stderr: {stderr}");
    assert_eq!(stderr.matches("drawing on WARP, Windows' software card").count(), 1, "one line says it: {stderr}");
    assert!(stdout.contains(r#""adapter":"Microsoft Basic Render Driver""#), "{stdout}");
    // `doctor` says it too, with the fix.
    let out = failing(&["doctor", "--scene", "scenes/shapes.scene"], "d3d12-card", false);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""kind":"software_card""#) && stdout.contains("no Direct3D 12"), "{stdout}");
    let out = lumel(&["doctor", "--scene", "scenes/shapes.scene"]);
    assert!(!String::from_utf8(out.stdout).unwrap().contains("software_card"), "not where the card draws");
}

/// With `LUMEL_EXPECT_GPU` (verify, on the PC with the card), a check must never compare the
/// processor's or WARP's pictures thinking they are the card's: either fallback fails the command.
#[cfg(windows)]
#[test]
fn with_the_card_expected_neither_fallback_passes_quietly() {
    let path = TempFile::new("expected.png");
    let shot = ["shot", path.path(), "--size", "64x36", "--gpu"];
    let film = ["play", "scenes/coins-run.txt", "--gpu", "--film", path.path()];
    // Direct3D 12 not starting at all (the processor would draw), and the card without it (WARP would).
    let cases = [
        (&shot[..], "d3d12", "couldn't start"),
        (&shot, "d3d12-card", "opened on WARP"),
        (&film, "d3d12-card", "opened on WARP"),
    ];
    for (args, fail, says) in cases {
        let out = failing(args, fail, true);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{fail} {args:?}: {stderr}");
        assert!(stderr.contains(says) && stderr.contains("LUMEL_EXPECT_GPU"), "{fail} {args:?}: {stderr}");
    }
}

#[test]
fn a_big_world_keeps_stderr_short_but_counts_every_warning() {
    // 2,000 stress objects seen from 2 km: all beyond the camera's far limit, each one a warning.
    let path = TempFile::new("crowd.png");
    let far = ["--camera", "0,10,2000", "--look", "0,0,0"];
    let out = lumel(
        &[&["shot", path.path(), "--size", "32x18", "--scene", "stress", "--objects", "2000"][..], &far].concat(),
    );
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.lines().count() <= 20, "{} lines on stderr", stderr.lines().count());
    let summary = stderr.lines().find(|l| l.contains("more too_far warnings")).expect("a summary line");
    let more: usize = summary.split_whitespace().nth(3).unwrap().parse().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let count: usize = stdout.split(r#""warnings":"#).nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!(count > 1_000 && more == count - 3, "the JSON still counts all {count}; {summary}");
}

#[test]
fn the_stress_world_draws_and_benches_on_both_renderers() {
    // And the textured world: the stress world with images.
    let path = TempFile::new("stress.png");
    let mut runs = Vec::new();
    for scene in ["stress", "textured"] {
        runs.push(vec!["bench", "--frames", "2", "--size", "64x36", "--scene", scene, "--objects", "300"]);
        runs.push(vec!["shot", path.path(), "--size", "64x36", "--scene", scene, "--objects", "300"]);
    }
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
            let wanted = format!(r#""scene":"{}","objects":301,"#, args[6]);
            assert!(stdout.contains(&wanted), "300 objects and the floor: {stdout}");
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
fn inspect_says_where_each_placed_parts_lines_come_from_however_the_path_is_written() {
    for scene in ["scenes/pieces.scene", r"scenes\pieces.scene", "./scenes/pieces.scene"] {
        let out = lumel(&["inspect", "--scene", scene, "--size", "64x36", "--threads", "2"]);
        assert!(out.status.success(), "{scene}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        let plain = r#""pieces":[{"name":"plain","piece":"scenes/pieces/door.piece","line":20,"parts":[{"name":"plain","lines":[{"text":"shape box","from":"piece","file":"scenes/pieces/door.piece","line":7}"#;
        assert!(stdout.contains(plain), "{scene}: {stdout}");
        let blue = r#"{"text":"color 0.18 0.32 0.62","from":"override","file":""#;
        assert!(stdout.contains(blue), "{scene}: the scene's own override");
    }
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
        let world = ["score", "expects", "expects_failed"];
        assert_eq!(json_keys(&stdout), [&keys[..], &["problems", "flags"], &world].concat());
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
fn help_prints_each_file_format() {
    for (topic, first, line) in [
        ("scene", "Scene files (.scene)", "spawner SECONDS MAX NAME"),
        ("ui", "UI files (.ui)", "press ACTION"),
        ("play", "Play scripts (lumel play)", "expect CHECK"),
    ] {
        let out = lumel(&["help", topic]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.starts_with(first) && stdout.contains(line), "{topic}: {stdout}");
    }
    let out = lumel(&["help", "nope"]);
    assert_eq!(out.status.code(), Some(2));
}

/// A folder in the temp folder, unique to this test run, removed when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumel_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Five errors (lines 3, 4, 6, 8 and 9) and a warning (line 10).
const BROKEN_SCENE: &str = "lumel scene 1\nobject a\n  shape cone\n  glow 1\n  spin 0 1 0\nobject A\n  shape box\n  \
    trigger start door\n  color 3 0 0\nobject marker\n";

#[test]
fn check_lists_every_problem_of_a_scene_and_exits_1_on_errors() {
    let dir = TempDir::new("check");
    let out = lumel(&["check", &dir.file("broken.scene", BROKEN_SCENE)]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "exactly one line: {stdout}");
    assert_eq!(json_keys(&stdout), ["command", "file", "ok", "objects", "errors", "warnings", "problems"]);
    assert!(stdout.contains(r#""ok":false,"objects":3,"errors":5,"warnings":1,"#), "{stdout}");
    for kind in ["unknown_shape", "unknown_property", "duplicate_name", "missing_object", "out_of_range"] {
        assert!(stdout.contains(&format!(r#""kind":"{kind}","error":true,"#)), "{kind}: {stdout}");
    }
    assert!(stdout.contains(r#"{"line":3,"kind":"unknown_shape","error":true,"what":"unknown shape 'cone'","fix":"#));
    assert!(stdout.contains(r#""line":10,"kind":"does_nothing","error":false"#), "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 4: unknown property 'glow'"));

    for scene in ["scenes/demo.scene", "scenes/shapes.scene"] {
        let out = lumel(&["check", scene]);
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success() && stdout.contains(r#""ok":true"#) && stdout.contains(r#""problems":[]"#));
    }
    assert_eq!(lumel(&["check", "no-such.scene"]).status.code(), Some(1));
}

#[test]
fn move_piece_rewrites_every_reference_and_never_overwrites() {
    let dir = TempDir::new("move-piece");
    let door = "lumel piece 1\nobject sill\n  shape box\n\nobject panel\n  shape box\n  at 0 1 0\n";
    dir.file("parts/door.piece", door);
    // The wall's spawn is relative to the wall; its script's spawn to the scene running it.
    let wall = "lumel piece 1\nobject base\n  shape box\n  script wall.script\n  on event more spawn door.piece\n\n\
        object door\n  use door.piece\n";
    dir.file("parts/wall.piece", wall);
    dir.file("parts/wall.script", "function on_start()\n  spawn(\"parts/door.piece\", vec(0, 0, 0))\nend\n");
    dir.file(
        "s.script",
        "function on_start()\n  spawn(\"parts/door.piece\", vec(0, 0, 0))\n  print(\"parts/door.piece\")\nend\n",
    );
    let scene = "lumel scene 1\nscript s.script\non start spawn parts/door.piece at 0 0 -3\n\n\
        object a\n  use parts/door.piece\n  panel.color 1 0 0\n\nobject w\n  use parts/wall.piece\n";
    dir.file("a.scene", scene);
    let moved = |from: &str, to: &str| {
        Command::new(env!("CARGO_BIN_EXE_lumel")).args(["move-piece", from, to]).current_dir(&dir.0).output().unwrap()
    };

    let out = moved("parts/door.piece", "kit/doors/door.piece");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert_eq!(json_keys(&stdout), ["command", "from", "to", "references", "files_read", "files_changed"]);
    assert!(
        stdout.contains(
            r#""references":6,"files_read":5,"files_changed":["a.scene","parts/wall.piece","parts/wall.script","s.script"]"#
        ),
        "{stdout}"
    );
    let read = |name: &str| std::fs::read_to_string(dir.0.join(name)).unwrap();
    assert!(!dir.0.join("parts/door.piece").exists());
    assert_eq!(read("kit/doors/door.piece"), door);
    assert_eq!(read("a.scene"), scene.replace("parts/door.piece", "kit/doors/door.piece"));
    assert_eq!(read("parts/wall.piece"), wall.replace("door.piece", "../kit/doors/door.piece"));
    assert!(read("parts/wall.script").contains("spawn(\"kit/doors/door.piece\""));
    // Only a spawn's path is a reference; other text that looks like one stays.
    assert!(
        read("s.script").contains("spawn(\"kit/doors/door.piece\"")
            && read("s.script").contains("print(\"parts/door.piece\")")
    );
    let check = lumel(&["check", &dir.0.join("a.scene").to_string_lossy()]);
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    let check = lumel(&["check", &dir.0.join("parts/wall.piece").to_string_lossy()]);
    assert!(
        String::from_utf8_lossy(&check.stdout).contains(r#""ok":true"#),
        "{}",
        String::from_utf8_lossy(&check.stdout)
    );

    dir.file("kit/other.piece", door);
    let out = moved("kit/doors/door.piece", "kit/other.piece");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("never overwrites"));
    assert_eq!(read("kit/doors/door.piece"), door, "left where it was");
    assert_eq!(moved("missing.piece", "b.piece").status.code(), Some(1));

    // Absolute paths inside the folder are the same paths.
    let full = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    let out = moved(&full("kit/doors/door.piece"), &full("kit/d.piece"));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""from":"kit/doors/door.piece","to":"kit/d.piece","references":6"#), "{stdout}");
    assert!(
        read("a.scene").contains("  use kit/d.piece\n") && read("parts/wall.piece").contains("  use ../kit/d.piece\n")
    );
    let outside = std::env::temp_dir().join("elsewhere.piece").to_string_lossy().into_owned();
    let out = moved("kit/d.piece", &outside);
    assert!(String::from_utf8_lossy(&out.stderr).contains("not inside the current folder"), "{out:?}");
    assert!(dir.0.join("kit/d.piece").exists());
}

#[test]
fn format_saves_a_scene_in_the_fixed_order_and_refuses_a_broken_one() {
    let dir = TempDir::new("format");
    let messy = "# a box\nlumel scene 1\nobject box   # mine\n  color 1 0 0\n\n\n  shape box\n  at 0.10 1 0\n";
    let path = dir.file("messy.scene", messy);
    let out = lumel(&["format", &path]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(json_keys(&stdout), ["command", "file", "changed", "objects", "warnings"]);
    assert!(stdout.contains(r#""changed":true,"objects":1,"warnings":0"#), "{stdout}");
    let wanted = "# a box\nlumel scene 1\n\nobject box  # mine\n  shape box\n  at 0.1 1 0\n  color 1 0 0\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), wanted);
    let again = String::from_utf8(lumel(&["format", &path]).stdout).unwrap();
    assert!(again.contains(r#""changed":false"#), "{again}");

    let broken = dir.file("broken.scene", BROKEN_SCENE);
    let out = lumel(&["format", &broken]);
    assert_eq!((out.status.code(), out.stdout.len()), (Some(1), 0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 3: unknown shape"));
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), BROKEN_SCENE, "left as it was");
}

#[test]
fn the_built_in_demo_and_its_scene_file_draw_the_same_picture() {
    let (built_in, from_file) = (TempFile::new("built_in.png"), TempFile::new("from_file.png"));
    for (file, extra) in [(&built_in, &[][..]), (&from_file, &["--scene", "scenes/demo.scene"][..])] {
        let out = lumel(&[&["shot", file.path(), "--size", "160x90", "--threads", "2"], extra].concat());
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(json_keys(&String::from_utf8(out.stdout).unwrap()), SHOT_KEYS);
    }
    assert!(std::fs::read(&built_in.0).unwrap() == std::fs::read(&from_file.0).unwrap());
}

#[test]
fn every_world_command_takes_a_scene() {
    let scene = ["--scene", "scenes/shapes.scene"];
    let out = lumel(&[&["bench", "--frames", "2", "--size", "64x36"][..], &scene].concat());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(json_keys(&stdout), BENCH_KEYS);
    assert!(stdout.contains(r#""scene":"scene","objects":6,"#), "{stdout}");

    let out = lumel(&[&["inspect", "--size", "160x90", "--pixel", "80,40"][..], &scene].concat());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.matches(r#""visible_pixels":"#).count(), 6, "{stdout}");
    assert!(stdout.contains(r#""camera":[0.00,3.00,8.00]"#), "starts where the scene says: {stdout}");
    assert!(stdout.contains(r#""name":"white ball""#), "{stdout}");

    let out = lumel(&[&["doctor"][..], &scene].concat());
    assert!(String::from_utf8(out.stdout).unwrap().contains(r#""problems":0,"warnings":[]"#));
    let shot = TempFile::new("pebble.png");
    let out = lumel(&["shot", shot.path(), "--scene", "scenes/shapes.scene", "--frame", "pebble", "--size", "32x18"]);
    assert!(out.status.success(), "--frame finds a scene's objects: {}", String::from_utf8_lossy(&out.stderr));

    for args in
        [&["shot", "x.png", "--scene", "a.scene", "--scene", "demo"][..], &["--scene", "a.scene", "--obj", "m.obj"]]
    {
        assert_eq!(lumel(args).status.code(), Some(2), "{args:?}");
    }
    let out = lumel(&["shot", "x.png", "--scene", "no-such.scene"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't read scene no-such.scene"));
}

#[test]
fn every_old_level_name_says_what_to_use_now() {
    let dir = TempDir::new("old-names");
    let old = dir.file("old.lvl", "lumel level 1\nobject a\n  shape box\n");
    let header = dir.file("old.scene", "lumel level 1\nobject a\n  shape box\n");
    let run = dir.file("run.txt", "level old.scene\nwait 1\n");
    for (args, code, wanted) in [
        (&["shot", "x.png", "--level", "scenes/demo.scene"][..], 2, "levels are now scenes: use --scene FILE.scene"),
        (&["help", "level"], 2, "levels are now scenes: use lumel help scene"),
        (&["check", &old], 1, "levels are now scenes: rename"),
        (&["format", &old], 1, "levels are now scenes: rename"),
        (&["check", &header], 1, "levels are now scenes: the first line is 'lumel scene 1'"),
        (&["play", &run], 1, "line 1: levels are now scenes: write the line as scene FILE.scene"),
    ] {
        let out = lumel(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {stderr}");
        assert!(stderr.contains(wanted), "{args:?}: {stderr}");
    }
}

#[test]
fn doctor_lists_a_scenes_problems_and_a_broken_scene_stops_every_command() {
    let dir = TempDir::new("doctor");
    let warned = dir.file("warned.scene", "lumel scene 1\nobject box\n  shape box\nobject marker\n  at 1 1 1\n");
    let out = lumel(&["doctor", "--scene", &warned]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "a warning doesn't stop it");
    assert!(stdout.contains(r#"{"kind":"does_nothing","object":null,"name":null,"problem":"line 4: "#), "{stdout}");

    let broken = dir.file("broken.scene", BROKEN_SCENE);
    let out = lumel(&["doctor", "--scene", &broken]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(json_keys(&stdout), ["command", "time", "camera", "objects", "problems", "warnings"]);
    assert!(stdout.contains(r#""objects":0,"problems":6,"#) && stdout.contains("line 3: unknown shape"), "{stdout}");
    assert!(stdout.contains(r#""line 10: 'marker' has no shape"#), "warnings are listed too: {stdout}");
    let out = lumel(&["shot", "x.png", "--scene", &broken]);
    assert_eq!((out.status.code(), out.stdout.len()), (Some(1), 0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("broken.scene line 3: unknown shape 'cone' (fix: "), "{stderr}");
}

#[test]
fn a_scenes_model_paths_are_relative_to_the_scene_file() {
    let dir = TempDir::new("model");
    // The scene sits next to its models folder, far from the folder the command runs in.
    dir.file("rooms/models/tri.obj", "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let scene = dir.file("rooms/with model.scene", "lumel scene 1\nobject tri\n  shape model models/tri.obj\n");
    let out = lumel(&["inspect", "--size", "64x36", "--scene", &scene]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8(out.stdout).unwrap().contains(r#""name":"tri""#));

    let missing = dir.file("missing.scene", "lumel scene 1\nobject tri\n  shape model nope.obj\n");
    let out = lumel(&["inspect", "--scene", &missing]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing.scene line 3: can't read"));
}

#[test]
fn play_replays_a_script_in_the_scene_it_names() {
    let dir = TempDir::new("play_scene");
    let copy = dir.file("scenes/shapes.scene", &std::fs::read_to_string("scenes/shapes.scene").unwrap());
    let trace_of = |script: &str, extra: &[&str]| {
        let trace = dir.0.join("trace.jsonl");
        let out = lumel(&[&["play", script, "--trace", trace.to_str().unwrap()], extra].concat());
        assert!(out.status.success(), "{script}: {}", String::from_utf8_lossy(&out.stderr));
        std::fs::read_to_string(trace).unwrap()
    };
    let script = dir.file("run.txt", "scene scenes/shapes.scene\nhold W 20\n");
    let in_scene = trace_of(&script, &[]);
    assert!(in_scene.lines().next().unwrap().contains(r#""camera":[0.00,3.00,8.00]"#), "{in_scene}");
    let plain = dir.file("plain.txt", "hold W 20\n");
    assert_eq!(trace_of(&plain, &["--scene", &copy]), in_scene, "--scene for a script without one");
    assert_eq!(trace_of(&script, &["--scene", &copy]), in_scene, "the same file named both ways");

    let script = script.as_str();
    for (args, wanted) in [
        (["play", script, "--scene", "scenes/demo.scene"], "--scene scenes/demo.scene doesn't match"),
        (["play", script, "--scene", "demo"], "--scene demo doesn't match"),
    ] {
        let out = lumel(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains(wanted), "{args:?}");
    }
    let in_world = dir.file("world.txt", "world demo\nwait 1\n");
    let out = lumel(&["play", &in_world, "--scene", &copy]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("made in the demo world"));
}

#[test]
fn the_coins_run_collects_every_coin_and_runs_the_same_twice() {
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("coins{run}.jsonl"));
        let out = lumel(&["play", "scenes/coins-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(r#""frames":600,"#), "{stdout}");
        assert!(stdout.contains(r#""problems":0,"flags":[],"score":10,"expects":15,"expects_failed":0}"#), "{stdout}");
        let text = std::fs::read_to_string(&trace.0).unwrap();
        assert_eq!(text.lines().count(), 601);
        assert!(text.contains(r#""score":1,"events":["collected coin 1"]}"#), "the trace says what happened");
        assert!(text.contains(r#""events":["button triggered start door"]}"#));
        assert!(text.contains(r#""events":["killed by lava"]}"#) && text.contains("spawned coin template #1"));
        traces.push(text);
    }
    assert!(traces[0] == traces[1], "600 steps run twice give the same trace");
}

#[test]
fn the_physics_run_pushes_one_crate_and_not_the_other_and_inspect_lists_bodies() {
    let out = lumel(&["check", "scenes/physics.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "physics.scene checks clean");
    let out = lumel(&["play", "scenes/physics-run.txt"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""end":[3.75,1.60,5.95]"#), "stopped by the heavy crate: {stdout}");
    assert!(stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":4,"expects_failed":0"#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/physics.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let light = r#"{"name":"crate light","position":[0.00,0.40,5.00],"velocity":[0.00,0.00,0.00],"asleep":false}"#;
    assert!(stdout.contains(r#""bodies":[{"name":"stack 1""#) && stdout.contains(light), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/obby.scene"]);
    assert!(!String::from_utf8(out.stdout).unwrap().contains("bodies"), "no bodies, no key");
}

#[test]
fn the_layers_run_meets_only_what_each_mask_lets_through() {
    for file in ["scenes/layers.scene", "scenes/scripts/layers.script"] {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    let out = lumel(&["play", "scenes/layers-run.txt"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    // The player walks through the glass (solid to crates only): no `through` flag, only the
    // camera passing inside the glass's box.
    assert!(!stdout.contains(r#""kind":"through""#), "{stdout}");
    assert!(stdout.contains(r#""score":1,"expects":9,"expects_failed":0"#), "{stdout}");
}

#[test]
fn the_playground_run_opens_the_gate_takes_every_gem_and_inspect_shows_the_scripts() {
    let out = lumel(&["check", "scenes/playground.scene"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#),
        "playground.scene checks clean"
    );
    let out = lumel(&["play", "scenes/playground-run.txt"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""frames":376"#) && stdout.contains(r#""end":[-2.22,1.60,-16.01]"#), "{stdout}");
    assert!(stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":21,"expects_failed":0"#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/playground.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let files = r#""files":["scripts/playground.script","scripts/plate.script","scripts/gem.script"]"#;
    let values = r#""values":{"gems":"0","points":"0","seconds":"90"}"#;
    assert!(stdout.contains(files) && stdout.contains(values), "{stdout}");
    assert!(stdout.contains(r#""text":"Time left: 90""#), "the HUD shows the script's value: {stdout}");
}

#[test]
fn the_feel_runs_change_the_jump_mid_game_and_remap_it_from_the_options_screen() {
    for file in ["scenes/feel.scene", "scenes/options.ui"] {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    for (run, expects) in [("scenes/feel-run.txt", 8), ("scenes/options-run.txt", 21)] {
        let out = lumel(&["play", run]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        let done = format!(r#""problems":0,"flags":[],"score":0,"expects":{expects},"expects_failed":0"#);
        assert!(stdout.contains(&done), "{run}: {stdout}");
    }
}

#[test]
fn the_obby_run_finishes_the_walking_course_with_no_problems() {
    let out = lumel(&["check", "scenes/obby.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "obby.scene checks clean");
    let out = lumel(&["play", "scenes/obby-run.txt"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains(r#""problems":0,"flags":[],"score":1,"expects":17,"expects_failed":0,"mode":"walk"}"#),
        "{stdout}"
    );
}

#[test]
fn the_menu_run_goes_through_every_screen_the_same_twice() {
    let out = lumel(&["check", "scenes/menu.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "menu.scene checks clean");
    for file in ["scenes/menu.ui", "scenes/hud.ui"] {
        let out = lumel(&["check", file]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains(r#""errors":0"#), "{file}: {stdout}");
        assert!(stdout.contains(r#""elements":"#), "{file}: {stdout}");
    }
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("menu{run}.jsonl"));
        let out = lumel(&["play", "scenes/menu-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(r#""frames":292,"#), "{stdout}");
        assert!(
            stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":34,"expects_failed":0,"mode":"walk"}"#),
            "{stdout}"
        );
        let text = std::fs::read_to_string(&trace.0).unwrap();
        assert!(
            text.contains(r#""events":["ui pressed menu/play","ui hide menu","ui show hud"]"#),
            "the trace says what the menu did"
        );
        traces.push(text);
    }
    assert!(traces[0] == traces[1], "the menu run twice gives the same trace");
}

#[test]
fn the_queries_run_finds_every_visible_target_and_counts_coins_the_same_twice() {
    for file in ["scenes/queries.scene", "scenes/scripts/turret.script", "scenes/scripts/queries.script"] {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("queries{run}.jsonl"));
        let out = lumel(&["play", "scenes/queries-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":411"#)
                && stdout.contains(r#""problems":0,"flags":[],"score":2,"expects":22,"expects_failed":0"#),
            "{stdout}"
        );
        let text = std::fs::read_to_string(&trace.0).unwrap();
        assert!(text.contains(r#""events":["log found target east at 4.5 m"]"#), "the trace has the turret's log");
        traces.push(text);
    }
    assert!(traces[0] == traces[1], "the queries run twice gives the same trace");
}

#[test]
fn the_anim_run_blends_its_clips_and_rides_the_hand_the_same_twice() {
    for file in
        ["scenes/anim.scene", "scenes/scripts/walker.script", "scenes/anim-crowd.scene", "scenes/scripts/crowd.script"]
    {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("anim{run}.jsonl"));
        let out = lumel(&["play", "scenes/anim-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":211"#)
                && stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":11,"expects_failed":0"#),
            "{stdout}"
        );
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the anim run twice gives the same trace");
    assert!(traces[0].contains(r#""changed":["walker clip "#), "the trace names the blending clip weights");
}

#[test]
fn the_lights_run_switches_animates_and_carries_lights_the_same_twice() {
    let out = lumel(&["check", "scenes/lights.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "lights.scene checks clean");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("lights{run}.jsonl"));
        let out = lumel(&["play", "scenes/lights-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":161"#) && stdout.contains(r#""expects":14,"expects_failed":0"#),
            "{stdout}"
        );
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the lights run twice gives the same trace");
    // inspect counts the view's lights and names those reaching a pixel.
    let out = lumel(&["inspect", "--scene", "scenes/lights.scene", "--pixel", "60,140", "--size", "320x180"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""lights":{"in_view":5,"left_out":0,"full_clusters":0}"#), "{stdout}");
    let reach = r#""lights":[{"name":"cart lamp","light":0.09},{"name":"beacon","light":0.70},{"name":"hall light","light":1.05}]"#;
    assert!(stdout.contains(reach), "the floor in the doorway's light is reached by three lights: {stdout}");
    let props = r#""scene_properties":{"sun":"off","sun-angle":"-131.11209 40.341747","sun-color":"1 0.9 0.76","sun-brightness":"1.6","sun-shadows":"on","shadow-distance":"150","shadow-cascades":"4","shadow-split":"0.5","shadow-fade":"0.1","shadow-softness":"0.05","shadow-resolution":"2048","shadow-zone-scale":"1 1 1 1","shadow-min-caster":"0 0 0 0","shadow-zone-refresh":"1 1 1 1","shadow-cache":"64","ambient-color":"0.7 0.8 1","ambient-brightness":"0.25","sky-color":"0.06 0.16 0.5","horizon-color":"0.45 0.56 0.74","ground-color":"0.24 0.2 0.16","fog-density":"0","depth-prepass":"off","sun-shadow-rays":"off","occlusion-culling":"on","noise-scale":"1","mouse-sensitivity":"0.2864789 0.2864789","mouse-invert-x":"off","mouse-invert-y":"off","player-walk-speed":"5","#;
    assert!(stdout.contains(props), "inspect lists the scene's properties, defaults too: {stdout}");
    let after =
        r#""player-fall-limit":"-50","player-color":"0.95 0.5 0.2","window-size":"1280 720","fullscreen":"off""#;
    assert!(stdout.contains(after), "then the window's: {stdout}");
    assert!(
        stdout.contains(r#""key-jump":"space","#)
            && stdout.contains(r#""key-look-down":"down","sky-model":"gradient","#),
        "then the keys"
    );
    assert!(stdout.contains(r#""sky-brightness":"1","aerial-scale":"1","ao":"off""#), "then the sky's: {stdout}");
    assert!(stdout.contains(r#""contact-shadows":"off","#), "then ambient occlusion's: {stdout}");
    assert!(stdout.contains(r#""contact-shadow-steps":"12","fog-height":"0""#), "then contact shadows': {stdout}");
    let fog = r#""fog-light":"0","fog-albedo":"1 1 1","fog-distance":"64","fog-quality":"medium","fog-noise":"0","fog-noise-size":"4","bounce-light":"off","#;
    assert!(stdout.contains(fog), "the fog's last, then bounce light's first: {stdout}");
    assert!(
        stdout.contains(r#""bounce-light-count":"2","bounce-light-bias":"0.25"}"#),
        "bounce light's last: {stdout}"
    );
    // In front of the hall wall: the hall light is in range but the wall shadows it.
    let out = lumel(&["inspect", "--scene", "scenes/lights.scene", "--pixel", "100,125", "--size", "320x180"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let reach = r#""point":[-1.94,-0.00,0.03],"sunlit":false,"lights":[{"name":"cart lamp","light":0.55},{"name":"beacon","light":0.25}]"#;
    assert!(stdout.contains(reach), "the wall's shadow keeps the hall light out: {stdout}");
}

#[test]
fn the_glass_run_fades_a_ball_by_a_track_and_inspect_sees_through_the_glass() {
    let out = lumel(&["check", "scenes/glass.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "glass.scene checks clean");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("glass{run}.jsonl"));
        let out = lumel(&["play", "scenes/glass-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(r#""expects":12,"expects_failed":0"#), "{stdout}");
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the glass run twice gives the same trace");
    // The tank floor, seen through the water and the green pane, nearest first.
    let out = lumel(&["inspect", "--scene", "scenes/glass.scene", "--pixel", "160,92", "--size", "320x180"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let through = r#""name":"tank floor","#;
    assert!(stdout.contains(through), "{stdout}");
    assert!(
        stdout.contains(r#""through":[{"object":13,"name":"water"},{"object":6,"name":"green pane"}]"#),
        "{stdout}"
    );
    assert!(stdout.contains(r#""name":"green pane","#) && stdout.contains(r#""opacity":0.50"#), "{stdout}");
}

#[test]
fn the_far_shadows_run_reads_its_shadow_lines_and_flies_the_avenue() {
    let out = lumel(&["check", "scenes/far-shadows.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "far-shadows checks clean");
    let out = lumel(&["play", "scenes/far-shadows-run.txt"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""frames":421"#) && stdout.contains(r#""expects":3,"expects_failed":0"#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/far-shadows.scene", "--size", "320x180"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines = r#""shadow-distance":"160","shadow-cascades":"4","shadow-split":"0.6","shadow-fade":"0.1","shadow-softness":"0.06","shadow-resolution":"2048""#;
    assert!(stdout.contains(lines), "{stdout}");
    // A value out of range is an error with its line.
    let bad = TempFile::new("far.scene");
    std::fs::write(&bad.0, "lumel scene 1\nshadow-cascades 6\n").unwrap();
    let out = lumel(&["check", bad.path()]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("shadow-cascades 6 is out of range (use 1 to 4)"));
}

#[test]
fn the_renderer_run_turns_the_renderer_property_by_binds_and_a_script() {
    for file in ["scenes/renderer.scene", "scenes/scripts/renderer.script"] {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    let out = lumel(&["play", "scenes/renderer-run.txt"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success() && stdout.contains(r#""expects":5,"expects_failed":0"#), "{stdout}");
    // A wrong word names the ones it takes.
    let bad = TempFile::new("renderer-bad.scene");
    std::fs::write(&bad.0, "lumel scene 1\nrenderer opengl\n").unwrap();
    let out = lumel(&["check", bad.path()]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("renderer d3d12|vulkan"));
}

#[test]
fn the_sun_run_moves_the_sun_by_a_track_and_dims_it_by_set_scene_the_same_twice() {
    let out = lumel(&["check", "scenes/sun.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "sun.scene checks clean");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("sun{run}.jsonl"));
        let out = lumel(&["play", "scenes/sun-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":900"#) && stdout.contains(r#""expects":13,"expects_failed":0"#),
            "{stdout}"
        );
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the sun run twice gives the same trace");
    let out = lumel(&["inspect", "--scene", "scenes/sun.scene", "--size", "320x180"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains(r#""scene_properties":{"sun":"on","sun-angle":"90 6","sun-color":"1 0.6 0.35""#),
        "{stdout}"
    );
    // A scene without property lines prints what it always did.
    let out = lumel(&["inspect", "--scene", "scenes/shapes.scene", "--size", "320x180"]);
    assert!(!String::from_utf8(out.stdout).unwrap().contains("scene_properties"));
}

#[test]
fn the_models_run_tints_drops_and_bumps_into_gltf_models_the_same_twice() {
    let out = lumel(&["check", "scenes/models.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "models.scene checks clean");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("models{run}.jsonl"));
        let out = lumel(&["play", "scenes/models-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":195"#)
                && stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":7,"expects_failed":0"#),
            "{stdout}"
        );
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the models run twice gives the same trace");
}

#[test]
fn a_broken_gltf_model_is_an_error_naming_where_and_ignored_parts_are_listed() {
    let dir = TempDir::new("gltf_check");
    let bad = r#"{"asset":{"version":"2.0"},"accessors":[{"componentType":5126,"count":-3,"type":"VEC3"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"nodes":[{"mesh":0}]}"#;
    dir.file("bad.gltf", bad);
    let scene = dir.file("bad.scene", "lumel scene 1\nobject ship\n  shape model bad.gltf\n");
    let out = lumel(&["check", &scene]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(r#""kind":"broken_model""#) && stdout.contains("accessors[0].count: must be a whole number"),
        "{stdout}"
    );
    // A triangle in a .gltf with its .bin, no normals, an animation and an extension Lumel lacks.
    let corners: Vec<u8> =
        [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.0.join("tri.bin"), corners).unwrap();
    dir.file(
        "tri.gltf",
        r#"{"asset":{"version":"2.0"},"extensionsUsed":["KHR_materials_clearcoat"],"animations":[{"channels":[],"samplers":[]}],
        "buffers":[{"uri":"tri.bin","byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"nodes":[{"mesh":0}]}"#,
    );
    let scene = dir.file("tri.scene", "lumel scene 1\nobject tri\n  shape model tri.gltf\n");
    let out = lumel(&["check", &scene]);
    assert!(out.status.success(), "notes are warnings: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Animations are read now (an empty one is no note).
    let ignores = "model tri.gltf has things Lumel draws without: extension KHR_materials_clearcoat\"";
    assert!(stdout.contains(ignores) && stdout.contains(r#""kind":"model_flat_normals""#), "{stdout}");
}

#[test]
fn the_camera_run_switches_every_camera_the_same_twice() {
    let out = lumel(&["check", "scenes/camera.scene"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "camera.scene checks clean");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("camera{run}.jsonl"));
        let out = lumel(&["play", "scenes/camera-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":14,"expects_failed":0,"mode":"walk"}"#),
            "{stdout}"
        );
        let text = std::fs::read_to_string(&trace.0).unwrap();
        assert!(text.contains(r#""events":["room mat triggered camera room"]"#), "the trace says what switched");
        let last = text.lines().last().unwrap();
        assert!(last.contains(r#","live_camera":"room","view":["#) && last.ends_with("]}"), "{last}");
        traces.push(text);
    }
    assert!(traces[0] == traces[1], "the camera run twice gives the same trace");
}

#[test]
fn the_camera_blocks_run_plays_its_track_and_bindings_the_same_twice() {
    let out = lumel(&["check", "scenes/camera-blocks.scene"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#),
        "camera-blocks.scene checks clean"
    );
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("blocks{run}.jsonl"));
        let out = lumel(&["play", "scenes/camera-blocks-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":14,"expects_failed":0"#), "{stdout}");
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the blocks run twice gives the same trace");
    let out = lumel(&["inspect", "--scene", "scenes/camera-blocks.scene", "--size", "320x180", "--camera", "ride"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""turn_with":true"#) && stdout.contains(r#""tracks":["#), "{stdout}");
}

#[test]
fn the_camera_example_runs_hold_every_expect_the_same_twice() {
    for name in ["camera-motion", "camera-paths"] {
        let out = lumel(&["check", &format!("scenes/{name}.scene")]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains(r#""errors":0,"warnings":0"#), "{name}.scene checks clean: {stdout}");
        let mut traces = Vec::new();
        for run in 0..2 {
            let trace = TempFile::new(&format!("{name}{run}.jsonl"));
            let out = lumel(&["play", &format!("scenes/{name}-run.txt"), "--trace", trace.path()]);
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let stdout = String::from_utf8(out.stdout).unwrap();
            assert!(stdout.contains(r#""problems":0,"#) && stdout.contains(r#""expects_failed":0"#), "{stdout}");
            traces.push(std::fs::read_to_string(&trace.0).unwrap());
        }
        assert!(traces[0] == traces[1], "the {name} run twice gives the same trace");
    }
}

#[test]
fn inspect_and_shot_look_through_a_scenes_cameras() {
    let out = lumel(&["inspect", "--scene", "scenes/camera.scene", "--size", "320x180"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let live = stdout.split(r#","live_camera":"#).nth(1).expect("the live camera comes last");
    let keys = ["name", "mode", "position", "target", "fov", "wanted_distance", "distance", "blend"];
    // The hedge's layer and the camera's collides-with line add the block and view fields.
    let blocks = ["offset", "rotate", "turn_with", "follows", "tracks"];
    let view = ["projection", "ortho_size", "near", "far", "viewport", "show", "order", "hide"];
    assert_eq!(json_keys(live), [&keys[..], &["target_visible", "body_hidden"], &blocks, &view].concat());
    assert!(live.starts_with(r#"{"name":"follow","mode":"orbit","position":[0.50,2.64,13.86]"#), "{live}");
    assert!(stdout.contains(r#""camera":[0.50,2.64,13.86]"#) && stdout.contains(r#""name":"player""#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/camera.scene", "--size", "320x180", "--camera", "room"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""camera":[-5.40,3.60,-8.60]"#) && stdout.contains(r#""mode":"fixed""#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/camera.scene", "--camera", "nowhere"]);
    assert_eq!(out.status.code(), Some(2), "an unknown camera is a bad argument");
    assert!(String::from_utf8_lossy(&out.stderr).contains("there is no camera called 'nowhere'"));
    let out = lumel(&["inspect", "--scene", "scenes/demo.scene", "--size", "320x180"]);
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("live_camera"),
        "scenes without cameras print what they did"
    );
}

#[test]
fn the_space_that_presses_play_or_resume_does_not_also_jump() {
    let dir = TempDir::new("menuspace");
    let scene = format!("{}/scenes/menu.scene", env!("CARGO_MANIFEST_DIR"));
    // Space on Play, held on for 6 steps; then Escape, Space on Resume, held on.
    let run = format!(
        "scene {scene}\nmode walk\nwait 2\npress space\nhold Space 6\nexpect on-ground\nwait 2\npress escape\n\
         wait 1\nexpect visible pause\npress space\nhold Space 6\nexpect hidden pause\nexpect on-ground\n"
    );
    let script = dir.file("run.txt", &run);
    let out = lumel(&["play", &script]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(r#""end":[0.00,1.60,8.00]"#), "{stdout}");
}

#[test]
fn inspect_lists_the_ui_tree_last_and_show_opens_a_screen() {
    let out = lumel(&["inspect", "--scene", "scenes/menu.scene", "--show", "pause"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.trim_end().ends_with("]}") && stdout.contains(r#","ui":["#), "{stdout}");
    assert!(stdout.contains(r#""path":"pause/resume","kind":"button""#), "{stdout}");
    assert!(stdout.contains(r#""focused":true"#), "{stdout}");
    let out = lumel(&["inspect", "--scene", "scenes/demo.scene"]);
    assert!(!String::from_utf8_lossy(&out.stdout).contains(r#""ui""#), "scenes without UI print what they did");
}

#[test]
fn a_walking_run_adds_its_mode_and_the_bodys_motion_at_the_end() {
    let (script, trace) = (TempFile::new("walk.txt"), TempFile::new("walk.jsonl"));
    // Flies 10 frames, then G: drops to the demo's floor, walks, jumps and lands on it.
    std::fs::write(&script.0, "hold W 10\npress G\nhold W Space 20\nhold W 60\n").unwrap();
    let out = lumel(&["play", script.path(), "--trace", trace.path()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let keys = ["command", "script", "frames", "seconds", "start", "end", "looking", "travelled", "trace", "film"];
    let world = ["problems", "flags", "score", "expects", "expects_failed", "mode"];
    assert_eq!(json_keys(&stdout), [&keys[..], &world].concat());
    // Standing on the demo's floor: the eyes 1.6 m (and the contact's 1 mm) up.
    assert!(stdout.contains(r#""end":[0.00,1.60,"#) && stdout.ends_with("\"mode\":\"walk\"}\n"), "{stdout}");
    let text = std::fs::read_to_string(&trace.0).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let fly = ["frame", "time", "camera", "looking", "yaw", "pitch", "keys", "pressed", "score", "events"];
    assert_eq!(json_keys(lines[10]), fly, "flying frames are as they were");
    assert_eq!(json_keys(lines[11]), [&fly[..], &["velocity", "on_ground", "standing_on", "hit"]].concat());
    let air = r#""on_ground":false,"standing_on":null,"hit":[]}"#;
    assert!(lines[11].contains(r#""pressed":["G"]"#) && lines[11].ends_with(air), "{}", lines[11]);
    let ground = r#""velocity":[0.00,0.00,-5.00],"on_ground":true,"standing_on":"floor","hit":[]}"#;
    assert!(lines[90].ends_with(ground), "{}", lines[90]);
    assert!(lines.iter().any(|l| l.contains(r#""hit":["floor"]"#)), "landing hits the floor");
}

#[test]
fn a_walk_scene_walks_and_its_expect_lines_check_the_body() {
    let dir = TempDir::new("walkscene");
    let scene = "lumel scene 1\nstart 0 1.601 4 0 0\nplayer walk\nobject floor\n  shape box\n  at 0 -0.5 0\n  \
                 size 20 1 20\nobject block\n  shape box\n  at 0 0.5 -3\n  size 4 1 4\nobject coin\n  shape box\n  \
                 at 0 0.2 0\n  size 0.3\n  collectible\n";
    dir.file("walk.scene", scene);
    // No mode line: the scene's `player walk` decides. Walk into the block, jump onto it.
    let run = "scene walk.scene\nwait 2\nexpect on-ground\nexpect standing-on floor\nhold W 70\nexpect score 1\n\
               expect near block 1\nhold W Space 8\nexpect in-air\nhold W Space 16\nhold W 4\nwait 30\n\
               expect standing-on block\n";
    let script = dir.file("run.txt", run);
    let out = lumel(&["play", &script]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(r#""problems":0"#) && stdout.contains(r#""expects":6,"expects_failed":0"#), "{stdout}");
    // The same run flying: the body checks fail and say why.
    let fly = dir.file("fly.txt", &run.replace("scene walk.scene\n", "scene walk.scene\nmode fly\n"));
    let out = lumel(&["play", &fly]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("step 2: expect on-ground, but the player is flying"), "{stderr}");
}

#[test]
fn a_failed_expect_exits_1_and_names_the_step() {
    let dir = TempDir::new("expect");
    std::fs::copy("scenes/coins.scene", dir.0.join("coins.scene")).unwrap();
    let script = dir.file("run.txt", "scene coins.scene\nhold W 60\nexpect score 3\nexpect exists coin 1\nwait 1\n");
    let out = lumel(&["play", &script]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""score":1,"expects":2,"expects_failed":2}"#), "the JSON still comes: {stdout}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("step 60: expect score 3, but the score is 1"), "{stderr}");
    assert!(stderr.contains("step 60: expect exists coin 1, but there is no 'coin 1'"), "{stderr}");
}

#[test]
fn play_refuses_a_scene_changed_since_the_recording() {
    let dir = TempDir::new("fingerprint");
    let text = std::fs::read_to_string("scenes/coins.scene").unwrap();
    std::fs::write(dir.0.join("coins.scene"), &text).unwrap();
    let right = lumel::scene_file::parse(&text).0.fingerprint(&dir.0);
    let ok = dir.file("ok.txt", &format!("scene coins.scene {right:016x}\nhold W 60\nexpect score 1\n"));
    let out = lumel(&["play", &ok]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // Comments don't count; moving a coin does.
    std::fs::write(dir.0.join("coins.scene"), format!("# my notes\n{text}")).unwrap();
    assert!(lumel(&["play", &ok]).status.success(), "a comment edit still plays");
    let moved = text.replace("at 0 0.8 4", "at 0 0.8 3.5");
    std::fs::write(dir.0.join("coins.scene"), &moved).unwrap();
    let now = lumel::scene_file::parse(&moved).0.fingerprint(&dir.0);
    let out = lumel(&["play", &ok]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("coins.scene has changed since the script was recorded"), "{stderr}");
    assert!(stderr.contains(&format!("{now:016x}")) && stderr.contains(&format!("{right:016x}")), "{stderr}");

    // Written by hand, without a fingerprint: it plays any version.
    let by_hand = dir.file("hand.txt", "scene coins.scene\nhold W 60\n");
    assert!(lumel(&["play", &by_hand]).status.success());
}

#[test]
fn templates_and_spawner_markers_are_not_drawn() {
    let out = lumel(&["inspect", "--size", "64x36", "--scene", "scenes/coins.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.matches(r#""visible_pixels":"#).count(), 11, "13 objects less the template and the spawner");
    assert!(!stdout.contains("coin template") && !stdout.contains("coin maker"));
    let out = lumel(&["bench", "--frames", "3", "--size", "64x36", "--scene", "scenes/coins.scene"]);
    assert!(String::from_utf8(out.stdout).unwrap().contains(r#""scene":"scene","objects":11,"ms_step":"#));
}

#[test]
fn inspect_lists_the_properties_and_timers_of_a_scene_with_rules_only() {
    let out = lumel(&["inspect", "--size", "64x36", "--scene", "scenes/rules.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let rules = &stdout[stdout.find(r#""rules":"#).expect("a rules key")..];
    assert!(rules.contains(r#"{"name":"door","at":"0 1.5 -2","turn":"0 0 0","size":"3 3 0.3","color":"0.45 0.3 0.2""#));
    assert!(
        // An object without a light lists `light none` and none of the other light properties
        // (and likewise `particles none`); every object has a finish.
        rules.contains(
            r#""parent":"none","tags":"none","light":"none","metallic":"0","roughness":"0.1","reflectance":"0.5","emissive":"0 0 0","emissive-brightness":"1","normal-scale":"1","occlusion-strength":"1","cutout":"0","particles":"none","layers":"default","collides-with":"all","touched-by":"all","touch-reach":"0"}"#
        )
            && !rules.contains(r#""name":"lantern""#),
        "templates are not listed"
    );
    assert!(rules.contains(r#""timers":[{"name":"drop","next_step":60}],"channels":[]"#), "{rules}");
    let plain = lumel(&["inspect", "--size", "64x36", "--scene", "scenes/coins.scene"]);
    assert!(!String::from_utf8(plain.stdout).unwrap().contains(r#""rules":"#));
}

#[test]
fn missing_obj_file_exits_with_code_1() {
    let out = lumel(&["shot", "x.png", "--obj", "does-not-exist.obj"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("can't read"));
}

#[test]
fn shot_draws_text_in_the_font_it_is_given() {
    let dir = std::env::temp_dir();
    let id = std::process::id();
    let (plain, text) = (dir.join(format!("lumel_text_plain_{id}.png")), dir.join(format!("lumel_text_{id}.png")));
    let base = ["--size", "160x90", "--threads", "2"];
    let out = lumel(&[&["shot", plain.to_str().unwrap()][..], &base].concat());
    assert!(out.status.success());
    let words =
        ["--text", "Hi AV", "--font", "scenes/fonts/strokes.ttf", "--text-size", "24", "--text-color", "ff0000"];
    let out = lumel(&[&["shot", text.to_str().unwrap()][..], &base, &words].concat());
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(json_keys(&String::from_utf8(out.stdout).unwrap()), SHOT_KEYS, "the same line as any shot");
    let (a, b) =
        (lumel::png::load(plain.to_str().unwrap()).unwrap(), lumel::png::load(text.to_str().unwrap()).unwrap());
    std::fs::remove_file(&plain).ok();
    std::fs::remove_file(&text).ok();
    let red = b.pixels.iter().filter(|&&p| p == 0xff0000).count();
    assert!(red > 30, "{red} pure red pixels");
    let changed = a.pixels.iter().zip(&b.pixels).filter(|(x, y)| x != y).count();
    assert!(changed < 160 * 90 / 4, "only the text changed: {changed}");
    // No font: a clear error with usage (2); a font that isn't one: a runtime error (1).
    let out = lumel(&["shot", "x.png", "--text", "Hi"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--text needs --font FILE.ttf"));
    let out = lumel(&["shot", "x.png", "--text", "Hi", "--font", "scenes/bricks.png"]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("scenes/bricks.png: this is not a TrueType font file"), "{err}");
}

#[test]
fn the_showcase_runs_a_day_whose_lamps_follow_the_sun_the_same_twice() {
    for file in ["scenes/showcase.scene", "scenes/showcase/lamps.script"] {
        let out = lumel(&["check", file]);
        assert!(String::from_utf8_lossy(&out.stdout).contains(r#""errors":0,"warnings":0"#), "{file} checks clean");
    }
    let out = lumel(&["doctor", "--scene", "scenes/showcase.scene", "--size", "320x180"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""warnings":[]"#), "the showcase has no warnings");
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = TempFile::new(&format!("showcase{run}.jsonl"));
        let out = lumel(&["play", "scenes/showcase-run.txt", "--trace", trace.path()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(
            stdout.contains(r#""frames":5160"#) && stdout.contains(r#""expects":19,"expects_failed":0"#),
            "{stdout}"
        );
        traces.push(std::fs::read_to_string(&trace.0).unwrap());
    }
    assert!(traces[0] == traces[1], "the showcase run twice gives the same trace");
}

#[test]
fn inspect_and_doctor_at_a_time_run_the_world_there_and_trust_animated_lights() {
    let scene = TempFile::new("timeline.scene");
    let text = "lumel scene 1\nstart 0 1.6 8 0 0\non start emit go\ntrack up\n  moves lift\n  playing\n  \
                key 0 at 0 0 0\n  key 1 at 0 4 0\n  key 0 brightness 0\n  key 1 brightness 5\n\
                object lift\n  shape box\n  light point\n  brightness 0\n  range 4\n";
    std::fs::write(&scene.0, text).unwrap();
    // The track has run half its second: the lift is half way up (inspect lists the world's values).
    let out = lumel(&["inspect", "--scene", scene.path(), "--time", "0.5", "--size", "64x36"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""name":"lift","at":"0 2 0""#), "{stdout}");
    assert!(stdout.contains(r#""moves":"lift","property":"at","track":"up""#), "its channels are listed: {stdout}");
    // A dark light the track turns up is no problem; the same light with nothing to turn it up is.
    let out = lumel(&["doctor", "--scene", scene.path(), "--time", "0"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains("light_lights_nothing"), "{stdout}");
    std::fs::write(&scene.0, text.replace("  key 0 brightness 0\n  key 1 brightness 5\n", "")).unwrap();
    let out = lumel(&["doctor", "--scene", scene.path(), "--time", "0"]);
    assert!(String::from_utf8(out.stdout).unwrap().contains("light_lights_nothing"));
}
