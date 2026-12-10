//! Input scripts: plain text saying what is held, turned and pressed, frame
//! by frame (60 frames a second). People and agents write them by hand; the
//! window records them (R, see `record`); `lumel play` replays them exactly.
//!
//! ```text
//! # a comment
//! world demo | world stress N | world textured N
//!                               the built-in world it was made in (optional, at the top; demo if left out)
//! scene FILE.scene [FINGERPRINT]  or the scene file it was made in, relative to the script (optional, at the top);
//!                               recordings add the scene's fingerprint (16 hex digits) and `play`
//!                               refuses a scene that has changed since
//! camera X Y Z YAW PITCH       start here, angles in degrees    (optional, at the top)
//! time SECONDS                  animation time at the start      (optional, at the top)
//! paused                        start with the animation stopped (optional, at the top)
//! mode walk|fly                 start walking or flying (optional, at the top; recordings always say)
//! walk-state VX VY VZ ground|air COYOTE BUFFER held|free ON|- PX PY PZ SX SY SZ|-
//!                               the walking body's exact state (recordings made while walking)
//! ui-size W H                   the window was resized on the next frame (recordings write it)
//! ui-dpi N                      the screen's dots per inch from the next frame (recordings write it)
//! type "TEXT"                   TEXT is typed on the next frame (into the focused text field)
//! edit [ctrl+][shift+]KEY       an edit key on the next frame: left right home end backspace delete
//!                               enter select-all copy cut undo redo
//! view NAME                     start in this view: lit depth normals shadow objects (optional, at the top)
//! shadows on|off                also antialias on|off and boxes on|off (optional, at the top)
//! wait N                        nothing held for N frames
//! hold KEY... N                 keys held for N frames: W A S D Space Q Shift Up Down Left Right
//! turn RIGHT UP N               turn by these degrees, spread evenly over N frames
//! hold KEY... turn RIGHT UP N   both at once
//! press KEY                     flip a setting on the next frame: F shadows,
//!                               T anti-aliasing, V view, B boxes, P pause, G walk or fly;
//!                               or a menu key: up down left right enter (or space) escape click
//! mouse X Y                     the mouse moves to pixel X Y on the next frame (menus: hover)
//! click PATH                    on the next frame, click the middle of the UI element PATH
//! use-camera NAME               the scene's camera NAME goes live at the next frame (blending as the scene says)
//! key-down KEY   key-up KEY     on the next frame, a bound key or mouse button goes down or up
//! wheel N                       on the next frame, the scroll wheel turns N notches (up positive)
//! mouse-move DX DY              on the next frame, the mouse moves by these counts (bound axes)
//!                               (these four only reach a scene's `bind` lines: see `bind`)
//! set camera NAME PROPERTY VALUE... [SECONDS]   also add ..., play-track NAME, stop-track NAME:
//!                               a command runs before the next frame (the forms are in `command`)
//! ui FILE.ui                    also run this UI file, relative to the script (optional, at the top)
//! ui-state ...                  the UI's state at the start (recordings: `ui::UiState::to_words`)
//! expect ...                    what must be true here (see `expect`): score N, gone NAME,
//!                               exists NAME, at-start, on-ground, in-air,
//!                               near NAME R, standing-on NAME, focus PATH, visible PATH,
//!                               hidden PATH, text PATH "TEXT", camera NAME,
//!                               camera-distance MIN MAX, target-visible
//! always ...                    an expect true here and after every step to the end
//! engine VERSION                the lumel that recorded it (recordings write it; at the top)
//! check                         a saved play-through `lumel checks` replays (at the top)
//! hashes FRAME HEX...           each step's state hash from FRAME on (recordings write them)
//! ```

use super::expect::{Expect, Expectation};
use super::{Input, Key, Mode, Toggle, UiKey, Walker};
use crate::camera::Camera;
use crate::math::Vec3;
use crate::render::{RenderSettings, View};

/// Longest script accepted: one hour of frames.
pub const MAX_FRAMES: usize = 60 * 60 * 60;
/// Largest angle accepted, in degrees.
const MAX_DEGREES: f64 = 1_000_000.0;

