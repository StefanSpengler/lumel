//! Builds the one-line JSON objects the headless commands print. Nested
//! arrays and objects are built separately and added with [`JsonLine::raw`].
//!
//! # What the commands print
//!
//! Every command except the window and `help` prints exactly one JSON line
//! on stdout (`format` prints none when it refuses a scene with errors).
//! Warnings for a person go to stderr: `shot` and `inspect` print at most 3
//! of each kind, then "... and N more KIND warnings" (the JSON `warnings`
//! count and `doctor` still have them all). Exit codes: 0 ok, 1 runtime
//! error (for example an unreadable .obj or a bad script line), 2 bad
//! arguments (including an unknown `--frame` name, which lists the object
//! names). The key lists are pinned in `tests/cli.rs` (`SHOT_KEYS`,
//! `BENCH_KEYS`, and in the tests for `inspect`, `doctor`, `play`, `diff`,
//! `check` and `format`).
//!
//! ```text
//! {"command":"shot","file":"out.png","width":1280,"height":720,"renderer":"cpu","adapter":null,"threads":16,"shadows":true,"antialias":true,"view":"lit","boxes":false,"time":1.00,"camera":[0.00,3.20,9.50],"looking":[0.00,-0.23,-0.97],"warnings":0,"triangles":16892,"on_screen":6770,"pixels_shaded":636062,"ms":22.33,"ms_shadow":4.72,"ms_geometry":1.31,"ms_pixels":12.52,"ms_post":3.78}
//! {"command":"bench","frames":60,"width":1280,"height":720,"renderer":"gpu","adapter":"NVIDIA GeForce RTX 3060 Ti","threads":16,"shadows":true,"antialias":true,"view":"lit","boxes":false,"triangles":1977844,"ms_per_frame":0.66,"fps":1516.39,"ms_shadow":0.03,"ms_geometry":0.00,"ms_pixels":0.17,"ms_post":0.03,"cpu_ms_per_frame":0.78,"wall_ms_per_frame":0.66,"scene":"stress","objects":10001,"ms_step":0.00,"startup_ms":231.40,"working_set_mb":412.31,"peak_working_set_mb":430.02,"private_mb":398.77,"handles":312,"gpu_memory_mb":96.10}
//! {"command":"soak","scene":"scenes/showcase.scene","seconds":90.00,"frames":28139,"samples":91,"private_mb_start":151.06,"private_mb_end":272.26,"private_mb_per_minute":0.90,"handles_start":311.00,"handles_end":380.00,"handles_per_minute":1.66,"working_set_mb_start":114.68,"working_set_mb":138.16,"peak_working_set_mb":154.65,"private_mb":272.26,"handles":380,"steady":true}
//! {"command":"play","script":"scenes/coins-run.txt","frames":600,"seconds":10.00,"start":[0.00,0.60,8.00],"end":[0.00,0.60,8.00],"looking":[0.00,-0.14,-0.99],"travelled":51.32,"trace":null,"film":null,"problems":0,"flags":[],"score":10,"expects":15,"expects_failed":0}
//! {"command":"window","renderer":"gpu","adapter":"NVIDIA GeForce RTX 3060 Ti","width":1280,"height":720,"vsync":true,"seconds":10.00,"frames":1200,"fps":120.00,"frame_ms_median":8.33,"frame_ms_p99":8.55,"cpu_percent":2.36,"cpu_threads_busy":0.38,"input_lag_ms_median":16.58,"input_lag_ms_p99":16.64,"input_lag_frames":1198}
//! {"command":"check","file":"my.scene","ok":false,"objects":3,"errors":1,"warnings":1,"problems":[{"line":3,"kind":"unknown_shape","error":true,"what":"unknown shape 'cone'","fix":"use box, ball, ring, grid REACH CELLS or model FILE.obj"},{"line":9,"kind":"does_nothing","error":false,"what":"'marker' has no shape and no parts, so it does nothing","fix":"give it a shape (shape box) or a part"}]}
//! {"command":"format","file":"my.scene","changed":true,"objects":3,"warnings":0}
//! {"command":"export","scene":"scenes/hub.scene","out":"hub.exe","name":"Lumel Rooms","game":"Lumel Rooms","version":null,"start":"hub.scene","icon":false,"files":6,"program_bytes":5103104,"pack_bytes":28088,"bytes":5131192,"ms":110.75,"paths":["fonts/strokes.ttf","hub.scene","room.scene","rooms.ui","scripts/hub.script","scripts/room.script"]}
//! ```
//!
//! - `export`: `paths` are the packed files as the game names them, sorted;
//!   `program_bytes` is the engine with the game's icon and version,
//!   `pack_bytes` the files with their index, `bytes` the whole .exe; `game`
//!   is the save folder's name (as from the folder). A refused game prints
//!   no line: every problem goes to stderr, exit 1.
//!
//! - `on_screen` = triangles left after culling and clipping. `pixels_shaded`
//!   above the pixel count means overdraw. `ms_*` = time per render step
//!   (averaged in `bench`). `cpu_ms_per_frame` = the process's processor time
//!   (all threads, user + kernel) per frame; `wall_ms_per_frame` = clock time
//!   per frame. On the graphics card they come from GPU timestamps (every
//!   frame's, none dropped): `ms_geometry` is 0 (it is part of `ms_pixels`),
//!   and `on_screen` and `pixels_shaded` are null (the card doesn't count
//!   them). `ms_step` = the world's step per frame (one thread; bench steps
//!   the world once a frame). `startup_ms` = from the program's start to its
//!   first frame finished (on the card: the warm-up frame, waited for).
//!   `warnings` = how many `doctor` warnings the scene has (the text goes to stderr).
//! - Per frame (`bench` last, and `play` with `--gpu` or `--times`):
//!   `frame_ms_p50`, `frame_ms_p99`, `frame_ms_worst` = each frame's
//!   length, the world's step included (`frames.rs`: the longer of the
//!   processor's step + draw and the card's frame); then the worst frame:
//!   its number, `worst_step_ms`, `worst_draw_ms`, `worst_gpu_ms` (null on
//!   the CPU renderer), `worst_busy_ms` (the main thread's own processor
//!   time: far under the wall time means other programs took the processor)
//!   and `worst_cause` (`load`, `step`, `draw` or `gpu`). `--times FILE`
//!   writes every frame. On the card, bench keeps one frame in flight, as
//!   the window does.
//! - The `window` line comes from `--seconds`; `cpu_percent` is the share of
//!   the whole processor; `input_lag_ms_*` is the time from reading input to
//!   the monitor refresh that showed the frame (from DXGI frame statistics,
//!   measured only in `--seconds` runs; null if Windows gives none).
//!   Processor use of an idle-looking window swings between about 0.3% and
//!   3% with what else the PC is doing: compare builds back to back. Then
//!   `frame_ms_worst`, `frames_late` (over 1.5 times the median: a missed
//!   refresh), `frame_jitter_ms_p99` (one frame's length against the one
//!   before: near 0 when evenly paced, 8 for frames alternating 8 and 16
//!   ms) and `work_ms_p99`, `work_ms_worst` (input read to present: the
//!   frame's own work, without the wait for the monitor).
//! - In `play`, `score` is the world's at the end and `expects_failed`
//!   counts failed `expect` lines (each also goes to stderr as
//!   "step N: expect ..., but ...", and the exit code is 1); each `--trace`
//!   line has `"score"` and `"events"`, then `"changed"` when the step set
//!   properties ("lift at", "scene sun-angle", at most 64 then "+N more sets";
//!   `game::timeline`) (events as text:
//!   "collected X", "X triggered start Y", "killed by X", "spawned X"). A run
//!   that walked adds more (the `control::walking` notes). Scenes with rules
//!   add "rule OBJECT on EVENT: COMMAND" for each rule that ran (OBJECT is
//!   `scene` for the scene's own rules), "destroyed X" for what a destroy
//!   took, and "rule error: ..." when one could not run.
//! - With rules (only then: a scene with `on` or `timer` lines): `inspect`
//!   adds `"rules"` (after `"live_camera"`): `{objects: [every property of
//!   each live object, as scene text], timers: [{name, next_step}], channels:
//!   [{moves (the object, or "scene"), property, then from, to, start_step,
//!   end_step, ease for a blend, or track for a track's}]}`.
//! - In a scene file, `bench` says `"scene":"scene"`, and `doctor` lists the
//!   file's own problems first (kind as in `check`, object null, the problem
//!   starting with "line N: "); a scene with errors stops every command with
//!   exit 1, after `doctor` has printed them. In a scene, `doctor` ends with
//!   `"saves"`: the folder the window keeps this game's saves in (`--saves`
//!   if given; nothing is made there).
//! - `listen` prints `"scene"` (the scene file it ran, or null), `"script"`,
//!   `"out"` and `"steps"`, then its loudness, `"started"` and `"voices"`.
//! - With cameras (a scene with `camera` lines, only then): `inspect` adds
//!   `"live_camera"` (before `"ui"`): `{name, mode, position, target, fov
//!   (vertical degrees), wanted_distance, distance, blend (0 to 1; 1 = no
//!   switch going on), target_visible, body_hidden}`, and looks through that
//!   camera; `play`'s trace adds `"live_camera"` and `"view"` (where it is)
//!   to every frame; the scene's last object is the player's body, `"player"`.
//! - With a UI (only then): `inspect` adds `"ui"` as its last key, a list of
//!   every element `{path, kind, rect [x,y,w,h] in picture pixels, text
//!   (values filled in), visible, focused}`. `check` on a scene lists each UI
//!   file's problems at its `ui` line ("FILE line N: ..."); on a .ui file the
//!   JSON says `"elements"` instead of `"objects"`. In `play`, UI moves show
//!   in the trace's `"events"` as "ui focus PATH", "ui pressed PATH", "ui show
//!   NAME" and "ui hide NAME", and `"pressed"` includes menu keys (up, down,
//!   left, right, enter, escape, click).
//! - With sounds (only then: a scene or UI file with a `sound` line):
//!   `inspect` adds `"sound"` last, the voices playing after the first step
//!   `{cue, bus, gains [left, right], fading, position (null: flat)}`;
//!   `play`'s trace adds "sound CUE" to `"events"` in the step a cue starts.
//! - With physics bodies (only then): `inspect` adds `"bodies"` (before
//!   `"ui"`), each `{name, position (its object's), velocity, asleep}`, by slot.
//! - With scene property lines (only then: `sun-angle`, `ambient-color`...):
//!   `inspect` adds `"scene_properties"` (after `"bodies"`), every scene
//!   property as the text its line writes (`{"sun":"on","sun-angle":"30 20",...}`).
//! - With point lights or spotlights (only then): `inspect` adds `"lights"`
//!   after `"objects"`: `{in_view (lights the view shades, at most 256),
//!   left_out (in view past that), full_clusters (clusters past 64 lights)}`,
//!   and `--pixel` adds `"lights"` to the pixel: each light that reaches its
//!   point `{name, light}` (its brightest channel after falloff, cone and a
//!   shadowed spot's shadow, ignoring which way the surface faces), in scene order.

