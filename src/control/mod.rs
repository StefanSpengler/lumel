//! Moving the camera from input in fixed steps, so the window, input scripts
//! and replays move it in exactly the same way. An [`Input`] says what is
//! held, turned and pressed during one step; [`Player::advance`] applies it.
//! `script` reads input scripts and `record` writes them; `expect` holds a
//! script's checks on the world; `motion` checks a run for jumps, snaps and
//! passing through objects. `walk` is how walking feels (pure maths) and
//! `walking` the walk mode's body, which G switches to (its notes say how
//! walking works). `help` is `lumel help play`.
//!
//! # Moving the camera
//!
//! Input becomes one `Input` per step (60 a second). `Player::advance`
//! applies it: settings toggles first, then turning and moving
//! (`move_camera`), then the clock. The window (`src/window.rs`), `play`
//! (`src/play.rs`) and replays all go through it, which is why a recording
//! replays bit for bit. Turns are whole thousandths of a degree so script
//! text is exact.
//!
//! A recording also saves the render settings it starts with and the world
//! (`world demo`, `world stress N` or `world textured N`; no line means demo; `Script::world`,
//! `WorldTag` in `script.rs`, `World::tag`/`from_tag` in `demo.rs`), or the
//! scene (`scene FILE`, the path as given to `--scene`, read relative to the
//! script's folder; `Script::scene`). `play` builds the script's world or
//! scene; `play --scene` only applies to a script without such a
//! line, and a mismatch exits 2 (`place_of_script` in `main.rs`).
//! Recordings end the scene line with the scene's fingerprint
//! (`scene FILE ca5bdc33737ab775`, `SceneFile::fingerprint` in `scene_file/write.rs`:
//! 64-bit FNV-1a of the scene saved in the fixed order without comments,
//! pinned by a test, then the bytes of each model file it uses, once per
//! path in path order, then the same for each texture image, then each sound
//! file); `play` exits 2 when the file's fingerprint differs, naming the
//! file and both. Hand-written scripts leave it out and play any version.
//! Recordings also always say `mode walk|fly`, and when walking the body's
//! exact state (`walk-state ...`). Anything else that changes what a replay
//! shows must be saved in the script header too (`StartSettings`,
//! `Script::to_text`). The window shows frames blended between the last two
//! steps; that blending never feeds back.
//!
//! Files: `mod.rs` (Input: one step; Key, Toggle, UiKey, Player: camera +
//! clock; the fixed step), `script.rs` (reading input scripts,
//! StartSettings, split_comment), `record.rs` (writing them), `expect.rs`
//! (expect lines), `command.rs` (the commands bindings, UI actions, play
//! scripts and scene rules run; CameraValue), `film_value.rs` (FilmValue: a
//! camera's exposure, tone curve, white balance, auto exposure), `rig_value.rs` (RigValue: how a
//! camera moves, frames, shakes and sees), `object_value.rs` (ObjectValue:
//! every object property; Ease), `object_command.rs` (the object commands'
//! text), `scene_value.rs` (SceneValue: the scene's sun, ambient, sky and
//! fog properties; `player_value.rs` its `player-*` rows, `options_value.rs`
//! the window's and the `key-*` rows, `sky_value.rs` the physical sky's,
//! `ao_value.rs` ambient occlusion's and contact shadows', `fog_value.rs` the
//! fog's beyond its density, `bounce_value.rs` bounce light's), `scene_command.rs`
//! (`set scene`, `add scene`), `player_command.rs` (`set player`, `add player`),
//! `sound_command.rs` (`play-sound`, `stop-sound`, `set bus`, `add bus`), `motion.rs` (the motion check: jump, snap, inside,
//! through), `walk.rs` + `walk/tests.rs` (how walking feels, pure:
//! WalkSettings, step; one test per behaviour), `walking.rs` (Mode: fly,
//! walk, the only one, `scene_file` re-exports it; Walker: the walking body, feel
//! and `collision::Body::walk`; the walk-state header line), `walk_body.rs`
//! (walking for any object: WalkerPart, a `walker` line's sizes; WalkBody,
//! one step at the velocity a script wants), `help.rs` (the
//! script format for `lumel help play`).
//!
//! # How to change how the camera moves
//!
//! Only `Player::advance` / `turn_camera` / `fly` here. Old recordings then
//! replay differently; that is fine, but `tests/fly.rs` then fails:
//! regenerate its pinned files on purpose (`play SCRIPT --trace T.jsonl` from
//! the crate folder, the trace path in the play line replaced by TRACE). A
//! replay that drifts from what was recorded means something changes the
//! camera outside `Player::advance`, or reads the clock or frame time inside it.

