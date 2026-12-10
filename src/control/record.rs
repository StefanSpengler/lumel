//! Writing input scripts, which is how the window's recordings (R) are
//! saved: the text reads back with `Script::parse` to the very same script,
//! so a replay matches the recording bit for bit.

use super::bind::Button;
use super::script::{Script, WorldTag};
use super::Key;

impl Script {
    /// The script as text. Frames that repeat the same input become one line.
    pub fn to_text(&self) -> String {
        let mut out = String::from("# lumel input script (60 frames a second). Replay: lumel replay FILE\n");
        if let Some(engine) = &self.engine {
            out += &format!("engine {engine}\n");
        }
        if self.check {
            out += "check\n";
        }
        match self.world {
            Some(WorldTag::Demo) => out += "world demo\n",
            Some(WorldTag::Stress { objects }) => out += &format!("world stress {objects}\n"),
            Some(WorldTag::Textured { objects }) => out += &format!("world textured {objects}\n"),
            None => {}
        }
        if let Some(scene) = &self.scene {
            match self.fingerprint {
                Some(f) => out += &format!("scene {scene} {f:016x}\n"),
                None => out += &format!("scene {scene}\n"),
            }
        }
        if let Some(c) = self.camera {
            let (yaw, pitch) = ((c.yaw as f64).to_degrees(), (c.pitch as f64).to_degrees());
            out += &format!("camera {} {} {} {yaw} {pitch}\n", c.position.x, c.position.y, c.position.z);
        }
        if let Some(t) = self.time {
            out += &format!("time {t}\n");
        }
        if self.paused {
            out += "paused\n";
        }
        if let Some(mode) = self.mode {
            out += &format!("mode {}\n", mode.name());
        }
        if let Some(walker) = &self.walker {
            out += &format!("walk-state {}\n", walker.to_words());
        }
        let s = &self.settings;
        if let Some(view) = s.view {
            out += &format!("view {}\n", view.name());
        }
        for (name, value) in [("shadows", s.shadows), ("antialias", s.antialias), ("boxes", s.boxes)] {
            if let Some(on) = value {
                out += &format!("{name} {}\n", if on { "on" } else { "off" });
            }
        }
        for file in &self.ui {
            out += &format!("ui {file}\n");
        }
        if let Some(state) = &self.ui_state {
            out += &format!("ui-state {state}\n");
        }
        let expects_at = |out: &mut String, step: usize| {
            for e in self.expects.iter().filter(|e| e.step == step) {
                *out += &format!("{}\n", e.check);
            }
        };
        let mut i = 0;
        while i < self.steps.len() {
            expects_at(&mut out, i);
            let first = self.steps[i];
            let plain = first.without_presses();
            // A run of the same input ends where an expect line goes.
            let next_expect = self.expects.iter().map(|e| e.step).filter(|&s| s > i).min().unwrap_or(usize::MAX);
            let next_typed = self.typed.iter().map(|t| t.0).filter(|&s| s > i).min().unwrap_or(usize::MAX);
            let same = self.steps[i + 1..].iter().take_while(|&&s| s == plain).count();
            let n = (1 + same).min(next_expect - i).min(next_typed - i);
            for (_, text) in self.typed.iter().filter(|t| t.0 == i) {
                typed_lines(text, &mut out);
            }
            for toggle in first.pressed_toggles() {
                out += &format!("press {}\n", toggle.key_name());
            }
            if let Some([w, h]) = first.resize {
                out += &format!("ui-size {w} {h}\n");
            }
            if let Some(dpi) = first.dpi {
                out += &format!("ui-dpi {dpi}\n");
            }
            if let Some([x, y]) = first.pointer {
                out += &format!("mouse {x} {y}\n");
            }
            for key in first.ui_keys() {
                out += &format!("press {}\n", key.name());
            }
            for b in Button::all() {
                if first.bound_down & b.bit() != 0 {
                    out += &format!("key-down {}\n", b.name());
                }
                if first.bound_up & b.bit() != 0 {
                    out += &format!("key-up {}\n", b.name());
                }
            }
            if first.wheel != 0 {
                out += &format!("wheel {}\n", first.wheel);
            }
            if first.mouse != [0, 0] {
                out += &format!("mouse-move {} {}\n", first.mouse[0], first.mouse[1]);
            }
            let keys: Vec<&str> = plain.held_keys().map(Key::name).collect();
            let mut line = if keys.is_empty() { String::new() } else { format!("hold {} ", keys.join(" ")) };
            if plain.turn != [0, 0] {
                let total = |milli: i32| degrees_text(milli as i64 * n as i64);
                line += &format!("turn {} {} ", total(plain.turn[0]), total(plain.turn[1]));
            }
            if line.is_empty() {
                line = "wait ".into();
            }
            out += &format!("{line}{n}\n");
            i += n;
        }
        expects_at(&mut out, self.steps.len());
        for (row, chunk) in self.hashes.chunks(HASHES_PER_LINE).enumerate() {
            let words: Vec<String> = chunk.iter().map(|h| format!("{h:08x}")).collect();
            out += &format!("hashes {} {}\n", row * HASHES_PER_LINE + 1, words.join(" "));
        }
        out
    }

