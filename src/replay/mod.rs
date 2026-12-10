//! `lumel replay FILE`: a recording (or any input script) run step by step
//! through the same steps as `play` and the window, checking the game state
//! after each step against the hashes the recording kept, so drift is caught
//! and the first frame whose state differs is named. It can stop at any frame
//! (`--at`) and take a picture, the state's fields or `inspect` there, run
//! twice to catch non-determinism (`--twice`), take commands from standard
//! input (`--control`: jump, step, back, shot...), and write this run's
//! hashes into the file (`--accept`). A file with a `check` line is a saved
//! play-through: replay also compares each frame's state fields and picture
//! with what it kept (`kept.rs`), and `lumel checks` replays every one.
//!
//! # The design and why
//!
//! A recording is the start (world or scene with its fingerprint, camera,
//! clock, settings, the engine's version) and one input per fixed step, as
//! text, plus each step's 32-bit state hash (`Game::visit_state`). Inputs
//! alone are tiny and the world is rebuilt by running it, so everything the
//! engine does must be the same every run: no clock reads, no unordered maps
//! walked, no randomness that isn't seeded, threads only for work whose
//! result doesn't depend on them (lumel's rule 7). The hash per step is how a
//! break of that rule is caught and pinned to one step. Jumping back starts
//! afresh and steps forward: a step costs microseconds without drawing, so
//! no snapshots of the world are kept (they would be a second copy of every
//! system's state to keep exact, and a source of drift of their own).
//!
//! Files: `mod.rs` (Run: one replay's world and its steps; Replayer: jumps;
//! changed fields), `command.rs` (the command: run, look, accept, one JSON
//! line), `look.rs` (a picture or `inspect` at the frame reached),
//! `control.rs` (`--control`'s commands), `kept.rs` (what a check keeps:
//! each frame's changed fields, picture hashes and some pictures; comparing),
//! `checks.rs` (`lumel checks`: every check in a folder, one process each),
//! `text.rs` (writing hashes and marks back into a script's own text).

pub mod checks;
mod command;
mod control;
mod kept;
mod look;
#[cfg(test)]
mod tests;
mod text;

pub use command::run;

use crate::json::JsonLine;
use crate::play;
use crate::ui_run::Session;
use lumel::camera::Camera;
use lumel::control::script::Script;
use lumel::control::Player;
use lumel::game::state::{StateHash, StateSink};
use lumel::game::Game;
use lumel::render::RenderSettings;

/// The version a recording names in its `engine` line.
pub const ENGINE: &str = env!("CARGO_PKG_VERSION");

/// `lumel help replay`.
pub const HELP: &str = "\
lumel replay FILE [options]: a recording (or any input script) step by step

A recording (the window's R, or replay FILE --accept on any script) keeps its start, one input
per frame (60 a second), the engine's version and the game state's hash after every frame.
Replay runs the same steps as the window and play, and names the first frame whose state
differs from the recording: something in the engine is not the same every run, or the game
changed since it was recorded.

options:
  --at N              stop at frame N (0 is the start; default: the end)
  --shot FILE.png     the picture at that frame (--size, --gpu and --d3d12 as for shot)
  --state             the game state's fields at that frame: the player, the world, every
                      object's position, rotation, scale and flags, physics velocities, values
  --inspect           what inspect says at that frame (--pixel X,Y too)
  --twice             run it twice side by side and name the first frame whose state
                      differs between the two runs, with the fields that differ
  --accept            write this run's hashes and engine version into the file (a check: also
                      what it keeps)
  --make-check        mark the file as a check (a `check` line) and keep what it shows now
  --control           read commands from standard input, one JSON line back for each:
                        frame N     jump to frame N (back: replayed from the start)
                        step [K]    K frames on (default 1)
                        back [K]    K frames back
                        shot FILE.png   state   inspect   hash
                        memory      the process's memory and handles
                        quit

lumel checks [DIR|FILE] [--accept]: every saved check (a script with a `check` line) in DIR
(default: checks), each replayed in its own process. A check keeps, in a folder named after
it next to it: state.txt (each frame's state fields that changed, and each frame's picture
hash, drawn on the processor at 320x180) and frame-N.png every 120 frames and at the end.
It fails at the first frame whose state or picture differs: the fields with what they were
and are, and the new picture and a red difference picture (in the temp folder) at the first
kept frame from there. An intended change: lumel checks --accept (or replay FILE --accept).
One JSON line; exit code 1 if any check differs.

Exit codes: 0 the same; 1 a frame differs, the run broke or a check failed; 2 bad arguments.";

/// Makes the recording's world and UI afresh, at its start.
pub type Fresh<'a> = dyn FnMut() -> Result<(Game, Session), String> + 'a;

/// What a run starts from besides the script: its camera, clock and settings when the script doesn't say.
#[derive(Clone, Copy)]
pub struct Start {
    pub camera: Camera,
    pub time: f32,
    pub settings: RenderSettings,
}

/// One replay of a script: the world, the player, the settings and the UI, `frame` steps in.
pub struct Run {
    pub game: Game,
    pub player: Player,
    pub settings: RenderSettings,
    pub session: Session,
    pub frame: usize,
}

