//! A game's sound: the cues and buses its scene and UI files declare,
//! turned into timed mixer events inside the fixed step.
//!
//! [`GameSound`] loads every sound file once (by path) into one [`Bank`]
//! that only grows (a reloaded file takes its old place), so voices keep
//! playing across a restart or a new scene, and the live device can swap
//! to the new bank at any time. Each step it says what to play: the listener (the camera), touch
//! sounds (`sound CUE` on a collectible, kill or trigger), emitters (a
//! voice that follows its object while it lives), the scene's music (kept
//! when the next scene plays the same cue, else crossfaded over
//! [`CROSSFADE_STEPS`]), and every sound a script or a command starts by
//! handle. Every event of step `s` is at frame `s * 800`, in the order the
//! step made them, so a run's sound is a pure function of its input:
//! `listen` renders it, `play` checks it, the window plays it.
//!
//! Without cues it makes no events and costs nothing.
//!
//! # The design, and why
//!
//! One way to do each thing, the shape audio middleware settled on (FMOD's
//! group buses under one master, Wwise's master-mixer tree and game-object
//! emitters were the evidence): a bus tree the game declares (`buses.rs`:
//! `bus NAME [PARENT] [volume V] [muted]`, master at the root, music,
//! effects and ui always there), where a voice is heard at its bus's volume
//! times every bus above it, so "all speech" or "everything but the menu"
//! is one volume; one start path for scripts (`play_sound`) and commands
//! (`play-sound`, `stop-sound`, `set bus`, `add bus` from rules, binds, UI
//! actions and play files), so every sound has a handle; and `emitter` as
//! an object property with its own volume, pitch, range, bus and loop, so
//! any object carries a positional sound that stops when it goes. No
//! one-off sound lines: a button's sound is `press play-sound CUE` or `on
//! focus play-sound CUE`.
//!
//! # How a game's sound runs
//!
//! All of it comes from files (no engine code). Scene files and UI files
//! declare cues with `sound NAME FILE... [options]` and buses with `bus`
//! lines (`audio`'s cues; every option: `lumel help scene`), before the
//! first object or screen. Scenes: `music CUE`, and on objects `sound CUE`
//! (played when a collectible, kill or trigger is touched, at the object)
//! and `emitter CUE [volume V] [pitch P] [range REF MAX] [bus BUS] [loop
//! on|off]`. Commands anywhere: `play-sound`, `stop-sound`, `set bus`,
//! `add bus` (`control::sound_command`). A cue name is the scene's, else
//! the first UI file's that has it; `check` wants a UI file's commands to
//! name its own cues. `check` names unknown cues and buses (with a guess),
//! retired lines with their new form, missing and broken files; the
//! fingerprint hashes each sound file (scenes without sounds keep theirs).
//!
//! [`GameSound`] (on the binary's `Session`) turns a step into events, all at
//! `step * 800`: `react` after the step (touches; before a restart or new
//! scene replaces the game), `load` for a new game
//! (emitters start again, the music goes on if it is the same cue, else
//! crossfades over 60 steps), `end_step` (listener = the camera seen,
//! `Game::view`: a scene's live camera or the player's eyes; emitters,
//! fades). The window sends `last_events()` to `Output` (opened with the
//! first cue only, at the game's frame) and reloads changed sound files into
//! their own place in the bank (`reload`: a file that won't read keeps its
//! old sound and is named in the error; music and emitters whose file held
//! nothing start again once it reads); `play`, `listen` and `inspect` mix the
//! same steps here (`follow`). `listen` runs through `play::run` (ui-state,
//! ui and scene lines included), so it hears exactly what play does and
//! fails the same way on a failed `expect`. A touch plays an object's cue
//! once per step however many parts it has; `sound`/`emitter` lookups take
//! the exact object name first and fall back to a spawned copy's template
//! (`name #N`). A music change fades the old music from where it is. Without
//! cues nothing runs: bench and traces are unchanged.
//!
//! Files: `mod.rs` (GameSound: one growing Bank, each file loaded once by
//! path, cues by Scope: scene or UI file N, load for a new game, reload of
//! changed files, follow = mix here for play/listen/inspect, the start log),
//! `buses.rs` (the bus tree by name, volumes, mutes, fades), `step.rs`
//! (react: touch sounds from game events; end_step: listener = camera,
//! emitters, music crossfade, mix), `script_sounds.rs` (sounds by handle),
//! `tests.rs` (touches, emitters, music kept or crossfaded, buses, reload ==
//! render); `tests/sound_leaks.rs` (20,000 emitters and play-sounds, flat).
//!
//! # How to add sound to a game (no engine code)
//!
//! Put WAV or QOA files next to the scene file, declare cues with
//! `sound NAME FILE...` lines under the header (and `bus` lines for groups
//! of your own), then `music CUE`, `sound CUE` on collectibles, kills and
//! triggers, `emitter CUE` on objects, `play-sound CUE` in rules, binds and
//! UI actions (`press play-sound tick`, `on focus play-sound move`), `set
//! bus music volume 0.5` for a volume slider. `check` it, write a run with `expect sound CUE` lines
//! (`expect sound CUE within N`, `expect silent`), and hear it with
//! `lumel listen SCENE --script RUN --out run.wav` (no `--script`: 5 s
//! standing still; it prints frames, `peak_dbfs`, `rms_dbfs`, `hash`,
//! `started`, `voices`). `scenes/sound.scene` and `sound-run.txt` show all of
//! it. The window plays without sound with `--mute` (or `LUMEL_MUTE=1`): a
//! silent device, the game's sound still runs the same.

