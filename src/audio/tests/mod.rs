//! Sound tests: files read and written exactly (`files`), damaged files
//! never panic (`broken`), the mixer's behaviours one at a time and its
//! pinned output (`mixing`), and the device side matching the offline
//! render block for block (`device`). Every sound is made in code.

mod broken;
mod cues;
mod device;
mod files;
mod live;
mod mixing;
mod overload;
mod pacing;

use super::*;

/// A mono sine at 48 kHz.
pub fn tone(hz: f64, frames: usize, amplitude: f64) -> Sound {
    let samples: Vec<f32> = (0..frames)
        .map(|i| (amplitude * maths::sin(std::f64::consts::TAU * hz * i as f64 / RATE as f64)) as f32)
        .collect();
    Sound { channels: 1, samples: samples.into() }
}

/// A mono sound holding one value.
pub fn level(value: f32, frames: usize) -> Sound {
    Sound { channels: 1, samples: vec![value; frames].into() }
}

/// 64-bit FNV-1a over the samples' bits.
pub fn hash(samples: &[f32]) -> u64 {
    samples
        .iter()
        .flat_map(|s| s.to_bits().to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// A deterministic random number generator (xorshift), as in the PNG tests.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}