    /// Reads a `hashes FRAME HEX...` line: FRAME is the next one not hashed yet.
    pub(super) fn read_hashes(&mut self, args: &[&str]) -> Result<(), String> {
        let next = self.hashes.len() + 1;
        let Some((first, hexes)) = args.split_first().filter(|(_, h)| !h.is_empty()) else {
            return Err("hashes needs FRAME and one or more 8-digit hex hashes".into());
        };
        if first.parse::<usize>().ok() != Some(next) {
            return Err(format!("hashes must go on from frame {next}, got '{first}'"));
        }
        for h in hexes {
            let ok = h.len() == 8 && h.bytes().all(|b| b.is_ascii_hexdigit());
            let hash = u32::from_str_radix(h, 16).ok().filter(|_| ok);
            self.hashes.push(hash.ok_or_else(|| format!("hashes needs 8-digit hex hashes, got '{h}'"))?);
        }
        Ok(())
    }
}

/// Step hashes per `hashes` line: one second of steps.
const HASHES_PER_LINE: usize = 60;

/// A step's typed text as `type "TEXT"` lines for its runs of characters and `edit KEY` lines for its edit keys.
fn typed_lines(text: &str, out: &mut String) {
    let mut run = String::new();
    for c in text.chars() {
        match crate::ui::field::Edit::words(c) {
            Some(words) => {
                if !run.is_empty() {
                    *out += &format!("type \"{}\"\n", std::mem::take(&mut run));
                }
                *out += &format!("edit {words}\n");
            }
            None => run.push(c),
        }
    }
    if !run.is_empty() {
        *out += &format!("type \"{run}\"\n");
    }
}