/// A parsed script: where to start and one [`Input`] per frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    /// The world the script was made in; `None` means the demo world.
    pub world: Option<WorldTag>,
    /// The scene file the script was made in, as written (relative to the
    /// script's folder unless absolute). A script names a world or a scene.
    pub scene: Option<String>,
    /// The scene's fingerprint when the script was recorded (`SceneFile::fingerprint`);
    /// `None` in hand-written scripts, which then play any version of the scene.
    pub fingerprint: Option<u64>,
    pub camera: Option<Camera>,
    pub time: Option<f32>,
    pub paused: bool,
    /// `None`: the default (flying).
    pub mode: Option<Mode>,
    /// The walking body at the start; `None` stands still where the camera is.
    pub walker: Option<Walker>,
    pub settings: StartSettings,
    pub steps: Vec<Input>,
    /// What must be true after a number of steps, in script order.
    pub expects: Vec<Expectation>,
    /// UI files to run besides the scene's, as written (relative to the script's folder).
    pub ui: Vec<String>,
    /// The UI's state at the start, as words (`None`: the files' own start).
    pub ui_state: Option<String>,
    /// `click PATH` lines: the step whose input clicks, and the element.
    pub clicks: Vec<(usize, String)>,
    /// `use-camera NAME` lines: the step before which that camera is asked for, and its name.
    pub cameras: Vec<(usize, String)>,
    /// Command lines (`set`, `add`, `play-track`, `stop-track`): the step before which each runs.
    pub commands: Vec<(usize, super::command::Command)>,
    /// `type` and `edit` lines: the step whose input types them, and the
    /// characters (edit keys as `ui::field::Edit` characters).
    pub typed: Vec<(usize, String)>,
    /// The lumel version that recorded it (`engine` line; `None` by hand).
    pub engine: Option<String>,
    /// A saved play-through `lumel checks` replays (`check` line).
    pub check: bool,
    /// The game state's hash after each step, frame 1 first (`hashes` lines;
    /// `Game::state_hash`); may stop short of the steps.
    pub hashes: Vec<u32>,
}

/// A built-in world named in a script's `world` line (`demo::World` builds it;
/// this module comes before `demo`, so it only names it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTag {
    Demo,
    Stress { objects: usize },
    Textured { objects: usize },
}

/// Most objects a `world stress N` line accepts (the same limit as `--objects`).
pub const MAX_WORLD_OBJECTS: usize = 1_000_000;

/// The render settings a script starts with; `None` keeps what the player has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartSettings {
    pub view: Option<View>,
    pub shadows: Option<bool>,
    pub antialias: Option<bool>,
    pub boxes: Option<bool>,
}

impl StartSettings {
    /// All four, as `settings` has them.
    pub fn of(settings: &RenderSettings) -> Self {
        Self {
            view: Some(settings.view),
            shadows: Some(settings.shadows),
            antialias: Some(settings.antialias),
            boxes: Some(settings.boxes),
        }
    }

    /// Sets the ones the script names.
    pub fn apply(&self, settings: &mut RenderSettings) {
        settings.view = self.view.unwrap_or(settings.view);
        settings.shadows = self.shadows.unwrap_or(settings.shadows);
        settings.antialias = self.antialias.unwrap_or(settings.antialias);
        settings.boxes = self.boxes.unwrap_or(settings.boxes);
    }
}

