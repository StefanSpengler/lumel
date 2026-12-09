//! The mixer: voices summed into stereo blocks of [`BLOCK`] frames.
//!
//! Pure: its output depends only on the bank, the settings (with the seed
//! for random picks) and the events, never on a clock. Within a block,
//! events apply at their exact frame. A voice's two gains move to a new
//! target in a straight line over [`RAMP`] frames (volume, bus, listener and
//! 3D changes; targets are refreshed at every block start and after every
//! event), so nothing clicks. A stopped or stolen voice fades out over
//! `voice::FADE` frames. Over the voice cap, the lowest priority voice is
//! stolen, the oldest on ties; a start that ranks below every playing voice
//! is refused. Buses are a tree (the bank's): a voice is heard at its bus's
//! volume times each bus above it, up to the master, which ends in the
//! limiter (`voice::Limiter`). No allocation after `new`.

use super::event::{Bank, Bus, Distance, Event, Listener, Play, SoundId, Source, Timed, VoiceId, MAX_BUSES};
use super::spatial::{spatial, Spatial};
use super::voice::{Limiter, Settings, Voice};
use super::BLOCK;
use crate::math::Vec3;

/// Frames a gain change takes: one block (16.7 ms).
pub const RAMP: u32 = BLOCK as u32;

#[derive(Clone, Debug, PartialEq)]
pub struct MixerSettings {
    /// Voices that sound at once (fading ones not counted).
    pub max_voices: usize,
    /// Seed for the random sound and pitch picks of cues.
    pub seed: u64,
}

impl Default for MixerSettings {
    fn default() -> Self {
        MixerSettings { max_voices: 64, seed: 1 }
    }
}

/// Counts since the mixer started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixerStats {
    pub started: u64,
    /// Starts refused: over the cap and outranked, or naming no cue or sound.
    pub refused: u64,
    /// Voices faded out early to make room (cap or max copies).
    pub stolen: u64,
}

/// One playing voice, for `inspect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceInfo {
    pub voice: VoiceId,
    pub source: Source,
    pub sound: SoundId,
    pub bus: Bus,
    /// The gains it is heading to (left, right), all volumes and 3D included.
    pub gains: [f32; 2],
    pub position: Option<Vec3>,
    pub fading: bool,
}

pub struct Mixer {
    settings: MixerSettings,
    voices: Vec<Voice>,
    time: u64,
    order: u64,
    random: u64,
    listener: Listener,
    /// Each bus's own volume, by [`Bus::index`].
    buses: [f32; MAX_BUSES],
    /// Each bus's volume times every bus above it (`tree`).
    heard: [f32; MAX_BUSES],
    /// Each bus's parent (the master's is itself).
    parents: [u8; MAX_BUSES],
    limiter: Limiter,
    stats: MixerStats,
}

fn sane(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        lo
    }
}

impl Mixer {
    pub fn new(settings: MixerSettings) -> Mixer {
        let slots = settings.max_voices.max(1) * 2 + 8;
        Mixer {
            random: settings.seed ^ 0x9E37_79B9_7F4A_7C15,
            settings,
            voices: Vec::with_capacity(slots),
            time: 0,
            order: 0,
            listener: Listener::default(),
            buses: [1.0; MAX_BUSES],
            heard: [1.0; MAX_BUSES],
            parents: [0; MAX_BUSES],
            limiter: Limiter::default(),
            stats: MixerStats::default(),
        }
    }

    /// A mixer whose first block starts at frame `time` (rounded down to a
    /// block): the same as one that started at 0 and mixed silence until then.
    pub fn starting_at(settings: MixerSettings, time: u64) -> Mixer {
        Mixer { time: time / BLOCK as u64 * BLOCK as u64, ..Mixer::new(settings) }
    }

    /// The first frame of the next block.
    pub fn time(&self) -> u64 {
        self.time
    }

    pub fn stats(&self) -> MixerStats {
        self.stats
    }

    pub fn listener(&self) -> Listener {
        self.listener
    }

    pub fn bus_volume(&self, bus: Bus) -> f32 {
        self.buses.get(bus.index()).copied().unwrap_or(0.0)
    }

