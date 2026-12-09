//! Sounds and buses as scripts reach them (`script::game_api`): each sound a
//! script starts has a handle, and so does the music; their volume blends
//! and they move and stop by handle; a bus's volume blends and it mutes.
//! The game hands the handles out (`Game::new_sound_handle`), so a script
//! has one at once; `ui_run` carries the asks out here and tells the game
//! what plays ([`GameSound::script_sounds`]).
//!
//! Whether a sound still plays is worked out from its length, not heard
//! from the mixer (the window's mixer runs on the device's thread): a sound
//! that doesn't loop plays for its cue's longest sound at its pitch, so a
//! cue of several sounds counts its longest.

use super::GameSound;
use crate::audio::{Bus, Event, Play, Source, VoiceId, RATE, STEP};
use crate::control::object_value::Ease;
use crate::game::outside::SoundInfo;
use crate::math::Vec3;

/// Script sounds kept by handle (the oldest are let go; they have long ended).
const MAX_SCRIPT_VOICES: usize = 256;

/// A sound a script started, by handle.
#[derive(Clone, Debug)]
pub(super) struct ScriptVoice {
    handle: u32,
    pub(super) voice: VoiceId,
    /// The cue's name as asked (two lines with the same files share a cue).
    name: String,
    bus: Bus,
    looping: bool,
    pitch: f32,
    volume: f32,
    at: Option<Vec3>,
    /// The step it ends at (`None`: it loops, or the music).
    ends: Option<u64>,
    stopped: bool,
}

/// A script sound's volume blending (to 0 and then stopped: `stop`).
#[derive(Clone, Copy, Debug)]
pub(super) struct VoiceFade {
    handle: u32,
    from: f32,
    to: f32,
    steps: u32,
    done: u32,
    ease: Ease,
    stop: bool,
}

/// How a script sound starts (`play_sound`'s options, checked).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub at: Option<Vec3>,
    /// A bus by name instead of the cue's own.
    pub bus: Option<String>,
    pub looping: Option<bool>,
    pub volume: f32,
    pub pitch: f32,
    /// Steps its volume rises from 0 over.
    pub fade: u32,
    pub start: f32,
    /// The UI file that started it: its own cue of that name comes first.
    pub ui_file: Option<usize>,
}

impl GameSound {
    /// Starts cue `name` as sound `handle`. `Err` names the cues when none is so called.
    pub fn play_handle(&mut self, handle: u32, name: &str, s: Start) -> Result<(), String> {
        let own = s.ui_file.and_then(|f| self.cue(super::Scope::Ui(f), name));
        let Some(cue) = own.or_else(|| self.named(name)) else {
            let names = self.cue_names();
            return Err(match names.is_empty() {
                true => format!("there is no sound cue called {name} (the scene and its UI declare none)"),
                false => format!("there is no sound cue called {name} (cues: {})", names.join(", ")),
            });
        };
        // Room: ended sounds are let go first; a live one never is (its handle would stop working).
        if self.script_voices.len() >= MAX_SCRIPT_VOICES {
            let step = self.step;
            self.script_voices.retain(|v| !v.stopped && v.ends.map_or(true, |e| step < e));
        }
        if self.script_voices.len() >= MAX_SCRIPT_VOICES {
            return Err(format!("at most {MAX_SCRIPT_VOICES} script sounds play at once (stop_sound ends one)"));
        }
        let given = s.bus.as_deref().map(|b| self.named_bus(b)).transpose()?;
        let voice = self.voice();
        let c = self.bank.cues.get(cue.0 as usize).cloned();
        let (bus, looping) = match &c {
            Some(c) => (given.unwrap_or(c.bus), s.looping.unwrap_or(c.looping)),
            None => (given.unwrap_or(Bus::EFFECTS), s.looping.unwrap_or(false)),
        };
        // The longest of its sounds from where it starts, at its lowest pitch.
        let ends = match (&c, looping) {
            (Some(c), false) => {
                let frames = c.sounds.iter().filter_map(|s| self.bank.sounds.get(s.0 as usize)).map(|s| s.frames());
                let left = (frames.max().unwrap_or(0) as f32 / RATE as f32 - s.start).max(0.0);
                let seconds = left / (c.pitch.0 * s.pitch).max(0.01);
                let steps = (seconds * RATE as f32 / STEP as f32).ceil() as u64;
                Some(self.step + steps.max(1))
            }
            _ => None,
        };
        let first = if s.fade > 0 { 0.0 } else { s.volume };
        self.note_start(cue);
        let play = Play {
            volume: first,
            pitch: s.pitch,
            position: s.at,
            bus: given,
            looping: s.looping,
            start: s.start,
            ..Play::new(voice, Source::Cue(cue))
        };
        self.push(Event::Play(play));
        let v = ScriptVoice {
            handle,
            voice,
            name: name.to_string(),
            bus,
            looping,
            pitch: s.pitch,
            volume: first,
            at: s.at,
            ends,
            stopped: false,
        };
        self.script_voices.push(v);
        if s.fade > 0 {
            self.fade_sound(handle, s.volume, s.fade, Ease::Linear, false);
        }
        Ok(())
    }

