//! Bringing a sound to 48 kHz, once, at load.
//!
//! The filter is a Blackman-windowed sinc with 16 zero crossings on each
//! side, cut off at 95% of the lower of the two Nyquist rates (so going down
//! from 96 kHz removes what 48 kHz can't hold, instead of folding it back as
//! noise). Why this one: it is the textbook band-limited interpolator, its
//! stop band is about -74 dB (Blackman's side lobes), it needs no tuning per
//! rate, and it is plain arithmetic. The kernel is tabled at 256 points per
//! input sample and read with linear interpolation; each output divides by
//! the sum of the weights it used, so silence and steady levels pass exactly.
//! Positions step in exact integers (output n reads input `n * from / 48000`),
//! so nothing drifts over long files. The table uses `maths::sin`, never the
//! platform's maths library: the same file gives the same bits on any PC.
//! A file already at 48 kHz is copied untouched.

use super::maths;
use super::RATE;

const ZERO_CROSSINGS: f64 = 16.0;
const POINTS: usize = 256; // table points per input sample
/// The longest sound, after resampling: 30 minutes.
pub const MAX_FRAMES: usize = RATE as usize * 60 * 30;

/// Interleaved samples at `from` Hz -> interleaved samples at 48 kHz.
pub fn resample(samples: &[f32], channels: u8, from: u32) -> Result<Vec<f32>, String> {
    let ch = channels as usize;
    let frames = samples.len() / ch;
    let out_frames = (frames as u64 * RATE as u64).div_ceil(from as u64);
    if out_frames > MAX_FRAMES as u64 {
        return Err(format!(
            "the sound lasts {} s; at most {} s is supported",
            out_frames / RATE as u64,
            MAX_FRAMES / RATE as usize
        ));
    }
    if from == RATE {
        return Ok(samples[..frames * ch].to_vec());
    }
    let cutoff = 0.95 * (RATE.min(from) as f64 / from as f64); // in input Nyquists
    let half_width = ZERO_CROSSINGS / cutoff; // in input samples
    let table = kernel(cutoff, half_width);
    let reach = half_width.ceil() as i64;
    let mut out = Vec::with_capacity(out_frames as usize * ch);
    let step = POINTS as f64;
    for n in 0..out_frames {
        let whole = (n * from as u64 / RATE as u64) as i64;
        let part = (n * from as u64 % RATE as u64) as f64 / RATE as f64;
        let mut acc = [0.0f64; 2];
        let mut weight = 0.0f64;
        for i in whole - reach + 1..=whole + reach {
            let t = ((i - whole) as f64 - part).abs() * step;
            let k = t as usize;
            if k + 1 >= table.len() {
                continue;
            }
            let w = table[k] + (table[k + 1] - table[k]) * (t - k as f64);
            weight += w;
            if (0..frames as i64).contains(&i) {
                for c in 0..ch {
                    acc[c] += w * samples[i as usize * ch + c] as f64;
                }
            }
        }
        for a in acc.iter().take(ch) {
            out.push(if weight != 0.0 { (a / weight) as f32 } else { 0.0 });
        }
    }
    Ok(out)
}

/// The windowed sinc at 0, 1/POINTS, 2/POINTS ... half_width input samples.
fn kernel(cutoff: f64, half_width: f64) -> Vec<f64> {
    let n = (half_width * POINTS as f64).ceil() as usize + 2;
    (0..n)
        .map(|j| {
            let t = j as f64 / POINTS as f64;
            if t >= half_width {
                return 0.0;
            }
            let x = std::f64::consts::PI * cutoff * t;
            let sinc = if j == 0 { 1.0 } else { maths::sin(x) / x };
            let w = std::f64::consts::PI * t / half_width; // 0..pi
            let blackman = 0.42 + 0.5 * maths::cos(w) + 0.08 * maths::cos(2.0 * w);
            cutoff * sinc * blackman
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (0.5 * maths::sin(std::f64::consts::TAU * hz * i as f64 / rate as f64)) as f32).collect()
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_level() {
        for from in [8_000, 22_050, 44_100, 96_000] {
            let out = resample(&tone(from, 1000.0, from as usize / 2), 1, from).unwrap();
            assert_eq!(out.len(), 24_000, "{from}");
            let ideal = tone(RATE, 1000.0, 24_000);
            // Away from the ends (where the filter runs off the sound), within -60 dB of the ideal.
            let worst = (2000..22_000).map(|i| (out[i] - ideal[i]).abs()).fold(0.0, f32::max);
            assert!(worst < 0.0005, "{from} Hz: {worst}");
        }
    }

    #[test]
    fn steady_levels_pass_exactly_and_48k_is_copied() {
        let out = resample(&[0.25; 2 * 4410], 2, 44_100).unwrap();
        assert!(out[100..9000].iter().all(|&s| (s - 0.25).abs() < 1e-6));
        let same = tone(RATE, 440.0, 1000);
        assert_eq!(resample(&same, 1, RATE).unwrap(), same);
    }

    #[test]
    fn going_down_removes_what_48k_cannot_hold() {
        // 30 kHz at 96 kHz would fold back to 18 kHz; it must come out below -60 dB.
        let out = resample(&tone(96_000, 30_000.0, 48_000), 1, 96_000).unwrap();
        let peak = out[1000..23_000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 0.0005, "{peak}");
    }

    #[test]
    fn too_long_is_an_error() {
        let err = resample(&[0.0; 8_000 * 60 * 31], 1, 8_000).unwrap_err();
        assert!(err.contains("at most 1800 s"), "{err}");
    }
}