pub struct JsonLine {
    out: String,
}

impl JsonLine {
    pub fn start() -> Self {
        Self { out: String::from("{") }
    }

    pub fn str(mut self, key: &str, value: &str) -> Self {
        self.key(key);
        self.out.push_str(&quote(value));
        self
    }

    pub fn int(mut self, key: &str, value: usize) -> Self {
        self.key(key);
        self.out.push_str(&value.to_string());
        self
    }

    pub fn bool(mut self, key: &str, value: bool) -> Self {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
        self
    }

    /// A number with two decimals (times, frame rates). Not-a-number becomes `null`.
    pub fn num(mut self, key: &str, value: f64) -> Self {
        self.key(key);
        self.out.push_str(&number(value));
        self
    }

    /// An array of numbers with two decimals.
    pub fn nums(self, key: &str, values: &[f64]) -> Self {
        let items: Vec<String> = values.iter().map(|&v| number(v)).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// An array of whole numbers.
    pub fn ints(self, key: &str, values: &[usize]) -> Self {
        let items: Vec<String> = values.iter().map(usize::to_string).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// An array of strings.
    pub fn strs(self, key: &str, values: &[&str]) -> Self {
        let items: Vec<String> = values.iter().map(|v| quote(v)).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// A string, or `null` when there is none.
    pub fn opt_str(self, key: &str, value: Option<&str>) -> Self {
        match value {
            Some(v) => self.str(key, v),
            None => self.null(key),
        }
    }

    pub fn null(self, key: &str) -> Self {
        self.raw(key, "null")
    }

    /// Already-built JSON (an array or object, see [`array`]) as the value.
    pub fn raw(mut self, key: &str, json: &str) -> Self {
        self.key(key);
        self.out.push_str(json);
        self
    }

    /// Adds every key of `other` after this line's keys, in order.
    pub fn append(mut self, other: JsonLine) -> Self {
        let body = &other.out[1..];
        if !body.is_empty() {
            if self.out.len() > 1 {
                self.out.push(',');
            }
            self.out.push_str(body);
        }
        self
    }

    pub fn finish(mut self) -> String {
        self.out.push('}');
        self.out
    }

    fn key(&mut self, key: &str) {
        if self.out.len() > 1 {
            self.out.push(',');
        }
        self.out.push_str(&quote(key));
        self.out.push(':');
    }
}

/// A JSON array of already-built JSON values (for example finished [`JsonLine`]s).
pub fn array(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
}

fn number(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.2}")
    } else {
        "null".into()
    }
}

/// A JSON string literal, quotes and escapes included.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_an_object_with_every_kind_of_value() {
        let line = JsonLine::start().str("a", "x").int("b", 3).bool("c", true).num("d", 1.005).finish();
        assert_eq!(line, r#"{"a":"x","b":3,"c":true,"d":1.00}"#);
        assert_eq!(JsonLine::start().finish(), "{}");
    }

    #[test]
    fn nested_arrays_objects_and_nulls() {
        let inner = JsonLine::start().ints("box", &[1, 2]).null("none").finish();
        let line = JsonLine::start().nums("p", &[1.0, -0.5]).raw("list", &array([inner.clone(), inner])).finish();
        assert_eq!(line, r#"{"p":[1.00,-0.50],"list":[{"box":[1,2],"none":null},{"box":[1,2],"none":null}]}"#);
        assert_eq!(JsonLine::start().num("x", f64::NAN).finish(), r#"{"x":null}"#);
        assert_eq!(array(Vec::new()), "[]");
        let words =
            JsonLine::start().strs("k", &["W", "a\"b"]).strs("e", &[]).opt_str("n", None).opt_str("s", Some("x"));
        assert_eq!(words.finish(), r#"{"k":["W","a\"b"],"e":[],"n":null,"s":"x"}"#);
    }

    #[test]
    fn escapes_windows_paths_quotes_and_control_characters() {
        assert_eq!(quote(r#"C:\a "b".png"#), r#""C:\\a \"b\".png""#);
        assert_eq!(quote("tab\there"), r#""tab\u0009here""#);
    }
}