mod buses;
mod script_sounds;
mod step;

pub use script_sounds::Start;
#[cfg(test)]
mod emitter_tests;
#[cfg(test)]
mod tests;

use crate::audio::{Bank, CueId, CueLine, Mixer, MixerSettings, Sound, SoundId, Timed, VoiceId, BLOCK};
use crate::scene_file::{Property, SceneFile};
use crate::ui::Ui;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Steps a music change takes: the old fades out while the new fades in (1 s).
pub const CROSSFADE_STEPS: u32 = 60;

/// Where a cue name is declared: the scene, or UI file number N.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Scene,
    Ui(usize),
}

/// An object's sound lines: its lowercase name, touch cue and emitter (cue and line).
type ObjectSounds = (String, Option<CueId>, Option<(CueId, crate::audio::EmitterLine)>);

/// One declared cue: its line and its place in the bank.
#[derive(Clone, Debug)]
struct Def {
    scope: Scope,
    line: CueLine,
    id: CueId,
}

/// A sound file as last loaded.
#[derive(Clone, Debug)]
struct Loaded {
    path: PathBuf,
    stamp: Option<SystemTime>,
    sound: SoundId,
}

/// A voice going from one volume to another over some steps.
#[derive(Clone, Copy, Debug)]
struct Fade {
    voice: VoiceId,
    from: f32,
    to: f32,
    done: u32,
    stop_after: bool,
}

impl Fade {
    /// Its volume after `done` steps.
    fn volume(&self) -> f32 {
        let t = (self.done as f32 / CROSSFADE_STEPS as f32).min(1.0);
        self.from + (self.to - self.from) * t
    }
}

/// See the module notes.
#[derive(Default)]
pub struct GameSound {
    bank: Arc<Bank>,
    /// Goes up whenever the bank grows (the live device takes the new one).
    pub bank_version: u64,
    /// The frame the newest bank is first mixed at (see [`GameSound::bank_from`]).
    bank_from: u64,
    files: Vec<Loaded>,
    defs: Vec<Def>,
    /// Lowercase object name: its touch cue and its emitter (cue and line).
    objects: Vec<ObjectSounds>,
    /// Every object name in the scene, lowercase (a copy's " #N" is only
    /// its template's when no object has that name).
    names: Vec<String>,
    emitters: Vec<step::Emitter>,
    music: Option<(VoiceId, CueId)>,
    fades: Vec<Fade>,
    next_voice: u32,
    /// Steps since the start; the next step's events are at `step * 800`.
    step: u64,
    /// The bus tree, by [`crate::audio::Bus::index`] (`buses.rs`).
    buses: Vec<buses::BusState>,
    /// The events of the step being made, in order.
    events: Vec<Timed>,
    /// The last finished step's events.
    finished: Vec<Timed>,
    /// The starts of this step and the one before (the step and the cue's
    /// name), for `play` to report each step's; older ones are let go, so a
    /// game running for hours holds no list of every sound it played.
    pub started: Vec<(u64, String)>,
    /// How many starts there have been so far.
    pub starts: usize,
    /// Each cue name started so far and the step it last started (`listen`'s expects).
    last_starts: Vec<(String, u64)>,
    /// Mixes each step as it ends (for `play`, `inspect` and `listen`).
    mixer: Option<Mixer>,
    /// Every mixed frame, stereo, when recording (`listen`).
    pub recording: Option<Vec<f32>>,
    /// Sounds scripts started (`play_sound`) by handle, newest last (`script_sounds.rs`).
    script_voices: Vec<script_sounds::ScriptVoice>,
    /// Bus volumes blending to a script's `set_bus` or a `set bus` command over steps.
    bus_fades: Vec<buses::BusFade>,
    /// Script sounds' volumes blending to `set_sound`, or fading out (`stop_sound`).
    voice_fades: Vec<script_sounds::VoiceFade>,
    /// The handle scripts know the music by (`ui_run` asks the game for one).
    music_handle: Option<(u32, VoiceId)>,
    /// The music's volume as scripts set it (`set_sound` on its handle).
    music_volume: f32,
}

