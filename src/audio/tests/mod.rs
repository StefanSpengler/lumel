//! Sound tests: files read and written exactly (`files`) and damaged files
//! never panic (`broken`). Every sound is made in code.

mod broken;
mod files;

use super::*;

/// A mono sine at 48 kHz.
pub fn tone(hz: f64, frames: usize, amplitude: f64) -> Sound {
    let samples = (0..frames)
        .map(|i| (amplitude * maths::sin(std::f64::consts::TAU * hz * i as f64 / RATE as f64)) as f32)
        .collect();
    Sound { channels: 1, samples }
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
