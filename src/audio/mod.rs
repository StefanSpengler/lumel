//! Sound: loading sound files.
//!
//! Everything runs at one rate, [`RATE`] (48 kHz).
//!
//! - `wav`, `qoa`: reading sound files (and writing WAV and QOA)
//! - `resample`: every sound is brought to 48 kHz once, at load
//! - `maths`: sine without the platform's maths library, so results match on any PC

mod maths;
mod qoa;
mod resample;
mod wav;

#[cfg(test)]
mod tests;

pub use qoa::{decode_qoa, encode_qoa};
pub use resample::resample;
pub use wav::{decode_wav, encode_wav, write_wav};

/// The one sample rate of the mixer and of every loaded sound.
pub const RATE: u32 = 48_000;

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

/// Loudest sample and RMS level of interleaved samples, for checks and reports.
pub fn peak_and_rms(samples: &[f32]) -> (f32, f32) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sum: f64 = samples.iter().map(|&s| s as f64 * s as f64).sum();
    (peak, (sum / samples.len().max(1) as f64).sqrt() as f32)
}
