//! QOA ("Quite OK Audio") files, read and written, after the public
//! specification (qoaformat.org). Integer maths only, so every decoder gives
//! the same samples.
//!
//! Layout, big-endian: the file header `qoaf` + samples per channel (u32;
//! 0 = unknown, read frames to the end). Then frames of up to 256 slices of
//! 20 samples per channel: a frame header (channels u8, rate u24, samples
//! per channel u16, frame bytes u16), per channel the predictor's state
//! (4 history values, then 4 weights, as i16), then the slices, channels
//! interleaved per slice. A slice is one u64: a 4-bit scale factor and 20
//! 3-bit residuals. Each sample is a 4-tap LMS prediction plus a dequantized
//! residual; the predictor learns from every sample.

const SLICE: usize = 20;
const SLICES_PER_FRAME: usize = 256;
const FRAME: usize = SLICE * SLICES_PER_FRAME;

const SCALE: [i32; 16] = [1, 7, 21, 45, 84, 138, 211, 304, 421, 562, 731, 928, 1157, 1419, 1715, 2048];
/// Residuals -8..8 to their 3-bit codes.
const QUANT: [u8; 17] = [7, 7, 7, 5, 5, 3, 3, 1, 0, 0, 2, 2, 4, 4, 6, 6, 6];

/// The 3-bit code back to a residual at a scale factor: +-0.75, 2.5, 4.5, 7 times it, rounded.
fn dequant(sf: usize, code: u64) -> i32 {
    let s = SCALE[sf];
    let v = match code >> 1 {
        0 => (3 * s + 2) / 4,
        1 => (5 * s + 1) / 2,
        2 => (9 * s + 1) / 2,
        _ => 7 * s,
    };
    if code & 1 == 0 {
        v
    } else {
        -v
    }
}

/// One row of the specification's dequantization table, for tests.
#[cfg(test)]
pub fn dequant_row(sf: usize) -> [i32; 8] {
    std::array::from_fn(|code| dequant(sf, code as u64))
}

#[derive(Clone, Copy, Default)]
struct Lms {
    history: [i32; 4],
    weights: [i32; 4],
}

impl Lms {
    fn predict(&self) -> i32 {
        let mut p = 0i32;
        for i in 0..4 {
            p = p.wrapping_add(self.weights[i].wrapping_mul(self.history[i]));
        }
        p >> 13
    }

    fn update(&mut self, sample: i32, residual: i32) {
        let delta = residual >> 4;
        for i in 0..4 {
            let d = if self.history[i] < 0 { -delta } else { delta };
            self.weights[i] = self.weights[i].wrapping_add(d);
        }
        self.history = [self.history[1], self.history[2], self.history[3], sample];
    }
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}

/// Decodes a QOA file into (rate, channels, interleaved samples in -1..1).
/// Only mono and stereo files are taken.
pub fn decode_qoa(bytes: &[u8]) -> Result<(u32, u8, Vec<f32>), String> {
    if bytes.len() < 8 || &bytes[0..4] != b"qoaf" {
        return Err("not a QOA file (it must start with qoaf)".into());
    }
    let total = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if total > super::resample::MAX_FRAMES * 4 {
        return Err(format!("the QOA file claims {total} samples, too long"));
    }
    let mut at = 8;
    let mut out: Vec<f32> = Vec::new();
    let mut format = None;
    let mut frames_read = 0;
    while at < bytes.len() && (total == 0 || frames_read < total) {
        if at + 8 > bytes.len() {
            return Err("the QOA file ends in the middle of a frame header".into());
        }
        let h = u64_at(bytes, at);
        let (channels, rate, samples, size) =
            ((h >> 56) as usize, (h >> 32) as u32 & 0xFF_FFFF, (h >> 16) as usize & 0xFFFF, h as usize & 0xFFFF);
        let frame_no = frames_read / FRAME;
        match format {
            None if !(1..=2).contains(&channels) => {
                return Err(format!("the QOA file has {channels} channels; lumel plays mono or stereo"))
            }
            None if !super::wav::RATES.contains(&rate) => {
                return Err(format!("the QOA sample rate {rate} Hz is outside 8000-192000 Hz"))
            }
            None => format = Some((channels, rate)),
            Some(f) if f != (channels, rate) => {
                return Err(format!("QOA frame {frame_no} changes the channels or rate"));
            }
            _ => {}
        }
        if samples == 0 || samples > FRAME {
            return Err(format!("QOA frame {frame_no} has {samples} samples (1-{FRAME})"));
        }
        let slices = samples.div_ceil(SLICE);
        let wanted = 8 + 16 * channels + 8 * slices * channels;
        if size != wanted {
            return Err(format!("QOA frame {frame_no} says {size} bytes, its samples need {wanted}"));
        }
        if at + size > bytes.len() {
            return Err(format!("the QOA file ends in the middle of frame {frame_no}"));
        }
        decode_frame(&bytes[at + 8..at + size], channels, samples, &mut out);
        at += size;
        frames_read += samples;
    }
    let Some((channels, rate)) = format else { return Err("the QOA file has no frames".into()) };
    if total != 0 && frames_read < total {
        return Err(format!("the QOA file ends after {frames_read} of its {total} samples"));
    }
    out.truncate(if total == 0 { frames_read } else { total } * channels);
    Ok((rate, channels as u8, out))
}