impl GameSound {
    /// No sound yet; [`GameSound::load`] brings a scene's and a UI's cues.
    pub fn new() -> GameSound {
        GameSound { buses: buses::defaults(), next_voice: 1, ..GameSound::default() }
    }

    /// Also mixes every step here (`record`: and keeps every frame).
    pub fn follow(&mut self, record: bool) {
        self.mixer = Some(Mixer::new(MixerSettings::default()));
        self.recording = record.then(Vec::new);
    }

    /// Whether any file declares a cue: else the step does nothing.
    pub fn active(&self) -> bool {
        !self.bank.cues.is_empty()
    }

    pub fn bank(&self) -> &Arc<Bank> {
        &self.bank
    }

    /// The game frame the bank is first mixed at: the step being made when
    /// it last grew (or a file reloaded), so the device swaps it at that step
    /// as this mix does.
    pub fn bank_from(&self) -> u64 {
        self.bank_from
    }

    /// The frame the next step's events are at (everything before is final).
    pub fn time(&self) -> u64 {
        self.step * crate::audio::STEP
    }

    /// The mixer following the steps, if any.
    pub fn mixer(&self) -> Option<&Mixer> {
        self.mixer.as_ref()
    }

    /// The last finished step's events (the window sends them to the device).
    pub fn last_events(&self) -> &[Timed] {
        &self.finished
    }

    /// The cue `name` of `scope`, in any case.
    pub fn cue(&self, scope: Scope, name: &str) -> Option<CueId> {
        self.defs.iter().find(|d| d.scope == scope && d.line.name.eq_ignore_ascii_case(name)).map(|d| d.id)
    }