mod ao_value;
pub mod bind;
mod bounce_value;
pub mod command;
pub mod expect;
pub mod film_value;
mod fog_value;
pub mod help;
pub mod motion;
pub mod noise_command;
mod object_command;
pub mod object_value;
pub mod options_value;
mod player_command;
mod player_value;
mod record;
pub mod rig_value;
mod scene_command;
pub mod scene_value;
pub mod script;
pub mod sky_value;
pub mod sound_command;
pub mod walk;
pub mod walk_body;
pub mod walking;

use crate::camera::Camera;
use crate::collision::{Capsule, Ground, NoGround, Stepped};
use crate::math::Vec3;
use crate::render::RenderSettings;
use walk::WalkSettings;
pub use walking::{Mode, Walker};

/// Steps per second. One step is one frame of a script or replay.
pub const STEPS_PER_SECOND: u32 = 60;
/// Seconds per step.
pub const STEP: f32 = 1.0 / STEPS_PER_SECOND as f32;
/// Metres per second while flying, and with Shift held (the defaults of
/// `player-fly-speed` and `player-fly-fast-speed`).
pub const MOVE_SPEED: f32 = 5.0;
pub const FAST_MOVE_SPEED: f32 = 14.0;
/// Radians per second for the arrow keys (the default of `player-key-turn-speed`).
pub const TURN_SPEED: f32 = 1.8;
/// Steepest pitch turning reaches without a camera's limits (the camera's own).
pub const MAX_PITCH: f32 = 1.5;

/// A key that does something while it is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    W,
    A,
    S,
    D,
    Space,
    Q,
    Shift,
    Up,
    Down,
    Left,
    Right,
}

impl Key {
    pub const ALL: [Key; 11] =
        [Key::W, Key::A, Key::S, Key::D, Key::Space, Key::Q, Key::Shift, Key::Up, Key::Down, Key::Left, Key::Right];

    pub fn name(self) -> &'static str {
        match self {
            Key::W => "W",
            Key::A => "A",
            Key::S => "S",
            Key::D => "D",
            Key::Space => "Space",
            Key::Q => "Q",
            Key::Shift => "Shift",
            Key::Up => "Up",
            Key::Down => "Down",
            Key::Left => "Left",
            Key::Right => "Right",
        }
    }

    /// The key with this name, ignoring case.
    pub fn from_name(name: &str) -> Option<Key> {
        Key::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }
}

/// A key that flips a setting each time it is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Shadows,
    Antialias,
    View,
    Boxes,
    Pause,
    /// Walk or fly.
    Mode,
}

impl Toggle {
    pub const ALL: [Toggle; 6] =
        [Toggle::Shadows, Toggle::Antialias, Toggle::View, Toggle::Boxes, Toggle::Pause, Toggle::Mode];

    /// The window key that presses it.
    pub fn key_name(self) -> &'static str {
        match self {
            Toggle::Shadows => "F",
            Toggle::Antialias => "T",
            Toggle::View => "V",
            Toggle::Boxes => "B",
            Toggle::Pause => "P",
            Toggle::Mode => "G",
        }
    }

    /// The toggle pressed by this key name, ignoring case.
    pub fn from_key_name(name: &str) -> Option<Toggle> {
        Toggle::ALL.into_iter().find(|t| t.key_name().eq_ignore_ascii_case(name))
    }
}

/// A key press for on-screen menus (`ui`): focus moves, presses, Escape and a mouse click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKey {
    Up,
    Down,
    Left,
    Right,
    /// Enter (and Space where the menu takes every key): press the focused button.
    Accept,
    /// Escape.
    Back,
    /// A mouse click where [`Input::pointer`] is (the left button going down).
    Click,
    /// The right button going down where [`Input::pointer`] is.
    RightClick,
    /// The left button let go (ends a drag).
    Release,
}

