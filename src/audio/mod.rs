//! Sound: loading sound files, mixing them, and playing the mix.
//!
//! Everything runs at one rate, [`RATE`] (48 kHz), in stereo float. Audio
//! time is game time: one 60 Hz step is [`STEP`] (800) sample frames, and an
//! event at step `s` happens at frame `s * 800 + offset`. The mix is a pure
//! function of the loaded sounds and the list of timed events
//! ([`render`]), so the same events always give the same bits, and the live
//! device ([`Output`], Windows) plays exactly the blocks [`render`] makes.
//!
//! - `wav`, `qoa`: reading sound files (and writing WAV and QOA)
//! - `shared`: each sound file decoded once per run, shared by its bytes
//! - `resample`: every sound is brought to 48 kHz once, at load
//! - `maths`: sine without the platform's maths library, so results match on any PC
//! - `cues`: the `sound NAME FILE...` line level and UI files share
//! - `event`: what the game says to the mixer ([`Event`], [`Timed`]), cues and the [`Bank`]
//! - `spatial`: distance falloff and stereo pan from the listener
//! - `mixer`: voices, buses, stealing; one block at a time
//! - `voice`: one playing voice (position, gains, fade) and the master limiter
//! - `pump`: the device side: events in, blocks out, in any chunk size
//! - `queue`: the fixed-size one-way queue from the game thread
//! - `output`: the live device thread (WASAPI) or a silent device

mod cues;
mod event;
mod maths;
mod mixer;
mod pump;
mod qoa;
mod queue;
mod resample;
mod shared;
mod spatial;
mod voice;
mod wav;

#[cfg(windows)]
mod output;
#[cfg(test)]
mod tests;

pub use cues::{is_sound_file, read_cue, CueBad, CueLine, HELP as CUE_HELP};
pub use event::{Bank, Bus, Cue, CueId, Distance, Event, Listener, Play, SoundId, Source, Timed, VoiceId};
pub use mixer::{Mixer, MixerSettings, MixerStats, VoiceInfo};
#[cfg(windows)]
pub use output::{Output, OutputSettings, OutputStats};
pub use pump::Pump;
pub use qoa::{decode_qoa, encode_qoa};
pub use queue::{Queue, Sender};
pub use resample::resample;
pub use shared::load_shared;
pub use wav::{decode_wav, encode_wav, write_wav};

/// The one sample rate of the mixer and of every loaded sound.
pub const RATE: u32 = 48_000;
/// Sample frames per 60 Hz game step: audio time is game time.
pub const STEP: u64 = 800;
/// Sample frames the mixer makes at once: one game step.
pub const BLOCK: usize = 800;

/// A sound ready to play: 48 kHz, one or two channels, samples interleaved
/// (left, right) in -1..1. The samples are shared: copying a sound (or a
/// bank of them) copies no samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub channels: u8,
    pub samples: std::sync::Arc<[f32]>,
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
    Ok(Sound { channels, samples: resample(&samples, channels, rate)?.into() })
}

/// Renders a whole event list offline: `frames` sample frames of stereo,
/// interleaved. Events apply in time order, ties in list order. This is the
/// reference the live device matches block for block.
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
