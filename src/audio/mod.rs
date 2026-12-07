//! Sound: loading sound files and mixing them.
//!
//! Everything runs at one rate, [`RATE`] (48 kHz), in stereo float. Audio
//! time is game time: one 60 Hz step is [`STEP`] (800) sample frames, and an
//! event at step `s` happens at frame `s * 800 + offset`. The mix is a pure
//! function of the loaded sounds and the list of timed events
//! ([`render`]), so the same events always give the same bits.
//!
//! - `wav`, `qoa`: reading sound files (and writing WAV and QOA)
//! - `resample`: every sound is brought to 48 kHz once, at load
//! - `maths`: sine without the platform's maths library, so results match on any PC
//! - `event`: what the game says to the mixer ([`Event`], [`Timed`]), cues and the [`Bank`]
//! - `spatial`: distance falloff and stereo pan from the listener
//! - `mixer`: voices, buses, stealing; one block at a time
//! - `voice`: one playing voice (position, gains, fade) and the master limiter

mod event;
mod maths;
mod mixer;
mod qoa;
mod resample;
mod spatial;
mod voice;
mod wav;

#[cfg(test)]
mod tests;

pub use event::{Bank, Bus, Cue, CueId, Distance, Event, Listener, Play, SoundId, Source, Timed, VoiceId};
pub use mixer::{Mixer, MixerSettings, MixerStats, VoiceInfo};
pub use qoa::{decode_qoa, encode_qoa};
pub use resample::resample;
pub use wav::{decode_wav, encode_wav, write_wav};

/// The one sample rate of the mixer and of every loaded sound.
pub const RATE: u32 = 48_000;
/// Sample frames per 60 Hz game step: audio time is game time.
pub const STEP: u64 = 800;
/// Sample frames the mixer makes at once: one game step.
pub const BLOCK: usize = 800;

/// A sound ready to play: 48 kHz, one or two channels, samples interleaved
/// (left, right) in -1..1.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub channels: u8,
    pub samples: Vec<f32>,
}

impl Sound {
    /// How many sample frames (one per channel) it lasts.
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }
}

/// Reads a WAV or QOA file (told apart by its first bytes) and brings it to 48 kHz.
pub fn load(bytes: &[u8]) -> Result<Sound, String> {
    let (rate, channels, samples) = if bytes.starts_with(b"qoaf") { decode_qoa(bytes)? } else { decode_wav(bytes)? };
    Ok(Sound { channels, samples: resample(&samples, channels, rate)? })
}

/// Renders a whole event list offline: `frames` sample frames of stereo,
/// interleaved. Events apply in time order, ties in list order.
pub fn render(bank: &Bank, settings: &MixerSettings, events: &[Timed], frames: usize) -> Vec<f32> {
    let mut sorted = events.to_vec();
    sorted.sort_by_key(|e| e.time); // stable: ties keep list order
    let mut mixer = Mixer::new(settings.clone());
    let mut out = vec![0.0; frames.div_ceil(BLOCK) * BLOCK * 2];
    let mut next = 0;
    for block in out.chunks_exact_mut(BLOCK * 2) {
        let end = mixer.time() + BLOCK as u64;
        let take = sorted[next..].iter().take_while(|e| e.time < end).count();
        mixer.render_block(bank, &sorted[next..next + take], block);
        next += take;
    }
    out.truncate(frames * 2);
    out
}

/// [`render`] straight into a 32-bit float WAV file.
pub fn render_to_wav(
    path: &std::path::Path,
    bank: &Bank,
    settings: &MixerSettings,
    events: &[Timed],
    frames: usize,
) -> Result<(), String> {
    write_wav(path, &render(bank, settings, events, frames))
}

/// Loudest sample and RMS level of interleaved samples, for checks and reports.
pub fn peak_and_rms(samples: &[f32]) -> (f32, f32) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sum: f64 = samples.iter().map(|&s| s as f64 * s as f64).sum();
    (peak, (sum / samples.len().max(1) as f64).sqrt() as f32)
}
