//! Input scripts: plain text saying what is held, turned and pressed, frame
//! by frame (60 frames a second). People and agents write them by hand; the
//! window records them (R); `rust3d play` replays them exactly.
//!
//! ```text
//! # a comment
//! camera X Y Z YAW PITCH        start here, angles in degrees    (optional, at the top)
//! time SECONDS                  animation time at the start      (optional, at the top)
//! paused                        start with the animation stopped (optional, at the top)
//! wait N                        nothing held for N frames
//! hold KEY... N                 keys held for N frames: W A S D Space Q Shift Up Down Left Right
//! turn RIGHT UP N               turn by these degrees, spread evenly over N frames
//! hold KEY... turn RIGHT UP N   both at once
//! press KEY                     flip a setting on the next frame: F shadows,
//!                               T anti-aliasing, V view, B boxes, P pause
//! ```

use super::{Input, Key, Toggle};
use crate::camera::Camera;
use crate::math::Vec3;

/// Longest script accepted: one hour of frames.
pub const MAX_FRAMES: usize = 60 * 60 * 60;
/// Largest turn accepted on one line, in degrees.
const MAX_TURN_DEGREES: f64 = 1_000_000.0;

/// A parsed script: where to start and one [`Input`] per frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub camera: Option<Camera>,
    pub time: Option<f32>,
    pub paused: bool,
    pub steps: Vec<Input>,
}

impl Script {
    /// Reads a script. Errors name the line: "line 4: ...".
    pub fn parse(text: &str) -> Result<Script, String> {
        let mut script = Script::default();
        let mut pending = Input::default();
        let mut last_press_line = None;
        for (number, raw) in text.lines().enumerate().map(|(i, l)| (i + 1, l)) {
            let words: Vec<&str> = raw.split('#').next().unwrap_or("").split_whitespace().collect();
            let Some((&command, args)) = words.split_first() else { continue };
            let at = |message: String| format!("line {number}: {message}");
            let header = |name: &str| {
                if script.steps.is_empty() && last_press_line.is_none() {
                    Ok(())
                } else {
                    Err(at(format!("'{name}' must come before the first frame")))
                }
            };
            match command.to_ascii_lowercase().as_str() {
                "camera" => {
                    header("camera")?;
                    let [x, y, z, yaw, pitch] = args else { return Err(at("camera needs X Y Z YAW PITCH".into())) };
                    let n = |s: &str| number_arg::<f32>(s).map_err(at);
                    let angle = |s: &str| number_arg::<f64>(s).map(|d| d.to_radians() as f32).map_err(at);
                    let position = Vec3::new(n(x)?, n(y)?, n(z)?);
                    let (yaw, pitch) = (angle(yaw)?, angle(pitch)?);
                    let mut camera = Camera::new(position);
                    camera.rotate(yaw, pitch);
                    script.camera = Some(camera);
                }
                "time" => {
                    header("time")?;
                    let [t] = args else { return Err(at("time needs SECONDS".into())) };
                    script.time = Some(number_arg::<f32>(t).map_err(at)?);
                }
                "paused" => {
                    header("paused")?;
                    script.paused = true;
                }
                "press" => {
                    let [key] = args else { return Err(at("press needs one key: F, T, V, B or P".into())) };
                    let toggle = Toggle::from_key_name(key)
                        .ok_or_else(|| at(format!("press needs F, T, V, B or P, got '{key}'")))?;
                    pending = pending.press(toggle);
                    last_press_line = Some(number);
                }
                "wait" | "hold" | "turn" => {
                    let (turns, held) = frames_line(command, args).map_err(at)?;
                    if script.steps.len() + turns.len() > MAX_FRAMES {
                        return Err(at(format!("the script is longer than {MAX_FRAMES} frames (one hour)")));
                    }
                    for (i, turn) in turns.into_iter().enumerate() {
                        let pressed = if i == 0 { std::mem::take(&mut pending).pressed } else { 0 };
                        script.steps.push(Input { pressed, turn, ..held });
                    }
                    last_press_line = None;
                }
                other => {
                    return Err(at(format!(
                        "unknown command '{other}' (wait, hold, turn, press, camera, time, paused)"
                    )))
                }
            }
        }
        if let Some(line) = last_press_line {
            return Err(format!("line {line}: press needs a frame after it (add 'wait 1')"));
        }
        Ok(script)
    }

