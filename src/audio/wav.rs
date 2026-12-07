//! WAV files: reading 8, 16 and 24-bit PCM and 32-bit float, mono or stereo,
//! at any rate from 8 to 192 kHz (also in the "extensible" header), and
//! writing 32-bit float stereo. Damaged files give an error naming what is
//! wrong, never a panic. A data chunk that claims more than the file holds
//! (a cut-off file, or a streaming writer's 0xFFFFFFFF) plays what is there.

/// Lowest and highest sample rate a file may have.
pub const RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// Decodes a WAV file into (rate, channels, interleaved samples in -1..1).
pub fn decode_wav(bytes: &[u8]) -> Result<(u32, u8, Vec<f32>), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file (it must start with RIFF....WAVE)".into());
    }
    let mut at = 12;
    let mut format: Option<(u16, u16, u32, u16, u16)> = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(bytes, at + 4) as usize;
        let body = at + 8;
        if id == b"data" {
            // A cut-off file or a streaming writer's size (0xFFFFFFFF): take what is there.
            let end = body.saturating_add(size).min(bytes.len());
            let (tag, channels, rate, align, bits) = format.ok_or("the WAV file has data before its 'fmt ' chunk")?;
            return samples(&bytes[body..end], tag, channels, rate, align, bits);
        }
        let Some(end) = body.checked_add(size).filter(|&e| e <= bytes.len()) else {
            let name = String::from_utf8_lossy(id);
            return Err(format!("the WAV file ends in the middle of its '{name}' chunk"));
        };
        if id == b"fmt " {
            format = Some(read_format(&bytes[body..end])?);
        }
        at = end + (size & 1); // chunks are padded to an even length
    }
    Err(if format.is_some() { "the WAV file has no 'data' chunk" } else { "the WAV file has no 'fmt ' chunk" }.into())
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The fmt chunk: (1 = PCM or 3 = float, channels, rate, block align, bits).
fn read_format(f: &[u8]) -> Result<(u16, u16, u32, u16, u16), String> {
    if f.len() < 16 {
        return Err(format!("the WAV 'fmt ' chunk has {} bytes, it needs at least 16", f.len()));
    }
    let mut tag = u16_at(f, 0);
    if tag == 0xFFFE {
        // Extensible: the real format is the first two bytes of the sub-format id.
        if f.len() < 40 {
            return Err("the WAV extensible header is cut short".into());
        }
        tag = u16_at(f, 24);
    }
    let (channels, rate, align, bits) = (u16_at(f, 2), u32_at(f, 4), u16_at(f, 12), u16_at(f, 14));
    match (tag, bits) {
        (1, 8 | 16 | 24) | (3, 32) => {}
        (1 | 3, _) => {
            return Err(format!(
                "{bits}-bit {} WAV is not supported (use 8, 16 or 24-bit PCM or 32-bit float)",
                if tag == 1 { "PCM" } else { "float" }
            ))
        }
        _ => return Err(format!("WAV format {tag} is not supported (use PCM or 32-bit float)")),
    }
    if !(1..=2).contains(&channels) {
        return Err(format!("the WAV file has {channels} channels; lumel plays mono or stereo"));
    }
    if !RATES.contains(&rate) {
        return Err(format!("the WAV sample rate {rate} Hz is outside 8000-192000 Hz"));
    }
    if align != channels * bits / 8 {
        return Err(format!(
            "the WAV block align is {align}, but {channels} channels of {bits} bits need {}",
            channels * bits / 8
        ));
    }
    Ok((tag, channels, rate, align, bits))
}

fn samples(
    data: &[u8],
    tag: u16,
    channels: u16,
    rate: u32,
    align: u16,
    bits: u16,
) -> Result<(u32, u8, Vec<f32>), String> {
    // A last partial frame (a cut-off file) is dropped, as players do.
    let data = &data[..data.len() - data.len() % align as usize];
    let out: Vec<f32> = match (tag, bits) {
        (1, 8) => data.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
        (1, 16) => data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
        (1, 24) => data
            .chunks_exact(3)
            .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
            .collect(),
        _ => data
            .chunks_exact(4)
            .map(|c| {
                let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                if v.is_finite() {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect(),
    };
    Ok((rate, channels as u8, out))
}

/// Encodes stereo interleaved samples as a 48 kHz 32-bit float WAV file.
pub fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(58 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(50 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&18u32.to_le_bytes());
    let rate = super::RATE;
    for v in [3u16, 2] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 8).to_le_bytes());
    for v in [8u16, 32, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    // Non-PCM formats carry a 'fact' chunk with the frame count.
    b.extend_from_slice(b"fact");
    b.extend_from_slice(&4u32.to_le_bytes());
    b.extend_from_slice(&(samples.len() as u32 / 2).to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// [`encode_wav`] into a file.
pub fn write_wav(path: &std::path::Path, samples: &[f32]) -> Result<(), String> {
    std::fs::write(path, encode_wav(samples)).map_err(|e| format!("can't write {}: {e}", path.display()))
}

/// Test helper: a PCM or float WAV file of any kind.
#[cfg(test)]
pub fn encode_any(tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let align = channels * bits / 8;
    let mut b = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
    for v in [tag, channels] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * align as u32).to_le_bytes());
    for v in [align, bits] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(data);
    let riff = (b.len() - 8) as u32;
    b[4..8].copy_from_slice(&riff.to_le_bytes());
    b
}
