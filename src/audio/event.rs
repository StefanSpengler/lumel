//! What the game tells the mixer, and what it plays from.
//!
//! A [`Bank`] holds the loaded sounds and the cues (a named way to play one
//! of several sounds: volume, pitch range, priority, copies, bus, 3D, loop).
//! The game sends [`Timed`] events; every event is a small `Copy` value so
//! it can cross the one-way queue to the device thread without allocating.
//! A voice is named by the [`VoiceId`] the game picks when it starts it, so
//! later events (stop, volume, position) can find it without an answer
//! coming back.

use super::{Sound, STEP};
use crate::math::Vec3;

/// A sound in [`Bank::sounds`], by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundId(pub u32);

/// A cue in [`Bank::cues`], by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueId(pub u32);

/// The game's name for a playing voice. `VoiceId(0)` is "no name": such a
/// voice can only end by itself or by [`Event::StopAll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct VoiceId(pub u32);

/// A volume group in the game's bus tree, by its number (the game names
/// them, `sound::GameSound`). Every bus but the master has a parent
/// ([`Event::SetBusParent`], the master by default), and a voice is heard at
/// its bus's volume times every bus above it up to the master. The first
/// four are always there: master, music, effects, ui.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bus(pub u8);

/// The most buses a game may have (the mixer keeps them in fixed arrays).
pub const MAX_BUSES: usize = 64;

impl Bus {
    pub const MASTER: Bus = Bus(0);
    pub const MUSIC: Bus = Bus(1);
    pub const EFFECTS: Bus = Bus(2);
    pub const UI: Bus = Bus(3);
    /// The buses every game has, in order, each under the master.
    pub const DEFAULTS: [&'static str; 4] = ["master", "music", "effects", "ui"];

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// How a 3D sound fades with distance (clamped inverse distance): full
/// volume up to `reference` metres, then `reference / (reference + rolloff *
/// (d - reference))`, no quieter than it is at `max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    pub reference: f32,
    pub max: f32,
    pub rolloff: f32,
}

impl Default for Distance {
    fn default() -> Self {
        Distance { reference: 1.0, max: 50.0, rolloff: 1.0 }
    }
}

/// A named way to play sounds.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// One is picked per play by the mixer's seeded random numbers.
    pub sounds: Vec<SoundId>,
    pub volume: f32,
    /// Playback rate range (1 = as recorded, 2 = an octave up); picked per play.
    pub pitch: (f32, f32),
    /// Higher wins a voice when all are busy.
    pub priority: u8,
    /// At most this many copies at once (0 = no limit); the oldest makes room.
    pub max_copies: u16,
    pub bus: Bus,
    /// `Some`: a 3D sound, panned and faded from the listener. `None`: flat.
    pub distance: Option<Distance>,
    pub looping: bool,
}

impl Cue {
    /// One sound, played as it is, on the effects bus, flat.
    pub fn plain(sound: SoundId) -> Cue {
        Cue {
            sounds: vec![sound],
            volume: 1.0,
            pitch: (1.0, 1.0),
            priority: 128,
            max_copies: 0,
            bus: Bus::EFFECTS,
            distance: None,
            looping: false,
        }
    }
}

/// The loaded sounds and the cues that play them. Shared, read only, with
/// the device thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bank {
    pub sounds: Vec<Sound>,
    pub cues: Vec<Cue>,
}

impl Bank {
    /// How much a start of this source matters when the queue is full.
    pub fn priority(&self, source: Source) -> u8 {
        match source {
            Source::Cue(c) => self.cues.get(c.0 as usize).map_or(0, |c| c.priority),
            Source::Sound(_) => 128,
        }
    }
}

/// What a voice plays: a cue, or one sound directly (as [`Cue::plain`],
/// 3D with the default [`Distance`] when given a position).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Cue(CueId),
    Sound(SoundId),
}

/// Starting a voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    pub voice: VoiceId,
    pub source: Source,
    /// Times the cue's volume.
    pub volume: f32,
    /// Times the cue's picked pitch.
    pub pitch: f32,
    /// Where it sounds from; used when the cue is 3D (`None` there: at the listener).
    pub position: Option<Vec3>,
    /// The bus it plays on instead of its cue's (`None`: the cue's).
    pub bus: Option<Bus>,
    /// Whether it loops instead of as its cue says (`None`: as the cue says).
    pub looping: Option<bool>,
    /// Seconds into the sound it starts at.
    pub start: f32,
    /// How it fades with distance instead of its cue's (`Some` makes a flat cue 3D).
    pub distance: Option<Distance>,
}

impl Play {
    pub fn new(voice: VoiceId, source: Source) -> Play {
        Play {
            voice,
            source,
            volume: 1.0,
            pitch: 1.0,
            position: None,
            bus: None,
            looping: None,
            start: 0.0,
            distance: None,
        }
    }
}

/// Where the sound is heard from: usually the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub position: Vec3,
    /// Where the listener looks; with `up`, it decides left and right.
    pub forward: Vec3,
    pub up: Vec3,
}

impl Default for Listener {
    fn default() -> Self {
        Listener { position: Vec3::ZERO, forward: Vec3::new(0.0, 0.0, -1.0), up: Vec3::UP }
    }
}

/// One thing the game tells the mixer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Play(Play),
    /// Fades out every voice with this id (a no-name id does nothing).
    Stop(VoiceId),
    /// Every voice with this id: its volume (times the cue's), ramped.
    SetVolume(VoiceId, f32),
    /// Every voice with this id moves there (3D voices).
    SetPosition(VoiceId, Vec3),
    SetListener(Listener),
    /// A bus's volume (1 = as is), ramped.
    SetBusVolume(Bus, f32),
    /// A bus goes under another (ignored for the master, past [`MAX_BUSES`],
    /// or if it would put a bus under itself).
    SetBusParent(Bus, Bus),
    /// Fades out every voice.
    StopAll,
}

/// An event at a sample frame of game time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timed {
    pub time: u64,
    pub event: Event,
}

impl Timed {
    /// At game step `step`, `offset` frames in (0..800).
    pub fn at_step(step: u64, offset: u32, event: Event) -> Timed {
        Timed { time: step * STEP + offset.min(STEP as u32 - 1) as u64, event }
    }
}