impl Script {
    /// Reads a script. Errors name the line: "line 4: ...".
    pub fn parse(text: &str) -> Result<Script, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text); // a byte-order mark some editors add
        let mut script = Script::default();
        let mut pending = Input::default();
        let mut last_press_line = None;
        for (number, raw) in text.lines().enumerate().map(|(i, l)| (i + 1, l)) {
            let words: Vec<&str> = split_comment(raw).0.split_whitespace().collect();
            let Some((&command, args)) = words.split_first() else { continue };
            let command = command.to_ascii_lowercase();
            let at = |message: String| format!("line {number}: {message}");
            let at_the_top = script.steps.is_empty() && last_press_line.is_none();
            let start_only = [
                "world",
                "scene",
                "camera",
                "time",
                "paused",
                "mode",
                "walk-state",
                "view",
                "shadows",
                "antialias",
                "boxes",
                "ui",
                "ui-state",
                "engine",
                "check",
            ];
            if !at_the_top && start_only.contains(&command.as_str()) {
                return Err(at(format!("'{command}' must come before the first frame")));
            }
            // The old name, refused before the match (so not a line the help lists).
            if command == "level" {
                return Err(at("levels are now scenes: write the line as scene FILE.scene".into()));
            }
            let one = |what: &str| match args {
                [value] => Ok(*value),
                _ => Err(at(format!("{command} needs {what}"))),
            };
            match command.as_str() {
                "world" => {
                    script.world = Some(match args {
                        [name] if name.eq_ignore_ascii_case("demo") => WorldTag::Demo,
                        [name, n] if name.eq_ignore_ascii_case("stress") || name.eq_ignore_ascii_case("textured") => {
                            let objects = n.parse::<usize>().ok().filter(|&n| n > 0 && n <= MAX_WORLD_OBJECTS);
                            let objects = objects.ok_or_else(|| {
                                at(format!("world {name} needs 1 to {MAX_WORLD_OBJECTS} objects, got '{n}'"))
                            })?;
                            match name.eq_ignore_ascii_case("stress") {
                                true => WorldTag::Stress { objects },
                                false => WorldTag::Textured { objects },
                            }
                        }
                        _ => return Err(at("world needs 'demo', 'stress N' or 'textured N'".into())),
                    })
                }
                // The path is the rest of the line: it may have spaces (single ones; runs become one).
                "scene" if args.is_empty() => return Err(at("scene needs the scene file's path".into())),
                // A recorder's line ends with the scene's fingerprint: 16 hex digits.
                "scene" => {
                    let fingerprint = match args {
                        [.., last]
                            if args.len() > 1 && last.len() == 16 && last.bytes().all(|b| b.is_ascii_hexdigit()) =>
                        {
                            u64::from_str_radix(last, 16).ok()
                        }
                        _ => None,
                    };
                    let path = if fingerprint.is_some() { &args[..args.len() - 1] } else { args };
                    (script.scene, script.fingerprint) = (Some(path.join(" ")), fingerprint);
                }
                "camera" => {
                    let [x, y, z, yaw, pitch] = args else { return Err(at("camera needs X Y Z YAW PITCH".into())) };
                    let n = |s: &str| number_arg::<f32>(s).map_err(at);
                    let angle = |s: &str| degrees_arg(s).map(|d| d.to_radians() as f32).map_err(at);
                    let mut camera = Camera::new(Vec3::new(n(x)?, n(y)?, n(z)?));
                    camera.rotate(angle(yaw)?, angle(pitch)?);
                    script.camera = Some(camera);
                }
                "time" => script.time = Some(number_arg::<f32>(one("SECONDS")?).map_err(at)?),
                "paused" => script.paused = true,
                "mode" => {
                    let name = one("walk or fly")?;
                    let mode =
                        Mode::from_name(name).ok_or_else(|| at(format!("mode needs walk or fly, got '{name}'")))?;
                    script.mode = Some(mode);
                }
                "walk-state" => script.walker = Some(Walker::from_words(args).map_err(at)?),
                "view" => {
                    let name = one("a view name")?;
                    let view = View::from_name(&name.to_ascii_lowercase()).ok_or_else(|| {
                        let names: Vec<&str> = View::ALL.iter().map(|v| v.name()).collect();
                        at(format!("view needs one of {}, got '{name}'", names.join(", ")))
                    })?;
                    script.settings.view = Some(view);
                }
                "shadows" | "antialias" | "boxes" => {
                    let on = match one("on or off")?.to_ascii_lowercase().as_str() {
                        "on" => true,
                        "off" => false,
                        other => return Err(at(format!("{command} needs on or off, got '{other}'"))),
                    };
                    let s = &mut script.settings;
                    *match command.as_str() {
                        "shadows" => &mut s.shadows,
                        "antialias" => &mut s.antialias,
                        _ => &mut s.boxes,
                    } = Some(on);
                }
                "press" => {
                    let key = one("one key: F, T, V, B, P or G, or a menu key")?;
                    let again = || at(format!("{key} is already pressed for the next frame; put 'wait 1' between"));
                    match (Toggle::from_key_name(key), UiKey::from_name(key)) {
                        (Some(toggle), _) if pending.is_pressed(toggle) => return Err(again()),
                        (Some(toggle), _) => pending = pending.press(toggle),
                        (None, Some(k)) if pending.is_ui_pressed(k) => return Err(again()),
                        (None, Some(k)) => pending = pending.press_ui(k),
                        (None, None) => {
                            return Err(at(format!(
                                "press needs F, T, V, B, P or G, or a menu key (up, down, left, right, enter, \
                                 space, escape, click, right-click, release), got '{key}'"
                            )))
                        }
                    }
                    last_press_line = Some(number);
                }
                "mouse" => {
                    let [x, y] = args else { return Err(at("mouse needs X Y in pixels".into())) };
                    let n = |s: &str| s.parse::<i16>().map_err(|_| at(format!("mouse needs whole pixels, got '{s}'")));
                    pending.pointer = Some([n(x)?, n(y)?]);
                    last_press_line = Some(number);
                }
                "ui-size" => {
                    let [w, h] = args else { return Err(at("ui-size needs WIDTH HEIGHT in pixels".into())) };
                    let n = |s: &str| {
                        s.parse::<u16>()
                            .ok()
                            .filter(|&n| n > 0)
                            .ok_or_else(|| at(format!("ui-size needs pixels, got '{s}'")))
                    };
                    pending.resize = Some([n(w)?, n(h)?]);
                    last_press_line = Some(number);
                }
                "type" | "edit" => {
                    let add = if command == "type" {
                        // Everything between the first and last quote, `#` and quotes too.
                        let (open, close) = (raw.find('"'), raw.rfind('"'));
                        match (open, close) {
                            (Some(a), Some(b)) if a < b => raw[a + 1..b].to_string(),
                            _ => return Err(at("type needs the text in quotes, like type \"hello\"".into())),
                        }
                    } else {
                        let keys = one("an edit key, like edit ctrl+shift+left")?;
                        let c = crate::ui::field::Edit::read(keys).ok_or_else(|| {
                            let names: Vec<&str> = crate::ui::field::Edit::ALL.iter().map(|e| e.name()).collect();
                            at(format!("edit needs [ctrl+][shift+] and one of: {}, got '{keys}'", names.join(", ")))
                        })?;
                        c.to_string()
                    };
                    match script.typed.last_mut() {
                        Some((step, text)) if *step == script.steps.len() => text.push_str(&add),
                        _ => script.typed.push((script.steps.len(), add)),
                    }
                    last_press_line = Some(number);
                }
                "ui-dpi" => {
                    let n = one("dots per inch, like ui-dpi 144")?;
                    let (lo, hi) = crate::ui::DPIS;
                    let dpi = n.parse::<u16>().ok().filter(|d| (lo..=hi).contains(d));
                    pending.dpi =
                        Some(dpi.ok_or_else(|| at(format!("ui-dpi needs {lo} to {hi} dots per inch, got '{n}'")))?);
                    last_press_line = Some(number);
                }
                "click" => {
                    let path = one("one element path, like menu/play")?;
                    script.clicks.push((script.steps.len(), path.to_string()));
                    pending = pending.press_ui(UiKey::Click);
                    last_press_line = Some(number);
                }
                "use-camera" => {
                    let name = one("one camera name, like use-camera follow")?;
                    script.cameras.push((script.steps.len(), name.to_string()));
                }
                "key-down" | "key-up" => {
                    let name = one("one key or mouse button, like key-down e")?;
                    let button = super::bind::Button::from_name(name)
                        .ok_or_else(|| at(format!("{command} needs a key or mouse button (see bind), got '{name}'")))?;
                    let bits = if command == "key-down" { &mut pending.bound_down } else { &mut pending.bound_up };
                    if *bits & button.bit() != 0 {
                        return Err(at(format!("{command} {name} is already on the next frame; put 'wait 1' between")));
                    }
                    *bits |= button.bit();
                    last_press_line = Some(number);
                }
                "wheel" => {
                    let n = one("whole notches, like wheel -2")?;
                    let n = n.parse::<i16>().map_err(|_| at(format!("wheel needs whole notches, got '{n}'")))?;
                    pending.wheel = pending.wheel.saturating_add(n);
                    last_press_line = Some(number);
                }
                "mouse-move" => {
                    let [x, y] = args else { return Err(at("mouse-move needs DX DY in mouse counts".into())) };
                    let n =
                        |s: &str| s.parse::<i32>().map_err(|_| at(format!("mouse-move needs whole counts, got '{s}'")));
                    pending.mouse = [pending.mouse[0].saturating_add(n(x)?), pending.mouse[1].saturating_add(n(y)?)];
                    last_press_line = Some(number);
                }
                "set" | "add" | "play-track" | "stop-track" | "spawn" | "destroy" => {
                    script.commands.push((script.steps.len(), command_line(&command, args).map_err(at)?));
                }
                "attach" | "detach" | "start" | "stop" | "emit" | "play-sound" | "stop-sound" => {
                    script.commands.push((script.steps.len(), command_line(&command, args).map_err(at)?));
                }
                "load-scene" | "restart-scene" => {
                    script.commands.push((script.steps.len(), command_line(&command, args).map_err(at)?));
                }
                "ui" if args.is_empty() => return Err(at("ui needs a UI file's path".into())),
                "ui" => script.ui.push(args.join(" ")),
                "ui-state" => script.ui_state = Some(args.join(" ")),
                // A recording's own lines (`record.rs`): who made it, a check, each step's state hash.
                "engine" => script.engine = Some(one("the version that recorded it")?.to_string()),
                "check" => script.check = true,
                "hashes" => script.read_hashes(args).map_err(at)?,
                "expect" | "always" => {
                    if last_press_line.is_some() {
                        return Err(at(format!("{command} can't come between press and its frame")));
                    }
                    let check = Expect::parse(args).map_err(at)?;
                    let always = command == "always";
                    script.expects.push(Expectation { step: script.steps.len(), check, always });
                }
                "wait" | "hold" | "turn" => {
                    let (turns, held) = frames_line(&command, args).map_err(at)?;
                    if script.steps.len() + turns.len() > MAX_FRAMES {
                        return Err(at(format!("the script is longer than {MAX_FRAMES} frames (one hour)")));
                    }
                    for (i, turn) in turns.into_iter().enumerate() {
                        let once = if i == 0 { std::mem::take(&mut pending) } else { Input::default() };
                        script.steps.push(Input {
                            pressed: once.pressed,
                            ui: once.ui,
                            pointer: once.pointer,
                            resize: once.resize,
                            dpi: once.dpi,
                            bound_down: once.bound_down,
                            bound_up: once.bound_up,
                            wheel: once.wheel,
                            mouse: once.mouse,
                            turn,
                            ..held
                        });
                    }
                    last_press_line = None;
                }
                other => {
                    return Err(at(format!(
                    "unknown command '{other}' (wait, hold, turn, press, mouse, click, type, edit, ui-size, ui-dpi, \
                         use-camera, expect, always, \
                         world, scene, camera, time, paused, mode, walk-state, view, shadows, antialias, boxes, ui, \
                         ui-state, set, add, play-track, stop-track, key-down, key-up, wheel, mouse-move, \
                         load-scene, restart-scene, engine, check, hashes)"
                )))
                }
            }
        }
        if let Some(line) = last_press_line {
            return Err(format!("line {line}: press needs a frame after it (add 'wait 1')"));
        }
        if script.world.is_some() && script.scene.is_some() {
            return Err("a script names a world or a scene, not both: remove the world or the scene line".into());
        }
        if script.walker.is_some() && script.mode != Some(Mode::Walk) {
            return Err("walk-state needs 'mode walk' at the top".into());
        }
        Ok(script)
    }
}