impl UiKey {
    pub const ALL: [UiKey; 9] = [
        UiKey::Up,
        UiKey::Down,
        UiKey::Left,
        UiKey::Right,
        UiKey::Accept,
        UiKey::Back,
        UiKey::Click,
        UiKey::RightClick,
        UiKey::Release,
    ];

    /// Its name in scripts (`press up`).
    pub fn name(self) -> &'static str {
        ["up", "down", "left", "right", "enter", "escape", "click", "right-click", "release"][self as usize]
    }

    /// The key with this name, ignoring case (`space` is Enter).
    pub fn from_name(name: &str) -> Option<UiKey> {
        if name.eq_ignore_ascii_case("space") {
            return Some(UiKey::Accept);
        }
        UiKey::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }
}

/// What the player does during one step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Input {
    held: u16,
    pressed: u8,
    /// Extra turn this step (from the mouse) in thousandths of a degree:
    /// [right, up]. Whole numbers, so a recording replays exactly.
    pub turn: [i32; 2],
    /// Menu presses this step, one bit per [`UiKey`].
    pub ui: u16,
    /// Where the mouse moved to this step, in pixels of the UI's size (menus only).
    pub pointer: Option<[i16; 2]>,
    /// The picture's new size, from this step on, when the window was resized (menus only).
    pub resize: Option<[u16; 2]>,
    /// The screen's new dots per inch, from this step on, when the window moved to a screen with
    /// another scale (menus only; `scale dpi` screens follow it).
    pub dpi: Option<u16>,
    /// Bound buttons ([`bind::Button`] bits) pressed and let go this step
    /// (only buttons a scene binds; their default jobs are off).
    pub bound_down: u64,
    pub bound_up: u64,
    /// Scroll wheel notches this step (up positive), when the scene binds the wheel.
    pub wheel: i16,
    /// Mouse counts this step [right, down], for the axes a scene binds (they don't turn the view).
    pub mouse: [i32; 2],
}

impl Input {
    pub fn hold(mut self, key: Key) -> Self {
        self.held |= 1 << key as u16;
        self
    }

    pub fn press(mut self, toggle: Toggle) -> Self {
        self.pressed |= 1 << toggle as u8;
        self
    }

    pub fn is_held(&self, key: Key) -> bool {
        self.held & (1 << key as u16) != 0
    }

    pub fn is_pressed(&self, toggle: Toggle) -> bool {
        self.pressed & (1 << toggle as u8) != 0
    }

    pub fn held_keys(&self) -> impl Iterator<Item = Key> + '_ {
        Key::ALL.into_iter().filter(|&k| self.is_held(k))
    }

    pub fn pressed_toggles(&self) -> impl Iterator<Item = Toggle> + '_ {
        Toggle::ALL.into_iter().filter(|&t| self.is_pressed(t))
    }

    /// The same input with nothing pressed (presses happen once, holds last;
    /// menu presses, the mouse's move, a resize and a new DPI happen once too).
    pub fn without_presses(mut self) -> Self {
        (self.pressed, self.ui, self.pointer, self.resize, self.dpi) = (0, 0, None, None, None);
        self.without_bound()
    }

    /// The same input with no bound presses, releases, notches or counts.
    pub fn without_bound(mut self) -> Self {
        (self.bound_down, self.bound_up, self.wheel, self.mouse) = (0, 0, 0, [0, 0]);
        self
    }

    /// The same input with `key` not held.
    pub fn release(mut self, key: Key) -> Self {
        self.held &= !(1 << key as u16);
        self
    }

    pub fn press_ui(mut self, key: UiKey) -> Self {
        self.ui |= 1 << key as u16;
        self
    }

    pub fn is_ui_pressed(&self, key: UiKey) -> bool {
        self.ui & (1 << key as u16) != 0
    }

    pub fn ui_keys(&self) -> impl Iterator<Item = UiKey> + '_ {
        UiKey::ALL.into_iter().filter(|&k| self.is_ui_pressed(k))
    }
}