    /// The step cue `name` (any case) last started at, if it ever did.
    pub fn last_start(&self, name: &str) -> Option<u64> {
        self.last_starts.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, step)| step)
    }

    /// The name of cue `id` (the latest declaration using it).
    pub fn cue_name(&self, id: CueId) -> Option<&str> {
        self.defs.iter().rev().find(|d| d.id == id).map(|d| d.line.name.as_str())
    }

    /// The cues of `scene_file` (read from `dir`; none for a built-in world) and
    /// of `ui`, for a new game: emitters start again, and the music carries
    /// on if it is the same cue, else crossfades to the new one.
    pub fn load(&mut self, scene_file: Option<(&SceneFile, &Path)>, ui: &Ui) {
        let mut lines: Vec<(Scope, CueLine, PathBuf)> = Vec::new();
        if let Some((scene_file, dir)) = scene_file {
            lines.extend(scene_file.sounds.iter().map(|c| (Scope::Scene, c.value.clone(), dir.to_path_buf())));
        }
        for (file, line) in &ui.sounds {
            lines.push((Scope::Ui(*file), line.clone(), crate::ui::dir(&ui.files[*file]).to_path_buf()));
        }
        if lines.is_empty() && !self.active() {
            return;
        }
        let mut buses: Vec<crate::audio::BusLine> = ui.buses.clone();
        if let Some((scene_file, _)) = scene_file {
            buses.splice(0..0, scene_file.buses.iter().map(|b| b.value.clone()));
        }
        self.declare(&buses);
        self.defs.clear();
        for (scope, line, dir) in lines {
            let id = self.add_cue(&line, &dir);
            self.defs.push(Def { scope, line, id });
        }
        self.objects.clear();
        self.names =
            scene_file.map_or(Vec::new(), |(l, _)| l.objects.iter().map(|o| o.name.to_ascii_lowercase()).collect());
        if let Some((scene_file, _)) = scene_file {
            for o in &scene_file.objects {
                let touch =
                    o.properties.iter().find_map(|p| if let Property::Sound(c) = &p.value { Some(c) } else { None });
                let touch = touch.and_then(|c| self.cue(Scope::Scene, c));
                let emitter = o.properties.iter().find_map(|p| match &p.value {
                    Property::Emitter(e) => Some((self.cue(Scope::Scene, &e.cue)?, (**e).clone())),
                    _ => None,
                });
                if touch.is_some() || emitter.is_some() {
                    self.objects.push((o.name.to_ascii_lowercase(), touch, emitter));
                }
            }
        }
        let music = scene_file.and_then(|(l, _)| l.music.as_ref()).and_then(|m| self.cue(Scope::Scene, &m.value));
        self.restart(music);
    }

    /// The cue for `line` in the bank (the same one if it is there already).
    fn add_cue(&mut self, line: &CueLine, dir: &Path) -> CueId {
        let sounds: Vec<SoundId> = line.files.iter().map(|f| self.file(&dir.join(f))).collect();
        let bus = line.bus.as_deref().and_then(|b| self.bus(b)).unwrap_or(line.cue.bus);
        let cue = crate::audio::Cue { sounds, bus, ..line.cue.clone() };
        if let Some(i) = self.bank.cues.iter().position(|c| *c == cue) {
            return CueId(i as u32);
        }
        self.grow().cues.push(cue);
        CueId(self.bank.cues.len() as u32 - 1)
    }

    /// The bank, to add to: a new list if the device still has the old one,
    /// sharing every sound's samples (nothing big is copied, or freed on the
    /// device's thread when it lets the old list go).
    fn grow(&mut self) -> &mut Bank {
        self.bank_version += 1;
        self.bank_from = self.time();
        Arc::make_mut(&mut self.bank)
    }

    /// The sound at `path`, loaded once (a file that won't read is silence: `check` names it).
    fn file(&mut self, path: &Path) -> SoundId {
        if let Some(f) = self.files.iter().find(|f| f.path == path) {
            return f.sound;
        }
        let sound = self.read(path);
        let stamp = stamp(path);
        self.files.push(Loaded { path: path.to_path_buf(), stamp, sound });
        sound
    }

    /// The sound in a file, or why it won't read.
    fn decode(path: &Path) -> Result<Sound, String> {
        let bytes = crate::assets::read(path).map_err(|e| e.to_string())?;
        crate::audio::load_shared(&bytes)
    }

    fn read(&mut self, path: &Path) -> SoundId {
        let sound = Self::decode(path).unwrap_or(Sound { channels: 1, samples: Vec::new().into() });
        let bank = self.grow();
        bank.sounds.push(sound);
        SoundId(bank.sounds.len() as u32 - 1)
    }

    /// Live reload: reads every sound file that changed since it was loaded
    /// into the same place in the bank, so saving a file again and again
    /// keeps one copy (voices still playing it go on with the new samples).
    /// A file that won't read (half written, broken) keeps its old sound and
    /// is named in the error; one that reads again after holding nothing
    /// starts the music and emitters using it again. True if something changed.
    pub fn reload(&mut self) -> Result<bool, String> {
        let (mut changed, mut broken) = (false, Vec::new());
        for i in 0..self.files.len() {
            let now = stamp(&self.files[i].path);
            if now == self.files[i].stamp {
                continue;
            }
            self.files[i].stamp = now;
            let id = self.files[i].sound;
            match Self::decode(&self.files[i].path) {
                Ok(sound) => {
                    let was_empty = self.bank.sounds[id.0 as usize].samples.is_empty();
                    self.grow().sounds[id.0 as usize] = sound;
                    if was_empty {
                        self.revive(id);
                    }
                    changed = true;
                }
                Err(e) => broken.push(format!("{}: {e} (the old sound plays on)", self.files[i].path.display())),
            }
        }
        if broken.is_empty() {
            Ok(changed)
        } else {
            Err(broken.join("; "))
        }
    }

    /// Finishes this step's events and mixes them, if following.
    fn mix(&mut self) {
        self.finished.clear();
        std::mem::swap(&mut self.finished, &mut self.events);
        let Some(mixer) = &mut self.mixer else { return };
        let mut block = vec![0.0; BLOCK * 2];
        mixer.render_block(&self.bank, &self.finished, &mut block);
        if let Some(r) = &mut self.recording {
            r.extend_from_slice(&block);
        }
    }
}

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}