/// A line split into its words and its comment (the text after the `#`, if
/// any). A `#` right before a digit is part of a name, not a comment:
/// spawned copies are called "coin #3". Scene files read comments the same way.
pub fn split_comment(line: &str) -> (&str, Option<&str>) {
    let bytes = line.as_bytes();
    let at = (0..bytes.len()).find(|&i| bytes[i] == b'#' && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit));
    match at {
        Some(i) => (&line[..i], Some(&line[i + 1..])),
        None => (line, None),
    }
}

/// A command line (`control::command`), run before the next frame.
fn command_line(keyword: &str, args: &[&str]) -> Result<super::command::Command, String> {
    super::command::Command::parse(keyword, args).map_err(|(_, what, fix)| format!("{what} (fix: {fix})"))
}

/// A `wait`, `hold` or `turn` line: the turn of each frame, and an input
/// with the held keys.
fn frames_line(command: &str, args: &[&str]) -> Result<(Vec<[i32; 2]>, Input), String> {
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
    let turn_words: Option<&[&str]> = match command {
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
    let total = |s: &str| degrees_arg(s).map(|degrees| (degrees * 1000.0).round() as i64);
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

/// An angle in degrees, within +-[`MAX_DEGREES`].
fn degrees_arg(s: &str) -> Result<f64, String> {
    let degrees: f64 = number_arg(s)?;
    if degrees.abs() > MAX_DEGREES {
        return Err(format!("an angle of {s} degrees is too large (at most {MAX_DEGREES})"));
    }
    Ok(degrees)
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
    fn start_settings_and_a_byte_order_mark() {
        let s = Script::parse("\u{feff}view Normals\nshadows off\nboxes ON\nwait 1").unwrap();
        let wanted =
            StartSettings { view: Some(View::Normals), shadows: Some(false), antialias: None, boxes: Some(true) };
        assert_eq!(s.settings, wanted);
        let mut settings = RenderSettings::default();
        s.settings.apply(&mut settings);
        assert_eq!(
            (settings.view, settings.shadows, settings.antialias, settings.boxes),
            (View::Normals, false, true, true)
        );
        assert_eq!(StartSettings::of(&settings).antialias, Some(true));
    }

    #[test]
    fn a_hash_before_a_digit_is_part_of_a_name() {
        assert_eq!(split_comment("expect gone coin #3  # gone"), ("expect gone coin #3  ", Some(" gone")));
        assert_eq!(split_comment("wait 1 #x"), ("wait 1 ", Some("x")));
        assert_eq!(split_comment("#"), ("", Some("")));
        let s = Script::parse("expect gone coin #12 # collected\nwait 1").unwrap();
        assert_eq!(s.expects[0].check, Expect::Gone("coin #12".into()));
    }

    #[test]
    fn use_camera_lands_before_the_next_frame() {
        let s = Script::parse("wait 3\nuse-camera room\nwait 1\nexpect camera room").unwrap();
        assert_eq!(s.cameras, [(3, "room".to_string())]);
        assert_eq!(s.expects[0].check, Expect::Camera("room".into()));
        assert!(Script::parse("use-camera\nwait 1").unwrap_err().contains("line 1: use-camera needs one camera name"));
    }

    #[test]
    fn commands_land_before_the_next_frame() {
        let s = Script::parse("wait 2\nset camera follow fov 40 0.5\nplay-track sweep\nwait 1").unwrap();
        assert_eq!(s.commands.len(), 2);
        assert_eq!((s.commands[0].0, s.commands[0].1.to_string()), (2, "set camera follow fov 40 0.5".into()));
        let err = Script::parse("set camera follow fov 400\nwait 1").unwrap_err();
        assert!(err.starts_with("line 1: fov 400 is out of range (fix: use 1 to 170)"), "{err}");
    }

    #[test]
    fn uneven_turns_still_add_up_exactly() {
        let s = Script::parse("turn 1 -0.001 3").unwrap();
        assert_eq!(s.steps.iter().map(|i| i.turn[0]).sum::<i32>(), 1000);
        assert_eq!(s.steps.iter().map(|i| i.turn[1]).sum::<i32>(), -1);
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
            ("press V\nview depth", "line 2: 'view' must come before"),
            ("camera 0 1 5 1e41 0", "line 1: an angle of 1e41 degrees is too large"),
            ("view xray", "lit, depth, normals, shadow, objects, cascades"),
            ("shadows maybe", "line 1: shadows needs on or off"),
            ("press V", "line 1: press needs a frame after it"),
            ("press V\npress V\nwait 1", "line 2: V is already pressed"),
            ("press Z\nwait 1", "F, T, V, B, P or G"),
            ("mode swim\nwait 1", "line 1: mode needs walk or fly, got 'swim'"),
            ("wait 1\nmode walk", "line 2: 'mode' must come before"),
            ("walk-state 0 0 0 ground 0 0 free - 0 0 0 -\nwait 1", "walk-state needs 'mode walk'"),
            ("mode walk\nwalk-state 0 0\nwait 1", "line 2: walk-state needs VX"),
            ("wait 300000", "longer than one hour"),
            ("scene\nwait 1", "line 1: scene needs the scene file's path"),
            ("wait 1\nscene a.scene", "line 2: 'scene' must come before"),
            ("world demo\nscene a.scene\nwait 1", "a world or a scene, not both"),
            ("level a.scene\nwait 1", "line 1: levels are now scenes: write the line as scene FILE.scene"),
            ("wait 1\nLEVEL a.lvl", "line 2: levels are now scenes"),
        ] {
            let err = Script::parse(text).unwrap_err();
            assert!(err.contains(wanted), "{text:?}: {err}");
        }
    }
}