    /// Writes the script as text that [`Script::parse`] reads back exactly.
    /// Frames that repeat the same input become one line.
    pub fn to_text(&self) -> String {
        let mut out = String::from("# rust3d input script (60 frames a second). Replay: rust3d play FILE\n");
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
        let mut i = 0;
        while i < self.steps.len() {
            let first = self.steps[i];
            let plain = first.without_presses();
            let n = 1 + self.steps[i + 1..].iter().take_while(|&&s| s == plain).count();
            for toggle in first.pressed_toggles() {
                out += &format!("press {}\n", toggle.key_name());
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
        out
    }
}

/// A `wait`, `hold` or `turn` line: the turn of each frame, and an input
/// with the held keys.
fn frames_line(command: &str, args: &[&str]) -> Result<(Vec<[i32; 2]>, Input), String> {
    let command = command.to_ascii_lowercase();
    let Some((count, rest)) = args.split_last() else { return Err(format!("{command} needs a number of frames")) };
    let frames: usize = count
        .parse()
        .ok()
        .filter(|&n| n > 0)
        .ok_or(format!("{command} needs a whole number of frames above 0 at the end, got '{count}'"))?;
    if frames > MAX_FRAMES {
        return Err(format!("{frames} frames is longer than one hour"));
    }
    let mut held = Input::default();
    // The words after "turn", if the line turns.
    let turn_words: Option<&[&str]> = match command.as_str() {
        "wait" if rest.is_empty() => None,
        "wait" => return Err(format!("wait takes only a number of frames, got '{}'", args.join(" "))),
        "turn" => Some(rest),
        _ => {
            let keys = rest.iter().take_while(|w| !w.eq_ignore_ascii_case("turn")).count();
            if keys == 0 {
                return Err("hold needs at least one key".into());
            }
            for word in &rest[..keys] {
                let key = Key::from_name(word)
                    .ok_or(format!("unknown key '{word}' (W A S D Space Q Shift Up Down Left Right)"))?;
                held = held.hold(key);
            }
            rest[keys..].split_first().map(|(_turn, words)| words)
        }
    };
    let turns = match turn_words {
        None => vec![[0, 0]; frames],
        Some([right, up]) => turn_frames(right, up, frames)?,
        Some(_) => return Err("expected 'turn RIGHT UP' before the number of frames".into()),
    };
    Ok((turns, held))
}

/// A turn of RIGHT and UP degrees spread over `frames`: each frame's share
/// in thousandths of a degree, adding up to the exact total.
fn turn_frames(right: &str, up: &str, frames: usize) -> Result<Vec<[i32; 2]>, String> {
    let total = |s: &str| -> Result<i64, String> {
        let degrees: f64 = number_arg(s)?;
        if degrees.abs() > MAX_TURN_DEGREES {
            return Err(format!("a turn of {degrees} degrees is too large"));
        }
        Ok((degrees * 1000.0).round() as i64)
    };
    let (right, up) = (total(right)?, total(up)?);
    let n = frames as i64;
    let share = |total: i64, i: i64| ((i + 1) * total).div_euclid(n) - (i * total).div_euclid(n);
    Ok((0..n).map(|i| [share(right, i) as i32, share(up, i) as i32]).collect())
}

/// A finite number. Positions and times are read straight as `f32`, so the
/// text a recording writes reads back to the very same value.
fn number_arg<T: std::str::FromStr + Into<f64> + Copy>(s: &str) -> Result<T, String> {
    s.parse::<T>().ok().filter(|&v| v.into().is_finite()).ok_or(format!("expected a number, got '{s}'"))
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

    #[test]
    fn reads_every_command() {
        let s = Script::parse(
            "# fly in\ncamera 1 2 3 90 -10\ntime 2.5\npaused\nwait 2\nhold w shift 3  # fast\npress V\nturn 10 -5 4\nhold A turn 3 0 2\n",
        )
        .unwrap();
        let c = s.camera.unwrap();
        assert_eq!(c.position, Vec3::new(1.0, 2.0, 3.0));
        assert!((c.yaw.to_degrees() - 90.0).abs() < 1e-4 && (c.pitch.to_degrees() + 10.0).abs() < 1e-4);
        assert_eq!((s.time, s.paused, s.steps.len()), (Some(2.5), true, 11));
        assert!(s.steps[2].is_held(Key::W) && s.steps[2].is_held(Key::Shift) && !s.steps[1].is_held(Key::W));
        assert!(
            s.steps[5].is_pressed(Toggle::View) && !s.steps[6].is_pressed(Toggle::View),
            "press lands on one frame"
        );
        let right: i32 = s.steps[5..9].iter().map(|i| i.turn[0]).sum();
        assert_eq!((right, s.steps[5].turn), (10_000, [2500, -1250]));
        assert!(s.steps[10].is_held(Key::A) && s.steps[10].turn == [1500, 0]);
    }

    #[test]
    fn uneven_turns_still_add_up_exactly() {
        let s = Script::parse("turn 1 -0.001 3").unwrap();
        assert_eq!(s.steps.iter().map(|i| i.turn[0]).sum::<i32>(), 1000);
        assert_eq!(s.steps.iter().map(|i| i.turn[1]).sum::<i32>(), -1);
    }

    #[test]
    fn writing_and_reading_back_gives_the_same_script() {
        let mut camera = Camera::new(Vec3::new(0.1, 3.2, -7.7));
        camera.rotate(0.123_456_7, -0.3);
        let mut steps = vec![Input::default(); 5];
        steps.extend([Input::default().hold(Key::W).press(Toggle::Boxes), Input::default().hold(Key::W)]);
        steps.extend((0..4).map(|i| Input { turn: [287 * i, -33], ..Input::default().hold(Key::D) }));
        steps.push(Input { turn: [5, 0], ..Input::default() }.press(Toggle::Pause).press(Toggle::View));
        let script = Script { camera: Some(camera), time: Some(1.0 + 1.0 / 3.0), paused: true, steps };
        let text = script.to_text();
        assert_eq!(Script::parse(&text).unwrap(), script, "{text}");
        assert!(text.contains("press B\nhold W 2\n"), "{text}");
    }

    #[test]
    fn a_recording_replays_to_the_very_same_camera_and_time() {
        use crate::control::{radians_to_milli_degrees, Player};
        use crate::render::RenderSettings;
        // What the window does: fly a while, start recording, fly with mouse turns.
        let mut settings = RenderSettings::default();
        let start = Camera::new(Vec3::new(0.3, 3.1, 9.7)).looking_at(Vec3::new(0.1, 1.0, 0.2));
        let mut player = Player::new(start, 1.0, false);
        for _ in 0..37 {
            player.advance(&Input::default().hold(Key::D), &mut settings);
        }
        player.restart_clock();
        let mut recording =
            Script { camera: Some(player.camera), time: Some(player.time()), paused: false, steps: vec![] };
        for i in 0..200 {
            let mouse =
                [radians_to_milli_degrees(0.0137 * (i % 7) as f32), radians_to_milli_degrees(-0.0051 * (i % 3) as f32)];
            let mut input = Input { turn: mouse, ..Input::default() }.hold(Key::W);
            if i % 50 == 0 {
                input = input.press(Toggle::Pause).hold(Key::Shift);
            }
            player.advance(&input, &mut settings);
            recording.steps.push(input);
        }
        // What `rust3d play` does with the saved file.
        let script = Script::parse(&recording.to_text()).unwrap();
        let mut replay = Player::new(script.camera.unwrap(), script.time.unwrap(), script.paused);
        let mut replay_settings = RenderSettings::default();
        for input in &script.steps {
            replay.advance(input, &mut replay_settings);
        }
        assert_eq!(replay, player, "bit for bit");
    }

    #[test]
    fn errors_name_the_line() {
        for (text, wanted) in [
            ("wait 1\njump 3", "line 2: unknown command 'jump'"),
            ("hold X 3", "line 1: unknown key 'X'"),
            ("hold 3", "line 1: hold needs at least one key"),
            ("wait", "line 1: wait needs a number"),
            ("wait 0", "above 0"),
            ("wait 1 2", "wait takes only"),
            ("turn 5 3", "turn RIGHT UP"),
            ("turn x 0 3", "expected a number, got 'x'"),
            ("wait 1\ncamera 0 0 0 0 0", "line 2: 'camera' must come before"),
            ("press V", "line 1: press needs a frame after it"),
            ("press Z\nwait 1", "F, T, V, B or P"),
            ("wait 300000", "longer than one hour"),
        ] {
            let err = Script::parse(text).unwrap_err();
            assert!(err.contains(wanted), "{text:?}: {err}");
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