/// Thousandths of a degree as short exact decimal text: 45500 -> "45.5".
fn degrees_text(milli: i64) -> String {
    let sign = if milli < 0 { "-" } else { "" };
    let (whole, part) = (milli.unsigned_abs() / 1000, milli.unsigned_abs() % 1000);
    if part == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{}", format!("{part:03}").trim_end_matches('0'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::control::script::StartSettings;
    use crate::control::{radians_to_milli_degrees, Input, Mode, Player, Toggle};
    use crate::math::Vec3;
    use crate::render::{RenderSettings, View};

    #[test]
    fn writing_and_reading_back_gives_the_same_script() {
        let mut camera = Camera::new(Vec3::new(0.1, 3.2, -7.7));
        camera.rotate(0.123_456_7, -0.3);
        let mut steps = vec![Input::default(); 5];
        steps.extend([Input::default().hold(Key::W).press(Toggle::Boxes), Input::default().hold(Key::W)]);
        steps.extend((0..4).map(|i| Input { turn: [287 * i, -33], ..Input::default().hold(Key::D) }));
        steps.push(Input { turn: [5, 0], ..Input::default() }.press(Toggle::Pause).press(Toggle::View));
        let settings =
            StartSettings { view: Some(View::Shadow), shadows: Some(true), antialias: Some(false), boxes: None };
        let world = Some(WorldTag::Stress { objects: 4321 });
        let time = Some(1.0 + 1.0 / 3.0);
        let script = Script { world, camera: Some(camera), time, paused: true, settings, steps, ..Script::default() };
        let text = script.to_text();
        assert_eq!(Script::parse(&text).unwrap(), script, "{text}");
        assert!(text.contains("world stress 4321\n"), "{text}");
        assert!(text.contains("press B\nhold W 2\n"), "{text}");
    }

    #[test]
    fn bound_presses_notches_and_counts_are_written_and_read_back() {
        let e = crate::control::bind::Button::from_name("e").unwrap();
        let wheel = crate::control::bind::Button::MOUSE_RIGHT;
        let mut steps = vec![Input { bound_down: e.bit() | wheel.bit(), wheel: -3, ..Input::default() }];
        steps.push(Input { mouse: [12, -4], ..Input::default().hold(Key::W) });
        steps.push(Input { bound_up: wheel.bit(), ..Input::default().hold(Key::W) });
        steps.push(Input::default().hold(Key::W));
        let script = Script { steps, ..Script::default() };
        let text = script.to_text();
        assert_eq!(Script::parse(&text).unwrap(), script, "{text}");
        assert!(
            text.contains("key-down e\nkey-down mouse-right\nwheel -3\nwait 1\nmouse-move 12 -4\nhold W 1\n"),
            "{text}"
        );
        assert!(text.contains("key-up mouse-right\nhold W 2\n"), "{text}");
        for (bad, wanted) in [
            ("key-down escape\nwait 1", "line 1: key-down needs a key"),
            ("wheel 1.5\nwait 1", "whole notches"),
            ("mouse-move 1\nwait 1", "DX DY"),
            ("key-down e\nkey-down e\nwait 1", "line 2: key-down e is already"),
            ("wheel 2", "needs a frame after it"),
        ] {
            let err = Script::parse(bad).unwrap_err();
            assert!(err.contains(wanted), "{bad}: {err}");
        }
    }

    #[test]
    fn the_world_line_reads_back_and_a_script_without_one_means_the_demo() {
        let worlds = [None, Some(WorldTag::Demo), Some(WorldTag::Stress { objects: 1 })];
        for world in worlds.into_iter().chain([Some(WorldTag::Textured { objects: 9 })]) {
            let script = Script { world, steps: vec![Input::default()], ..Script::default() };
            assert_eq!(Script::parse(&script.to_text()).unwrap().world, world);
        }
        for (bad, wanted) in [("world city\nwait 1", "'stress N' or 'textured N'"), ("world stress 0\nwait 1", "1 to")]
        {
            assert!(Script::parse(bad).unwrap_err().contains(wanted), "{bad}");
        }
        let late = Script::parse("wait 1\nworld demo").unwrap_err();
        assert!(late.contains("before the first frame"), "{late}");
    }

    #[test]
    fn expect_lines_land_on_their_step_and_read_back() {
        let text =
            "expect score 0\nhold W 10\nexpect gone coin 1\nexpect exists door\nhold W 5\nwait 2\nexpect at-start\n";
        let script = Script::parse(text).unwrap();
        let steps: Vec<usize> = script.expects.iter().map(|e| e.step).collect();
        assert_eq!(steps, [0, 10, 10, 17]);
        let written = script.to_text();
        assert!(written.ends_with("expect score 0\nhold W 10\nexpect gone coin 1\nexpect exists door\nhold W 5\nwait 2\nexpect at-start\n"), "{written}");
        assert_eq!(Script::parse(&written).unwrap(), script);
        let err = Script::parse("press V\nexpect score 1\nwait 1").unwrap_err();
        assert!(err.contains("line 2: expect can't come between press"), "{err}");
        // (`expect scene NAME` is a check now: an unknown word stays an error.)
        assert!(Script::parse("expect weather 3").unwrap_err().contains("line 1: expect needs"));
    }

    #[test]
    fn the_scene_line_reads_back_with_its_spaces() {
        let scene = Some("my scenes/coins.scene".to_string());
        let script = Script { scene: scene.clone(), steps: vec![Input::default()], ..Script::default() };
        let text = script.to_text();
        assert!(text.contains("\nscene my scenes/coins.scene\n"), "{text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
    }

    #[test]
    fn a_recorded_scene_line_keeps_its_fingerprint() {
        let scene = Some("my scenes/coins.scene".to_string());
        let fingerprint = Some(0x03fa_d0bd_5488_b37b);
        let script = Script { scene, fingerprint, steps: vec![Input::default()], ..Script::default() };
        let text = script.to_text();
        assert!(text.contains("\nscene my scenes/coins.scene 03fad0bd5488b37b\n"), "{text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
        let by_hand = Script::parse("scene coins.scene\nwait 1").unwrap();
        assert_eq!((by_hand.scene.as_deref(), by_hand.fingerprint), (Some("coins.scene"), None));
    }

    #[test]
    fn a_recording_replays_to_the_very_same_camera_time_and_settings() {
        // What the window does: fly a while, switch to the depth view, start
        // recording, then fly with mouse turns and presses.
        let mut settings = RenderSettings::default();
        let start = Camera::new(Vec3::new(0.3, 3.1, 9.7)).looking_at(Vec3::new(0.1, 1.0, 0.2));
        let mut player = Player::new(start, 1.0, false);
        for i in 0..37 {
            let input = Input::default().hold(Key::D);
            player.advance(&if i == 3 { input.press(Toggle::View) } else { input }, &mut settings);
        }
        player.restart_clock();
        let (camera, time) = (Some(player.camera), Some(player.time()));
        let settings_now = StartSettings::of(&settings);
        let mut recording = Script { camera, time, settings: settings_now, ..Script::default() };
        for i in 0..200 {
            let mouse =
                [radians_to_milli_degrees(0.0137 * (i % 7) as f32), radians_to_milli_degrees(-0.0051 * (i % 3) as f32)];
            let mut input = Input { turn: mouse, ..Input::default() }.hold(Key::W);
            if i % 50 == 0 {
                input = input.press(Toggle::Pause).press(Toggle::View).hold(Key::Shift);
            }
            player.advance(&input, &mut settings);
            recording.steps.push(input);
        }
        // What `lumel play` does with the saved file.
        let script = Script::parse(&recording.to_text()).unwrap();
        let mut replay = Player::new(script.camera.unwrap(), script.time.unwrap(), script.paused);
        let mut replay_settings = RenderSettings::default();
        script.settings.apply(&mut replay_settings);
        for input in &script.steps {
            replay.advance(input, &mut replay_settings);
        }
        assert_eq!(replay, player, "bit for bit");
        assert_eq!(replay_settings, settings);
    }

    #[test]
    fn a_recording_started_mid_jump_replays_bit_for_bit() {
        // Walk and jump a while, then start recording in the air.
        let mut settings = RenderSettings::default();
        let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.7, 5.0)), 1.0, false);
        let walk_jump = |i: u32| {
            let input = Input { turn: [(i % 5) as i32 * 300, 0], ..Input::default() }.hold(Key::W);
            if i % 40 < 12 {
                input.hold(Key::Space)
            } else {
                input
            }
        };
        player.advance(&Input::default().press(Toggle::Mode), &mut settings);
        for i in 0..50 {
            player.advance(&walk_jump(i), &mut settings);
        }
        assert!(!player.walker.on_ground, "recording starts in the air");
        player.restart_clock();
        let (camera, time, mode, walker) =
            (Some(player.camera), Some(player.time()), Some(player.mode), Some(player.walker));
        let mut recording = Script { camera, time, mode, walker, ..Script::default() };
        for i in 50..300 {
            let input = if i == 200 { walk_jump(i).press(Toggle::Mode) } else { walk_jump(i) };
            player.advance(&input, &mut settings);
            recording.steps.push(input);
        }
        let text = recording.to_text();
        assert!(text.contains("\nmode walk\nwalk-state "), "{text}");
        let script = Script::parse(&text).unwrap();
        assert_eq!(script, recording);
        let mut replay = Player::of_script(&script, Camera::new(Vec3::ZERO), 0.0, Mode::Fly);
        for input in &script.steps {
            replay.advance(input, &mut RenderSettings::default());
        }
        assert_eq!(replay, player, "bit for bit");
        assert_eq!(player.mode, Mode::Fly, "G was pressed and recorded");
    }

    #[test]
    fn a_resize_is_written_on_its_step_and_reads_back() {
        let resized = Input { resize: Some([800, 450]), ..Input::default().hold(Key::W) };
        let script =
            Script { steps: vec![Input::default(), resized, Input::default().hold(Key::W)], ..Script::default() };
        let text = script.to_text();
        assert!(text.ends_with("wait 1\nui-size 800 450\nhold W 2\n"), "{text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
        assert!(Script::parse("ui-size 0 5\nwait 1").unwrap_err().contains("line 1: ui-size needs pixels"));
    }

    #[test]
    fn typed_text_and_edit_keys_are_written_on_their_step_and_read_back() {
        use crate::ui::field::Edit;
        let typed = format!("Zoë \"#1\"{}{}", Edit::Left.code(true, true), Edit::Undo.code(false, false));
        let steps = vec![Input::default(); 4];
        let script = Script { steps, typed: vec![(1, typed), (2, "x".into())], ..Script::default() };
        let text = script.to_text();
        let want = "wait 1\ntype \"Zoë \"#1\"\"\nedit ctrl+shift+left\nedit undo\nwait 1\ntype \"x\"\nwait 2\n";
        assert!(text.ends_with(want), "{text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
        assert!(Script::parse("edit ctrl+up\nwait 1").unwrap_err().contains("line 1: edit needs"));
        assert!(Script::parse("type hello\nwait 1").unwrap_err().contains("in quotes"));
    }

    #[test]
    fn a_new_dpi_is_written_on_its_step_and_reads_back() {
        let moved = Input { dpi: Some(144), ..Input::default() };
        let script = Script { steps: vec![Input::default(), moved, Input::default()], ..Script::default() };
        let text = script.to_text();
        assert!(text.ends_with("wait 1\nui-dpi 144\nwait 2\n"), "{text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
        assert!(Script::parse("ui-dpi 9\nwait 1").unwrap_err().contains("line 1: ui-dpi needs 48 to 480"));
    }

    #[test]
    fn the_engine_the_check_mark_and_step_hashes_read_back() {
        let hashes: Vec<u32> = (0..130).map(|i: u32| i.wrapping_mul(0x9e37_79b9)).collect();
        let engine = Some("0.1.0".to_string());
        let steps = vec![Input::default(); 130];
        let script = Script { engine, check: true, hashes, steps, ..Script::default() };
        let text = script.to_text();
        assert!(text.contains("\nengine 0.1.0\ncheck\n"), "{text}");
        assert!(text.contains("\nhashes 61 "), "a line a second: {text}");
        assert_eq!(Script::parse(&text).unwrap(), script);
        for (bad, wanted) in [
            ("wait 1\nhashes 2 00000000", "line 2: hashes must go on from frame 1"),
            ("wait 1\nhashes 1 xyz", "8-digit hex"),
            ("wait 1\nhashes 1", "needs FRAME"),
            ("wait 1\ncheck", "must come before the first frame"),
        ] {
            let err = Script::parse(bad).unwrap_err();
            assert!(err.contains(wanted), "{bad}: {err}");
        }
    }

    #[test]
    fn degrees_text_is_short_and_exact() {
        assert_eq!(
            [degrees_text(45_500), degrees_text(-1), degrees_text(0), degrees_text(-90_000)],
            ["45.5", "-0.001", "0", "-90"]
        );
    }
}
