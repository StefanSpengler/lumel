//! What one step plays: touch sounds and UI sounds as the step reports
//! them, then the listener, emitters and music fades as the step ends.

use super::{Fade, GameSound, Scope, CROSSFADE_STEPS};
use crate::audio::{Bus, CueId, Event, Listener, Play, SoundId, Source, Timed, VoiceId};
use crate::camera::Camera;
use crate::control::object_value::Ease;
use crate::game::{Event as GameEvent, Game, ObjectId};
use crate::math::Vec3;
use crate::ui::{Request, Stepped};

/// A looping voice following a live object.
#[derive(Clone, Copy, Debug)]
pub(super) struct Emitter {
    object: ObjectId,
    cue: CueId,
    voice: VoiceId,
    at: Vec3,
}

/// An object's name without a spawned copy's " #N".
fn template_name(name: &str) -> &str {
    match name.rsplit_once(" #") {
        Some((template, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => template,
        _ => name,
    }
}

/// Where an object is now (its placed position).
fn position(game: &Game, id: ObjectId) -> Option<Vec3> {
    game.get(id).map(|t| t.object.as_ref().map_or(t.at, |o| o.position))
}

impl GameSound {
    fn push(&mut self, event: Event) {
        self.events.push(Timed::at_step(self.step, 0, event));
    }

    fn voice(&mut self) -> VoiceId {
        self.next_voice += 1;
        VoiceId(self.next_voice - 1)
    }

    /// Starts `cue` (as `voice`), logging its name.
    fn start(&mut self, cue: CueId, voice: VoiceId, volume: f32, position: Option<Vec3>) {
        let name = self.cue_name(cue).unwrap_or("?").to_string();
        self.started.push((self.step, name));
        self.push(Event::Play(Play { volume, position, ..Play::new(voice, Source::Cue(cue)) }));
    }

    /// The object called `name`'s touch or emitter cue: its own lines, or
    /// for a spawned copy ("T #N", no object of its own), its template's.
    fn object_cue(&self, name: &str, emitter: bool) -> Option<CueId> {
        let find = |name: &str| self.objects.iter().find(|o| o.0.eq_ignore_ascii_case(name));
        let o = match find(name) {
            Some(o) => o,
            None if self.names.iter().any(|n| n.eq_ignore_ascii_case(name)) => return None,
            None => find(template_name(name))?,
        };
        if emitter {
            o.2
        } else {
            o.1
        }
    }

    /// The step's sounds from what it did: touches, UI sounds and volumes.
    /// Call it right after the step, before a restart or new scene replaces `game`.
    pub fn react(&mut self, stepped: &Stepped, game: &Game) {
        if !self.active() {
            return;
        }
        // One touch can be several events (collected, and each trigger): one sound per object.
        let mut played: Vec<&str> = Vec::new();
        for e in &stepped.events {
            let (GameEvent::Collected(name) | GameEvent::Triggered { by: name, .. } | GameEvent::Killed(name)) = e
            else {
                continue;
            };
            if played.iter().any(|p| p.eq_ignore_ascii_case(name)) {
                continue;
            }
            played.push(name);
            if let Some(cue) = self.object_cue(name, false) {
                let at = game.find(name).and_then(|id| position(game, id));
                self.start(cue, VoiceId(0), 1.0, at);
            }
        }
        for r in &stepped.requests {
            match r {
                Request::Sound { file, cue } => {
                    if let Some(cue) = self.cue(Scope::Ui(*file), cue) {
                        self.start(cue, VoiceId(0), 1.0, None);
                    }
                }
                Request::Volume { bus, percent, relative } => {
                    // The player's own change wins over a script's fade still running.
                    self.bus_fades.retain(|f| f.bus != *bus);
                    let v = &mut self.volumes[bus.index()];
                    *v = if *relative { *v + percent } else { *percent }.clamp(0, 100);
                    let volume = *v as f32 / 100.0;
                    self.push(Event::SetBusVolume(*bus, volume));
                }
                _ => {}
            }
        }
    }

    /// Ends the step: the listener at `camera`, emitters started, moved and
    /// stopped with their objects, music fades; mixes it when following.
    pub fn end_step(&mut self, game: &Game, camera: &Camera) {
        if self.active() {
            self.push(Event::SetListener(Listener {
                position: camera.position,
                forward: camera.forward(),
                up: Vec3::UP,
            }));
            self.emitters(game);
            self.fade();
        }
        if !self.bus_fades.is_empty() {
            self.fade_buses();
        }
        self.mix();
        self.step += 1;
    }

    fn emitters(&mut self, game: &Game) {
        if self.objects.iter().all(|o| o.2.is_none()) && self.emitters.is_empty() {
            return;
        }
        for i in (0..self.emitters.len()).rev() {
            let e = self.emitters[i];
            match position(game, e.object) {
                None => {
                    self.push(Event::Stop(e.voice));
                    self.emitters.remove(i);
                }
                Some(at) if at != e.at => {
                    self.emitters[i].at = at;
                    self.push(Event::SetPosition(e.voice, at));
                }
                Some(_) => {}
            }
        }
        let new: Vec<(ObjectId, CueId, Vec3)> = game
            .things()
            .filter(|(id, t)| !t.template && !self.emitters.iter().any(|e| e.object == *id))
            .filter_map(|(id, t)| Some((id, self.object_cue(&t.name, true)?, position(game, id)?)))
            .collect();
        for (object, cue, at) in new {
            let voice = self.voice();
            self.start(cue, voice, 1.0, Some(at));
            self.emitters.push(Emitter { object, cue, voice, at });
        }
    }

    fn fade(&mut self) {
        let mut stops = Vec::new();
        for f in &mut self.fades {
            f.done += 1;
            let volume = f.volume();
            self.events.push(Timed::at_step(self.step, 0, Event::SetVolume(f.voice, volume)));
            if f.done >= CROSSFADE_STEPS && f.stop_after {
                stops.push(f.voice);
            }
        }
        self.fades.retain(|f| f.done < CROSSFADE_STEPS);
        for voice in stops {
            self.push(Event::Stop(voice));
        }
    }

    /// A new game: emitters stop (they start again with their objects), and
    /// `music` plays: kept if it already does, else crossfaded in.
    pub(super) fn restart(&mut self, music: Option<CueId>) {
        for e in std::mem::take(&mut self.emitters) {
            self.push(Event::Stop(e.voice));
        }
        if self.music.map(|m| m.1) == music {
            return;
        }
        let first = self.music.is_none();
        if let Some((voice, _)) = self.music.take() {
            // From where it is now: it may still be fading in.
            let now = self.fades.iter().find(|f| f.voice == voice).map_or(1.0, Fade::volume);
            self.fades.retain(|f| f.voice != voice);
            self.fades.push(Fade { voice, from: now, to: 0.0, done: 0, stop_after: true });
        }
        if let Some(cue) = music {
            let voice = self.voice();
            let volume = if first { 1.0 } else { 0.0 };
            self.start(cue, voice, volume, None);
            if !first {
                self.fades.push(Fade { voice, from: 0.0, to: 1.0, done: 0, stop_after: false });
            }
            self.music = Some((voice, cue));
        }
    }

    /// `sound` holds samples again (its file read after failing): the music
    /// and emitters using it ended at once, so they start again next step.
    pub(super) fn revive(&mut self, sound: SoundId) {
        let uses = |s: &GameSound, cue: CueId| s.bank.cues[cue.0 as usize].sounds.contains(&sound);
        if let Some((voice, cue)) = self.music.filter(|m| uses(self, m.1)) {
            self.fades.retain(|f| f.voice != voice);
            self.push(Event::Stop(voice));
            let voice = self.voice();
            self.start(cue, voice, 1.0, None);
            self.music = Some((voice, cue));
        }
        for i in (0..self.emitters.len()).rev() {
            if uses(self, self.emitters[i].cue) {
                self.push(Event::Stop(self.emitters[i].voice));
                self.emitters.remove(i);
            }
        }
    }

    /// A bus's volume in percent.
    pub fn volume(&self, bus: Bus) -> i32 {
        self.volumes[bus.index()]
    }

    /// The cue a script names: the scene's, else the first UI file's that has it.
    fn named(&self, name: &str) -> Option<CueId> {
        let first_ui = self
            .defs
            .iter()
            .filter(|d| d.line.name.eq_ignore_ascii_case(name))
            .filter_map(|d| match d.scope {
                Scope::Ui(f) => Some(f),
                Scope::Scene => None,
            })
            .min();
        self.cue(Scope::Scene, name).or_else(|| self.cue(Scope::Ui(first_ui?), name))
    }

    /// A script's `play_sound`: cue `name` once (at `at`: heard from there). False if no cue is so called.
    pub fn play_named(&mut self, name: &str, at: Option<Vec3>) -> bool {
        let Some(cue) = self.named(name) else { return false };
        let voice = self.voice();
        self.start(cue, voice, 1.0, at);
        if self.script_voices.len() >= MAX_SCRIPT_VOICES {
            self.script_voices.remove(0);
        }
        self.script_voices.push((voice, cue));
        true
    }

    /// A script's `stop_sound`: every voice of cue `name` a script started stops. False if no cue is so called.
    pub fn stop_named(&mut self, name: &str) -> bool {
        let Some(cue) = self.named(name) else { return false };
        let (stop, keep): (Vec<_>, Vec<_>) = self.script_voices.iter().partition(|v| v.1 == cue);
        self.script_voices = keep;
        for (voice, _) in stop {
            self.push(Event::Stop(voice));
        }
        true
    }

    /// A script's `set_music`: the music becomes cue `name` ("" for none), as a
    /// new scene's would (kept if it plays, else crossfaded). False if no cue is so called.
    pub fn set_music(&mut self, name: &str) -> bool {
        let cue = match name {
            "" => None,
            name => match self.named(name) {
                Some(cue) => Some(cue),
                None => return false,
            },
        };
        let emitters = std::mem::take(&mut self.emitters);
        self.restart(cue);
        self.emitters = emitters;
        true
    }

    /// Every cue a script may name (the scene's, then the UI files'), each once.
    pub fn cue_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for d in &self.defs {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&d.line.name)) {
                names.push(d.line.name.clone());
            }
        }
        names
    }

    /// The music's cue name ("" for none).
    pub fn music_name(&self) -> &str {
        self.music.and_then(|m| self.cue_name(m.1)).unwrap_or("")
    }

    /// A script's `set_volume`: bus `bus` goes to `percent` over `steps` steps with `ease` (0: now).
    pub fn fade_bus(&mut self, bus: Bus, percent: f32, steps: u32, ease: Ease) {
        self.bus_fades.retain(|f| f.bus != bus);
        let from = self.volumes[bus.index()] as f32;
        let fade = BusFade { bus, from, to: percent.clamp(0.0, 100.0), steps, done: 0, ease };
        match steps {
            0 => self.put_bus(bus, fade.to),
            _ => self.bus_fades.push(fade),
        }
    }

    fn put_bus(&mut self, bus: Bus, percent: f32) {
        self.volumes[bus.index()] = percent.round() as i32;
        self.push(Event::SetBusVolume(bus, percent / 100.0));
    }

    /// One step of every bus blend (from `end_step`).
    fn fade_buses(&mut self) {
        for i in 0..self.bus_fades.len() {
            let f = &mut self.bus_fades[i];
            f.done += 1;
            let t = f.ease.apply(f.done as f32 / f.steps as f32);
            let (bus, percent) = (f.bus, f.from + (f.to - f.from) * t);
            self.put_bus(bus, percent);
        }
        self.bus_fades.retain(|f| f.done < f.steps);
    }
}

/// Script voices kept for `stop_sound` (the oldest are let go; they have long ended).
const MAX_SCRIPT_VOICES: usize = 256;

/// A bus volume blending to a script's `set_volume`.
#[derive(Clone, Copy, Debug)]
pub(super) struct BusFade {
    bus: Bus,
    from: f32,
    to: f32,
    steps: u32,
    done: u32,
    ease: Ease,
}
