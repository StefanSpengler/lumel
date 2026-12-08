//! Each sound file decoded once per run: `check` (scene and UI files), a
//! recording's fingerprint check and the game's sound all ask for the same
//! files at start-up, and decoding and resampling is the slow part. Decoded
//! sounds are kept by the hash of their file's bytes, so a changed file is
//! never served stale, and shared ([`Sound`] samples are reference
//! counted). The newest sounds are kept up to [`BUDGET`] samples.

use super::{load, Sound};
use std::sync::Mutex;

/// Samples kept at most (256 MB of f32), oldest use dropped first.
pub const BUDGET: usize = 64 << 20;

/// (FNV-1a of the bytes, their length, the sound), oldest use first.
static DECODED: Mutex<Vec<(u64, usize, Sound)>> = Mutex::new(Vec::new());

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// [`load`], but a file with the same bytes as one loaded before gives that
/// sound again (the same samples) without decoding it.
pub fn load_shared(bytes: &[u8]) -> Result<Sound, String> {
    let key = (fnv1a(bytes), bytes.len());
    let mut kept = DECODED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = kept.iter().position(|(h, n, _)| (*h, *n) == key) {
        let entry = kept.remove(i);
        let sound = entry.2.clone();
        kept.push(entry);
        return Ok(sound);
    }
    drop(kept); // decode without holding the lock
    let sound = load(bytes)?;
    let mut kept = DECODED.lock().unwrap_or_else(|e| e.into_inner());
    kept.push((key.0, key.1, sound.clone()));
    let mut total: usize = kept.iter().map(|(_, _, s)| s.samples.len()).sum();
    while total > BUDGET && kept.len() > 1 {
        total -= kept.remove(0).2.samples.len();
    }
    Ok(sound)
}
