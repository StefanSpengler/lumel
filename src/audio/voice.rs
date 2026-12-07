//! One playing voice: where it is in its sound, its gains and their ramp,
//! its fade-out, and adding itself into a stretch of the mix. Positions are
//! frames in 32.32 fixed point, read with linear interpolation, so a pitch
//! is an exact integer step and nothing drifts over a long loop.

use super::event::{Bus, Cue, Distance, SoundId, Source, VoiceId};
use super::Sound;
use crate::math::Vec3;

/// Frames a stopped or stolen voice takes to fade out (5 ms).
pub const FADE: u32 = 240;
/// 1.0 in 32.32 fixed point.
pub const ONE: u64 = 1 << 32;

#[derive(Clone, Copy)]
pub struct Voice {
    pub id: VoiceId,
    pub source: Source,
    pub sound: SoundId,
    /// Start order: older voices have smaller numbers.
    pub order: u64,
    pub priority: u8,
    pub bus: Bus,
    pub looping: bool,
    pub distance: Option<Distance>,
    pub position: Vec3,
    pub cue_volume: f32,
    pub volume: f32,
    /// Playback rate (pitch).
    pub rate: f64,
    /// The 3D pitch change (doppler's slot): 1 for now.
    pub doppler: f32,
    pub pos: u64,
    pub gain: [f32; 2],
    pub target: [f32; 2],
    pub slope: [f32; 2],
    pub ramp_left: u32,
    /// 0: not fading; else frames left + 1.
    pub fade_left: u32,
    pub done: bool,
}

impl Voice {
    /// Sounding and not fading.
    pub fn live(&self) -> bool {
        !self.done && self.fade_left == 0
    }

    pub fn fade(&mut self) {
        if self.live() {
            self.fade_left = FADE + 1;
        }
    }

    /// Points the gains at `target`, over `ramp` frames (0: at once).
    pub fn aim(&mut self, target: [f32; 2], ramp: u32) {
        if ramp == 0 {
            (self.gain, self.target, self.ramp_left) = (target, target, 0);
        } else if target != self.target {
            self.target = target;
            self.slope = [(target[0] - self.gain[0]) / ramp as f32, (target[1] - self.gain[1]) / ramp as f32];
            self.ramp_left = ramp;
        }
    }

    /// Adds this voice into `out` (stereo frames), stopping when it ends.
    pub fn mix_into(&mut self, sound: &Sound, out: &mut [f32]) {
        let frames = sound.frames() as u64;
        let step = (self.rate * self.doppler as f64 * ONE as f64) as u64;
        let (stereo, flat) = (sound.channels == 2, self.distance.is_none());
        let s = &sound.samples;
        if frames == 0 {
            // Its sound was swapped for an empty one (a file saved with no samples).
            self.done = true;
            return;
        }
        for frame in out.chunks_exact_mut(2) {
            let mut index = self.pos >> 32;
            if index >= frames {
                if !self.looping {
                    self.done = true;
                    return;
                }
                self.pos %= frames * ONE;
                index = self.pos >> 32;
            }
            let fade = if self.fade_left > 0 {
                self.fade_left -= 1;
                if self.fade_left == 0 {
                    self.done = true;
                    return;
                }
                self.fade_left as f32 / FADE as f32
            } else {
                1.0
            };
            let next = if index + 1 < frames {
                index + 1
            } else if self.looping {
                0
            } else {
                index
            };
            let t = (self.pos & (ONE - 1)) as f32 / ONE as f32;
            let (l, r) = if stereo {
                let (a, b) = (index as usize * 2, next as usize * 2);
                let l = s[a] + (s[b] - s[a]) * t;
                let r = s[a + 1] + (s[b + 1] - s[a + 1]) * t;
                // A 3D voice is one point: both channels together, then panned.
                if flat {
                    (l, r)
                } else {
                    ((l + r) * 0.5, (l + r) * 0.5)
                }
            } else {
                let (a, b) = (s[index as usize], s[next as usize]);
                let m = a + (b - a) * t;
                (m, m)
            };
            if self.ramp_left > 0 {
                self.ramp_left -= 1;
                self.gain = if self.ramp_left == 0 {
                    self.target
                } else {
                    [self.gain[0] + self.slope[0], self.gain[1] + self.slope[1]]
                };
            }
            frame[0] += l * self.gain[0] * fade;
            frame[1] += r * self.gain[1] * fade;
            self.pos += step;
        }
    }
}

/// A cue's playing settings, without its sound list (so playing a plain
/// sound needs no allocation).
#[derive(Clone, Copy)]
pub struct Settings {
    pub volume: f32,
    pub pitch: (f32, f32),
    pub priority: u8,
    pub max_copies: u16,
    pub bus: Bus,
    pub distance: Option<Distance>,
    pub looping: bool,
}

impl Settings {
    pub fn of(c: &Cue) -> Settings {
        let (volume, pitch, priority, max_copies) = (c.volume, c.pitch, c.priority, c.max_copies);
        Settings { volume, pitch, priority, max_copies, bus: c.bus, distance: c.distance, looping: c.looping }
    }

    /// As [`Cue::plain`].
    pub fn plain(distance: Option<Distance>) -> Settings {
        Settings {
            volume: 1.0,
            pitch: (1.0, 1.0),
            priority: 128,
            max_copies: 0,
            bus: Bus::Effects,
            distance,
            looping: false,
        }
    }
}

/// The master bus's peak limiter: instant attack, about 100 ms release,
/// never above [`Limiter::CEILING`].
#[derive(Default)]
pub struct Limiter {
    envelope: f32,
}

impl Limiter {
    /// -1 dBFS.
    pub const CEILING: f32 = 0.891;
    /// Per-frame release: exp(-1 / (0.1 s * 48 kHz)).
    const RELEASE: f32 = 0.999_791_7;

    pub fn apply(&mut self, out: &mut [f32]) {
        for frame in out.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            if !peak.is_finite() {
                frame.fill(0.0);
                continue;
            }
            self.envelope = peak.max(self.envelope * Self::RELEASE);
            if self.envelope > Self::CEILING {
                // Clamped too: the rounding of x * (CEILING / envelope) can land a hair above.
                let g = Self::CEILING / self.envelope;
                frame[0] = (frame[0] * g).clamp(-Self::CEILING, Self::CEILING);
                frame[1] = (frame[1] * g).clamp(-Self::CEILING, Self::CEILING);
            }
        }
    }
}