    /// Sound `handle`'s voice: a script's, or the music's.
    fn voice_of(&self, handle: u32) -> Option<VoiceId> {
        match self.music_handle {
            Some((h, voice)) if h == handle => Some(voice),
            _ => self.script_voices.iter().find(|v| v.handle == handle).map(|v| v.voice),
        }
    }

    /// Sound `handle`'s volume goes to `to` over `steps` with `ease` (0 steps: at once);
    /// `stop`: then it ends. False if no sound has the handle.
    pub fn fade_sound(&mut self, handle: u32, to: f32, steps: u32, ease: Ease, stop: bool) -> bool {
        let Some(voice) = self.voice_of(handle) else { return false };
        // A sound fading out to its end stays on its way out.
        if !stop && self.voice_fades.iter().any(|f| f.handle == handle && f.stop) {
            return true;
        }
        self.voice_fades.retain(|f| f.handle != handle);
        // The music's own crossfade in gives way to a script's change, from where it is.
        let crossfade = self.fades.iter().find(|f| f.voice == voice).map(super::Fade::volume);
        self.fades.retain(|f| f.voice != voice);
        if let Some(now) = crossfade {
            self.music_volume = now;
        }
        let from = self.script_voices.iter().find(|v| v.handle == handle).map_or(self.music_volume, |v| v.volume);
        match steps {
            0 if stop => self.end_sound(handle, voice),
            0 => self.put_voice(handle, voice, to),
            _ => self.voice_fades.push(VoiceFade { handle, from, to, steps, done: 0, ease, stop }),
        }
        true
    }

    fn put_voice(&mut self, handle: u32, voice: VoiceId, volume: f32) {
        match self.script_voices.iter_mut().find(|v| v.handle == handle) {
            Some(v) => v.volume = volume,
            None => self.music_volume = volume,
        }
        self.push(Event::SetVolume(voice, volume));
    }

    fn end_sound(&mut self, handle: u32, voice: VoiceId) {
        if let Some(v) = self.script_voices.iter_mut().find(|v| v.handle == handle) {
            v.stopped = true;
        }
        if self.music_handle.is_some_and(|(h, _)| h == handle) {
            self.music = None;
            self.music_handle = None;
        }
        self.push(Event::Stop(voice));
    }

    /// Sound `handle` sounds from `at` from now on. False if no sound has the handle.
    pub fn move_sound(&mut self, handle: u32, at: Vec3) -> bool {
        let Some(voice) = self.voice_of(handle) else { return false };
        if let Some(v) = self.script_voices.iter_mut().find(|v| v.handle == handle) {
            v.at = Some(at);
        }
        self.push(Event::SetPosition(voice, at));
        true
    }

    /// Every live sound playing `cue` (scripts' and commands') fades out over `steps` and ends.
    /// The music counts too; an object's emitter and touch sounds are the object's.
    pub fn stop_cue(&mut self, cue: &str, steps: u32) {
        // By name: two cue lines with the same files share one cue in the bank.
        let mut handles: Vec<u32> = (self.script_voices.iter())
            .filter(|v| !v.stopped && v.name.eq_ignore_ascii_case(cue))
            .map(|v| v.handle)
            .collect();
        let music = self.music.filter(|m| self.cue_name(m.1).is_some_and(|n| n.eq_ignore_ascii_case(cue)));
        if let Some((voice, _)) = music {
            match self.music_handle() {
                Some(handle) => handles.push(handle),
                None => {
                    self.fades.retain(|f| f.voice != voice);
                    self.music = None;
                    self.push(Event::Stop(voice));
                }
            }
        }
        for handle in handles {
            self.fade_sound(handle, 0.0, steps, Ease::Linear, true);
        }
    }