    /// The volume `bus` is heard at: its own times every bus above it.
    pub fn heard(&self, bus: Bus) -> f32 {
        self.heard.get(bus.index()).copied().unwrap_or(0.0)
    }

    /// The voices sounding now, in start order.
    pub fn voices(&self) -> impl Iterator<Item = VoiceInfo> + '_ {
        self.voices.iter().filter(|v| !v.done).map(|v| VoiceInfo {
            voice: v.id,
            source: v.source,
            sound: v.sound,
            bus: v.bus,
            gains: v.target,
            position: v.distance.map(|_| v.position),
            fading: v.fade_left > 0,
        })
    }

    /// Mixes the next block into `out` (BLOCK stereo frames, overwritten).
    /// `events` are this block's, in order; earlier ones apply at its start.
    pub fn render_block(&mut self, bank: &Bank, events: &[Timed], out: &mut [f32]) {
        assert_eq!(out.len(), BLOCK * 2, "a block is {BLOCK} stereo frames");
        out.fill(0.0);
        self.retarget_all();
        let mut cursor = 0;
        for e in events {
            let at = e.time.saturating_sub(self.time).min(BLOCK as u64) as usize;
            if at > cursor {
                self.mix(bank, &mut out[cursor * 2..at * 2]);
                cursor = at;
            }
            self.apply(bank, &e.event);
        }
        self.mix(bank, &mut out[cursor * 2..]);
        self.limiter.apply(out);
        self.voices.retain(|v| !v.done);
        self.time += BLOCK as u64;
    }

    fn next_random(&mut self) -> f32 {
        // xorshift64*, top 24 bits as 0..1
        self.random ^= self.random >> 12;
        self.random ^= self.random << 25;
        self.random ^= self.random >> 27;
        (self.random.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn apply(&mut self, bank: &Bank, event: &Event) {
        let named = |v: &Voice, id: VoiceId| id.0 != 0 && v.id == id && !v.done;
        match *event {
            Event::Play(p) => self.start(bank, p),
            Event::Stop(id) => self.voices.iter_mut().filter(|v| named(v, id)).for_each(Voice::fade),
            Event::StopAll => self.voices.iter_mut().for_each(Voice::fade),
            Event::SetVolume(id, volume) => {
                for i in 0..self.voices.len() {
                    if named(&self.voices[i], id) {
                        self.voices[i].volume = sane(volume, 0.0, 16.0);
                        self.retarget(i, RAMP);
                    }
                }
            }
            Event::SetPosition(id, at) => {
                for i in 0..self.voices.len() {
                    if named(&self.voices[i], id) {
                        self.voices[i].position = at;
                        self.retarget(i, RAMP);
                    }
                }
            }
            Event::SetListener(l) => {
                self.listener = l;
                self.retarget_all();
            }
            Event::SetBusVolume(bus, volume) => {
                if let Some(b) = self.buses.get_mut(bus.index()) {
                    *b = sane(volume, 0.0, 16.0);
                    self.tree();
                    self.retarget_all();
                }
            }
            Event::SetBusParent(bus, parent) => {
                let (b, p) = (bus.index(), parent.index());
                if b == 0 || b >= MAX_BUSES || p >= MAX_BUSES || self.above(p).any(|up| up == b) {
                    return;
                }
                self.parents[b] = p as u8;
                self.tree();
                self.retarget_all();
            }
        }
    }

    fn start(&mut self, bank: &Bank, p: Play) {
        let (cue, sound, bend) = match p.source {
            Source::Cue(c) => {
                // Always two draws per cue play, so one cue's settings never shift another's picks.
                let (pick, bend) = (self.next_random(), self.next_random());
                let Some(cue) = bank.cues.get(c.0 as usize) else { return self.stats.refused += 1 };
                let at = ((pick * cue.sounds.len() as f32) as usize).min(cue.sounds.len().max(1) - 1);
                let Some(&sound) = cue.sounds.get(at) else { return self.stats.refused += 1 };
                (Settings::of(cue), sound, bend)
            }
            Source::Sound(s) => (Settings::plain(p.position.map(|_| Distance::default())), s, 0.0),
        };
        if !bank.sounds.get(sound.0 as usize).is_some_and(|s| s.frames() > 0) {
            return self.stats.refused += 1;
        }
        if cue.max_copies > 0 {
            let copy = |v: &&mut Voice| v.live() && v.source == p.source;
            if self.voices.iter().filter(|v| v.live() && v.source == p.source).count() >= cue.max_copies as usize {
                self.voices.iter_mut().filter(copy).min_by_key(|v| v.order).into_iter().for_each(Voice::fade);
                self.stats.stolen += 1;
            }
        }
        if self.voices.iter().filter(|v| v.live()).count() >= self.settings.max_voices.max(1) {
            match self.voices.iter_mut().filter(|v| v.live()).min_by_key(|v| (v.priority, v.order)) {
                Some(v) if v.priority <= cue.priority => {
                    v.fade();
                    self.stats.stolen += 1;
                }
                _ => return self.stats.refused += 1,
            }
        }
        if self.voices.len() == self.voices.capacity() {
            // Too many still fading: cut the one closest to silence.
            let i = (0..self.voices.len()).min_by_key(|&i| (self.voices[i].fade_left.wrapping_sub(1), i)).unwrap();
            self.voices.remove(i);
        }
        let (lo, hi) = (sane(cue.pitch.0, 0.01, 16.0), sane(cue.pitch.1, 0.01, 16.0));
        self.order += 1;
        self.stats.started += 1;
        let position = p.position.filter(|q| q.x.is_finite() && q.y.is_finite() && q.z.is_finite());
        self.voices.push(Voice {
            id: p.voice,
            source: p.source,
            sound,
            order: self.order,
            priority: cue.priority,
            bus: p.bus.unwrap_or(cue.bus),
            looping: p.looping.unwrap_or(cue.looping),
            distance: p.distance.or(cue.distance),
            position: position.unwrap_or(self.listener.position),
            cue_volume: sane(cue.volume, 0.0, 16.0),
            volume: sane(p.volume, 0.0, 16.0),
            rate: (lo + (hi - lo) * bend) as f64 * sane(p.pitch, 0.01, 16.0) as f64,
            doppler: 1.0,
            // Sounds are kept at the mixer's rate: a start in seconds is that many frames in (32.32 fixed point).
            pos: ((sane(p.start, 0.0, 3600.0) as f64 * super::RATE as f64) as u64) << 32,
            gain: [0.0; 2],
            target: [0.0; 2],
            slope: [0.0; 2],
            ramp_left: 0,
            fade_left: 0,
            done: false,
        });
        self.retarget(self.voices.len() - 1, 0);
    }

    /// Points voice `i`'s gains at what its settings ask for now, over `ramp` frames.
    fn retarget(&mut self, i: usize, ramp: u32) {
        let v = &self.voices[i];
        let s = match &v.distance {
            Some(d) => spatial(&self.listener, v.position, d),
            None => Spatial { left: 1.0, right: 1.0, rate: 1.0 },
        };
        let bus = self.heard.get(v.bus.index()).copied().unwrap_or(0.0);
        let base = v.cue_volume * v.volume * bus;
        let v = &mut self.voices[i];
        v.doppler = s.rate;
        v.aim([base * s.left, base * s.right], ramp);
    }

    /// Bus `b` and every bus above it, up to the master (`SetBusParent`
    /// refuses loops, so this ends; capped all the same).
    fn above(&self, b: usize) -> impl Iterator<Item = usize> + '_ {
        let mut at = Some(b);
        std::iter::from_fn(move || {
            let now = at?;
            at = (now != 0).then(|| self.parents[now] as usize);
            Some(now)
        })
        .take(MAX_BUSES)
    }

    /// Each bus's heard volume: its own times its parent's, and so on up to the master.
    fn tree(&mut self) {
        for i in 0..MAX_BUSES {
            self.heard[i] = self.above(i).map(|b| self.buses[b]).product();
        }
    }

    fn retarget_all(&mut self) {
        (0..self.voices.len()).for_each(|i| self.retarget(i, RAMP));
    }

    fn mix(&mut self, bank: &Bank, out: &mut [f32]) {
        for v in self.voices.iter_mut().filter(|v| !v.done) {
            v.mix_into(&bank.sounds[v.sound.0 as usize], out);
        }
    }
}