impl Run {
    /// The script's start, as `play` starts it (cameras first, then the world's start).
    pub fn start(script: &Script, (mut game, mut session): (Game, Session), start: &Start) -> Result<Run, String> {
        let mut player = play::start_player(script, &game, start.camera, start.time);
        let mut settings = start.settings;
        script.settings.apply(&mut settings);
        if let Some(words) = &script.ui_state {
            session.state = lumel::ui::UiState::from_words(&session.ui, words)?;
        }
        session.sound.follow(false);
        if game.cameras().is_some() {
            for (_, name) in script.cameras.iter().filter(|(step, _)| *step == 0) {
                game.use_camera(name).map_err(|e| format!("use-camera at the start: {e}"))?;
            }
        }
        game.start(&mut player);
        Ok(Run { game, player, settings, session, frame: 0 })
    }

    /// One more step; false at the end of the script or once its UI quit.
    pub fn step(&mut self, script: &Script) -> Result<bool, String> {
        if self.frame >= script.steps.len() || self.session.quit {
            return Ok(false);
        }
        let (game, player, settings, session) =
            (&mut self.game, &mut self.player, &mut self.settings, &mut self.session);
        play::step_at(game, player, settings, session, play::lines_of(script), self.frame)?;
        self.frame += 1;
        Ok(true)
    }

    pub fn hash(&self) -> u32 {
        hash_of(&self.game, &self.player, &self.settings, &self.session)
    }

    pub fn fields(&self) -> Vec<(String, String)> {
        let mut f = lumel::game::state::Fields::default();
        visit(&self.game, &self.player, &self.settings, &self.session, &mut f);
        f.list
    }
}

/// The game state, and with UI files the UI's state, into `sink`.
fn visit(game: &Game, player: &Player, settings: &RenderSettings, session: &Session, sink: &mut dyn StateSink) {
    game.visit_state(player, settings, sink);
    if !session.ui.is_empty() {
        sink.owner("ui");
        sink.text("state", &session.state.to_words(&session.ui));
    }
}

/// The hash a recording keeps after a step (the window's recordings take it here too).
pub fn hash_of(game: &Game, player: &Player, settings: &RenderSettings, session: &Session) -> u32 {
    let mut h = StateHash::default();
    visit(game, player, settings, session, &mut h);
    h.short()
}

/// The first frame whose state hash differs from the recording's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drift {
    pub frame: usize,
    pub recorded: u32,
    pub now: u32,
}

/// A run that jumps anywhere in its script: on by stepping, back by starting
/// afresh. It checks every frame it reaches the first time against the script's hashes.
pub struct Replayer<'a, 'f> {
    pub script: &'a Script,
    fresh: &'a mut Fresh<'f>,
    start: Start,
    pub run: Run,
    /// The hash after each frame reached so far, frame 1 first.
    pub hashes: Vec<u32>,
    pub drift: Option<Drift>,
}

impl<'a, 'f> Replayer<'a, 'f> {
    pub fn new(
        script: &'a Script,
        first: (Game, Session),
        start: Start,
        fresh: &'a mut Fresh<'f>,
    ) -> Result<Self, String> {
        let run = Run::start(script, first, &start)?;
        Ok(Replayer { script, fresh, start, run, hashes: Vec::new(), drift: None })
    }

    /// One frame on; false at the end.
    pub fn step(&mut self) -> Result<bool, String> {
        if !self.run.step(self.script)? {
            return Ok(false);
        }
        let frame = self.run.frame;
        if frame > self.hashes.len() {
            let now = self.run.hash();
            self.hashes.push(now);
            match self.script.hashes.get(frame - 1) {
                Some(&recorded) if recorded != now && self.drift.is_none() => {
                    self.drift = Some(Drift { frame, recorded, now })
                }
                _ => {}
            }
        }
        Ok(true)
    }

    /// Goes to `frame` (at most the last); back means from the start again.
    pub fn goto(&mut self, frame: usize) -> Result<(), String> {
        if frame < self.run.frame {
            self.run = Run::start(self.script, (self.fresh)()?, &self.start)?;
        }
        while self.run.frame < frame && self.step()? {}
        Ok(())
    }

    /// A second run from the start, for `--twice`.
    pub fn twin(&mut self) -> Result<Run, String> {
        Run::start(self.script, (self.fresh)()?, &self.start)
    }

    /// How many frames were checked against the recording's hashes.
    pub fn checked(&self) -> usize {
        self.hashes.len().min(self.script.hashes.len())
    }
}

/// One field that differs: (field, was, now).
pub type Change = (String, String, String);
/// The first frame that differs, and its fields that do.
pub type FirstDiff = (usize, Vec<Change>);

/// The fields that differ between two lists, in `now`'s order, then the ones only `was` has.
pub fn changed(was: &[(String, String)], now: &[(String, String)]) -> Vec<Change> {
    let old: std::collections::HashMap<&str, &str> = was.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let new: std::collections::HashMap<&str, &str> = now.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut out: Vec<Change> = now
        .iter()
        .filter(|(k, v)| old.get(k.as_str()) != Some(&v.as_str()))
        .map(|(k, v)| (k.clone(), old.get(k.as_str()).unwrap_or(&"-").to_string(), v.clone()))
        .collect();
    out.extend(
        was.iter().filter(|(k, _)| !new.contains_key(k.as_str())).map(|(k, v)| (k.clone(), v.clone(), "-".into())),
    );
    out
}

/// Changed fields as a JSON array of `{field, was, now}`, the first `most`.
pub fn changed_json(changed: &[Change], most: usize) -> String {
    let one = |(f, was, now): &Change| JsonLine::start().str("field", f).str("was", was).str("now", now).finish();
    crate::json::array(changed.iter().take(most).map(one))
}

/// Fields as one JSON object.
pub fn fields_json(fields: &[(String, String)]) -> String {
    fields.iter().fold(JsonLine::start(), |line, (k, v)| line.str(k, v)).finish()
}