/// Thousandths of a degree to radians. Everything converts turns here, so
/// the window and a replay of its recording turn by the very same amount.
pub fn milli_degrees_to_radians(milli: i32) -> f32 {
    (milli as f64 * (std::f64::consts::PI / 180_000.0)) as f32
}

/// Radians to the nearest thousandth of a degree.
pub fn radians_to_milli_degrees(radians: f32) -> i32 {
    ((radians as f64).to_degrees() * 1000.0).round() as i32
}

/// The camera and the animation clock, moved one step at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Player {
    pub camera: Camera,
    /// The animation clock is stopped (P).
    pub paused: bool,
    /// Flying or walking (G).
    pub mode: Mode,
    /// The walking body; only used while walking.
    pub walker: Walker,
    /// How walking, flying and turning feel, and the walking body's size (the
    /// game hands over its `player-*` values before each step).
    pub feel: WalkSettings,
    /// Lowest and highest pitch turning reaches, radians (the live camera's
    /// look limits; set when a scene's camera goes live).
    pub pitch_limits: [f32; 2],
    clock_start: f32,
    clock_steps: u32,
}

impl Player {
    /// A flying player.
    pub fn new(camera: Camera, time: f32, paused: bool) -> Self {
        let (mode, walker, feel) = (Mode::Fly, Walker::default(), WalkSettings::default());
        let pitch_limits = [-MAX_PITCH, MAX_PITCH];
        Self { camera, paused, mode, walker, feel, pitch_limits, clock_start: time, clock_steps: 0 }
    }

    /// The player a script starts with: its camera line or `camera`, its time
    /// or `time`, its pause, its mode or `mode` (the scene's), and walking body.
    pub fn of_script(script: &script::Script, camera: Camera, time: f32, mode: Mode) -> Self {
        let mut player = Player::new(script.camera.unwrap_or(camera), script.time.unwrap_or(time), script.paused);
        player.set_mode(script.mode.unwrap_or(mode));
        if let Some(walker) = script.walker {
            player.walker = walker;
        }
        player
    }

    /// Switches to `mode`. Starting to walk stands the body still where the camera is.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode {
            (self.mode, self.walker) = (mode, Walker::default());
        }
    }

    /// The walking body where the camera is (its size from [`Player::feel`]).
    pub fn body(&self) -> Capsule {
        self.feel.body(self.camera.position)
    }

    /// Animation time in seconds.
    pub fn time(&self) -> f32 {
        self.clock_start + self.clock_steps as f32 / STEPS_PER_SECOND as f32
    }

    /// Restarts the step count from the current time, so the clock reads
    /// exactly like a fresh `Player::new(camera, self.time(), paused)`.
    pub fn restart_clock(&mut self) {
        (self.clock_start, self.clock_steps) = (self.time(), 0);
    }

    /// [`Player::advance_on`] with nothing solid: a walking body just falls.
    pub fn advance(&mut self, input: &Input, settings: &mut RenderSettings) -> Stepped {
        self.advance_on(input, settings, &NoGround::new())
    }

    /// One step: settings flip first, then the camera turns and moves (a
    /// walking body against `ground`, at this step's time), then the clock
    /// runs. Returns what the walking body did (nothing while flying).
    pub fn advance_on(&mut self, input: &Input, settings: &mut RenderSettings, ground: &dyn Ground) -> Stepped {
        for toggle in input.pressed_toggles() {
            match toggle {
                Toggle::Shadows => settings.shadows = !settings.shadows,
                Toggle::Antialias => settings.antialias = !settings.antialias,
                Toggle::View => settings.view = settings.view.next(),
                Toggle::Boxes => settings.boxes = !settings.boxes,
                Toggle::Pause => self.paused = !self.paused,
                Toggle::Mode => {
                    // Space held in the last step stays a hold, not a press: no jump.
                    let held = self.walker.motion.jump_held;
                    self.set_mode(self.mode.other());
                    self.walker.motion.jump_held = held;
                }
            }
        }
        turn_camera(&mut self.camera, input, self.feel.turn_speed);
        if self.pitch_limits != [-MAX_PITCH, MAX_PITCH] {
            self.camera.pitch = self.camera.pitch.clamp(self.pitch_limits[0], self.pitch_limits[1]);
        }
        // The platforms are where this step's time puts them; the body moves after them.
        let from = self.time();
        if !self.paused {
            self.clock_steps += 1;
        }
        match self.mode {
            Mode::Fly => {
                fly(&mut self.camera, input, &self.feel);
                self.walker.motion.jump_held = input.is_held(Key::Space);
                Stepped::default()
            }
            // Paused, the body waits with the world (a long pause must not
            // pile up fall speed); only the view turns.
            Mode::Walk if self.paused => {
                self.walker.motion.jump_held = input.is_held(Key::Space);
                Stepped::default()
            }
            Mode::Walk => {
                let to = self.time();
                self.walker.advance(&mut self.camera, input, &self.feel, ground, (from, to))
            }
        }
    }
}