fn decode_frame(body: &[u8], channels: usize, samples: usize, out: &mut Vec<f32>) {
    let mut lms = [Lms::default(); 2];
    for (c, l) in lms.iter_mut().enumerate().take(channels) {
        let (mut h, mut w) = (u64_at(body, c * 16), u64_at(body, c * 16 + 8));
        for i in 0..4 {
            l.history[i] = (h >> 48) as i16 as i32;
            l.weights[i] = (w >> 48) as i16 as i32;
            h <<= 16;
            w <<= 16;
        }
    }
    let start = out.len();
    out.resize(start + samples * channels, 0.0);
    let mut at = 16 * channels;
    for first in (0..samples).step_by(SLICE) {
        for (c, l) in lms.iter_mut().enumerate().take(channels) {
            let mut slice = u64_at(body, at);
            at += 8;
            let sf = (slice >> 60) as usize;
            for i in first..(first + SLICE).min(samples) {
                let r = dequant(sf, (slice >> 57) & 7);
                let s = (l.predict() + r).clamp(-32768, 32767);
                l.update(s, r);
                out[start + i * channels + c] = s as f32 / 32768.0;
                slice <<= 3;
            }
        }
    }
}

/// Encodes 16-bit samples (interleaved, 1 or 2 channels) as a QOA file.
/// For each slice it tries all 16 scale factors and keeps the closest.
pub fn encode_qoa(samples: &[i16], channels: u8, rate: u32) -> Vec<u8> {
    let ch = channels as usize;
    let total = samples.len() / ch;
    let mut b = b"qoaf".to_vec();
    b.extend_from_slice(&(total as u32).to_be_bytes());
    // The predictor starts having heard nothing, weights favouring the last sample.
    let mut lms = [Lms { history: [0; 4], weights: [0, 0, -(1 << 13), 1 << 14] }; 2];
    for first in (0..total.max(1)).step_by(FRAME) {
        let n = (total - first).min(FRAME);
        if n == 0 {
            break;
        }
        let slices = n.div_ceil(SLICE);
        let size = 8 + 16 * ch + 8 * slices * ch;
        let h = ((ch as u64) << 56) | ((rate as u64 & 0xFF_FFFF) << 32) | ((n as u64) << 16) | size as u64;
        b.extend_from_slice(&h.to_be_bytes());
        for l in lms.iter().take(ch) {
            let pack = |v: &[i32; 4]| v.iter().fold(0u64, |a, &x| (a << 16) | (x as i16 as u16) as u64);
            b.extend_from_slice(&pack(&l.history).to_be_bytes());
            b.extend_from_slice(&pack(&l.weights).to_be_bytes());
        }
        for s0 in (first..first + n).step_by(SLICE) {
            let end = (s0 + SLICE).min(first + n);
            for (c, l) in lms.iter_mut().enumerate().take(ch) {
                let (slice, state) = best_slice(l, (s0..end).map(|i| samples[i * ch + c] as i32));
                *l = state;
                b.extend_from_slice(&slice.to_be_bytes());
            }
        }
    }
    b
}

fn best_slice(start: &Lms, input: impl Iterator<Item = i32> + Clone) -> (u64, Lms) {
    let mut best = (u64::MAX, 0u64, *start);
    for (sf, &scale) in SCALE.iter().enumerate() {
        let mut l = *start;
        let mut slice = sf as u64;
        let mut error = 0u64;
        let mut count = 0;
        for s in input.clone() {
            let p = l.predict();
            let residual = s - p;
            // Divide by the scale factor, rounding away from zero, then clamp to -8..8.
            let q = (residual as f64 / scale as f64).round().clamp(-8.0, 8.0) as i32;
            let code = QUANT[(q + 8) as usize] as u64;
            let r = dequant(sf, code);
            let rec = (p + r).clamp(-32768, 32767);
            let e = (s - rec) as i64;
            error = error.saturating_add((e * e) as u64);
            l.update(rec, r);
            slice = (slice << 3) | code;
            count += 1;
        }
        // Keep the weights small enough to store as i16 at the next frame.
        let w = l.weights.iter().map(|&w| (w as i64) * (w as i64)).sum::<i64>() >> 18;
        if w > 0x8ff {
            error = error.saturating_add(((w - 0x8ff) * (w - 0x8ff)) as u64);
        }
        if error < best.0 {
            best = (error, slice << (3 * (SLICE - count)), l);
        }
    }
    (best.1, best.2)
}