    /// One step of every bus and sound blend (from `end_step`).
    pub(super) fn step_script_sounds(&mut self) {
        self.step_buses();
        for i in 0..self.voice_fades.len() {
            let f = &mut self.voice_fades[i];
            f.done += 1;
            let t = f.ease.apply(f.done as f32 / f.steps as f32);
            let (handle, volume, end) = (f.handle, f.from + (f.to - f.from) * t, f.stop && f.done >= f.steps);
            if let Some(voice) = self.voice_of(handle) {
                match end {
                    true => self.end_sound(handle, voice),
                    false => self.put_voice(handle, voice, volume),
                }
            }
        }
        self.voice_fades.retain(|f| f.done < f.steps);
        // Sounds that ended are let go as the step ends (the next step's tell no longer has them).
        let next = self.step + 1;
        self.script_voices.retain(|v| !v.stopped && v.ends.map_or(true, |e| next < e));
    }

    /// A new game (its handles start over): the old game's script sounds end,
    /// and the music, if it plays on, waits for a handle from the new one.
    /// Another game took over without a load (a recording's fresh start):
    /// the old one's script sounds end and the music plays on at its own volume.
    pub fn new_game(&mut self) {
        let scripted = self.end_script_sounds();
        if let Some((voice, _)) = self.music.filter(|m| scripted != 1.0 && !self.fades.iter().any(|f| f.voice == m.0)) {
            self.push(Event::SetVolume(voice, 1.0));
        }
    }

    /// Gives the music's volume as scripts left it (1: untouched).
    pub(super) fn end_script_sounds(&mut self) -> f32 {
        for v in std::mem::take(&mut self.script_voices) {
            if !v.stopped {
                self.push(Event::Stop(v.voice));
            }
        }
        // A fade a script began on the music stops where it is.
        let music = self.music_handle.map(|m| m.0);
        let fading = self.voice_fades.iter().find(|f| Some(f.handle) == music).copied();
        let left = fading
            .map_or(self.music_volume, |f| f.from + (f.to - f.from) * f.ease.apply(f.done as f32 / f.steps as f32));
        self.voice_fades.clear();
        self.music_handle = None;
        self.music_volume = 1.0;
        left
    }

    /// The music's handle, if it has one (`ui_run` gives it one from the game).
    pub fn music_handle(&self) -> Option<u32> {
        self.music_handle.filter(|(_, v)| self.music.is_some_and(|m| m.0 == *v)).map(|(h, _)| h)
    }

    /// Whether the music plays and has no handle yet.
    pub fn music_wants_handle(&self) -> bool {
        self.music.is_some() && self.music_handle().is_none()
    }

    /// The music is known to scripts as sound `handle` from now on.
    pub fn name_music(&mut self, handle: u32) {
        self.music_handle = self.music.map(|m| (handle, m.0));
        self.music_volume = 1.0;
    }

    /// Every sound scripts can reach now: the music, then theirs (one fading out to its end still plays).
    pub fn script_sounds(&self) -> Vec<SoundInfo> {
        let mut out = Vec::new();
        if let (Some(handle), Some((_, cue))) = (self.music_handle(), self.music) {
            let c = self.bank.cues.get(cue.0 as usize);
            out.push(SoundInfo {
                handle,
                cue: self.cue_name(cue).unwrap_or("?").to_string(),
                bus: self.bus_name(c.map_or(Bus::MUSIC, |c| c.bus)).to_string(),
                looping: c.is_some_and(|c| c.looping),
                pitch: 1.0,
                volume: self.music_volume,
                at: None,
                playing: true,
            });
        }
        for v in &self.script_voices {
            out.push(SoundInfo {
                handle: v.handle,
                cue: v.name.clone(),
                bus: self.bus_name(v.bus).to_string(),
                looping: v.looping,
                pitch: v.pitch,
                volume: v.volume,
                at: v.at,
                playing: !v.stopped && v.ends.map_or(true, |e| self.step < e),
            });
        }
        out
    }
}