fn axis(input: &Input, pos: Key, neg: Key) -> f32 {
    f32::from(u8::from(input.is_held(pos))) - f32::from(u8::from(input.is_held(neg)))
}

/// Arrow keys (`speed` radians a second) and the mouse turn the camera, flying or walking.
fn turn_camera(camera: &mut Camera, input: &Input, speed: f32) {
    let axis = |pos: Key, neg: Key| axis(input, pos, neg);
    camera.rotate(
        axis(Key::Right, Key::Left) * speed * STEP + milli_degrees_to_radians(input.turn[0]),
        axis(Key::Up, Key::Down) * speed * STEP + milli_degrees_to_radians(input.turn[1]),
    );
}

/// Flying: W A S D move along the ground; Space and Q move up and down.
fn fly(camera: &mut Camera, input: &Input, feel: &WalkSettings) {
    let axis = |pos: Key, neg: Key| axis(input, pos, neg);
    let f = camera.forward();
    let flat_forward = Vec3::new(f.x, 0.0, f.z).normalize();
    let step = flat_forward * axis(Key::W, Key::S)
        + camera.right() * axis(Key::D, Key::A)
        + Vec3::UP * axis(Key::Space, Key::Q);
    if step.length() > 0.0 {
        let speed = if input.is_held(Key::Shift) { feel.fly_fast_speed } else { feel.fly_speed };
        camera.position += step.normalize() * (speed * STEP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::View;

    fn player() -> Player {
        Player::new(Camera::new(Vec3::ZERO), 1.0, false)
    }

    #[test]
    fn one_second_of_w_flies_five_metres_forward() {
        let mut p = player();
        let mut settings = RenderSettings::default();
        for _ in 0..STEPS_PER_SECOND {
            p.advance(&Input::default().hold(Key::W), &mut settings);
        }
        assert!((p.camera.position - Vec3::new(0.0, 0.0, -MOVE_SPEED)).length() < 1e-4, "{:?}", p.camera.position);
        assert!((p.time() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn mouse_turns_are_exact_and_toggles_flip_settings() {
        let mut p = player();
        let mut settings = RenderSettings::default();
        let input = Input { turn: [90_000, 0], ..Input::default() }.press(Toggle::View).press(Toggle::Pause);
        p.advance(&input, &mut settings);
        assert!((p.camera.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!((settings.view, p.paused, p.time()), (View::Depth, true, 1.0), "paused before the clock ran");
        assert_eq!(radians_to_milli_degrees(milli_degrees_to_radians(-1234)), -1234);
    }

    #[test]
    fn restarting_the_clock_keeps_the_time() {
        let mut p = player();
        let mut settings = RenderSettings::default();
        for _ in 0..7 {
            p.advance(&Input::default(), &mut settings);
        }
        let before = p.time();
        p.restart_clock();
        assert_eq!(p.time(), before);
    }

    #[test]
    fn keys_and_toggles_have_names() {
        for key in Key::ALL {
            assert_eq!(Key::from_name(&key.name().to_lowercase()), Some(key));
        }
        for toggle in Toggle::ALL {
            assert_eq!(Toggle::from_key_name(toggle.key_name()), Some(toggle));
        }
        let input = Input::default().hold(Key::Shift).hold(Key::W).press(Toggle::Boxes);
        assert_eq!(input.held_keys().collect::<Vec<_>>(), [Key::W, Key::Shift]);
        assert_eq!(input.without_presses().pressed_toggles().count(), 0);
    }
}
