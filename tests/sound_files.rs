//! The example sounds in scenes/sounds/ (used by scenes/sound.scene and
//! sound.ui) are made by this test, from plain arithmetic (triangle and
//! square waves, no maths library), so they come out the same bytes on any
//! PC: the test fails if the files differ from what it makes, and
//! `UPDATE_PICTURES=1` writes them again. They cover the file kinds the
//! engine reads: 16-bit WAV at 22.05 kHz, 8-bit WAV, float WAV and QOA at
//! 24 kHz (each resampled at load).

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/scenes/sounds");

/// A triangle wave, -1 to 1, at `hz` for sample `i` of `rate`.
fn triangle(hz: f64, i: usize, rate: u32) -> f64 {
    let phase = (hz * i as f64 / rate as f64).fract();
    4.0 * (phase - 0.5).abs() - 1.0
}

/// A WAV file: PCM (`bits` 8 or 16) or float (32), mono.
fn wav(samples: &[f64], rate: u32, bits: u16) -> Vec<u8> {
    let data: Vec<u8> = match bits {
        8 => samples.iter().map(|s| (128.0 + s.clamp(-1.0, 1.0) * 127.0).round() as u8).collect(),
        16 => samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect(),
        _ => samples.iter().flat_map(|s| (*s as f32).to_le_bytes()).collect(),
    };
    let tag: u16 = if bits == 32 { 3 } else { 1 };
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&tag.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * bits as u32 / 8).to_le_bytes());
    b.extend_from_slice(&(bits / 8).to_le_bytes());
    b.extend_from_slice(&bits.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

/// A short rise and fall over `n` samples (no clicks at either end).
fn envelope(i: usize, n: usize, attack: usize) -> f64 {
    let up = (i as f64 / attack as f64).min(1.0);
    let down = 1.0 - i as f64 / n as f64;
    up * down * down
}

/// Every file: its name and bytes.
fn files() -> Vec<(&'static str, Vec<u8>)> {
    // A coin's chime: two notes a fifth apart, 0.3 s.
    let rate = 22_050;
    let n = rate as usize * 3 / 10;
    let chime: Vec<f64> = (0..n)
        .map(|i| {
            let hz = if i < n / 3 { 1318.5 } else { 1975.5 };
            0.5 * triangle(hz, i, rate) * envelope(i, n, 40)
        })
        .collect();
    // An engine's hum: a low buzz that loops without a seam (whole cycles in 0.5 s).
    let rate = 24_000;
    let n = rate as usize / 2;
    let hum: Vec<f64> = (0..n)
        .map(|i| {
            let square = if (i * 110 / (rate as usize / 2)) % 2 == 0 { 1.0 } else { -1.0 };
            0.35 * triangle(55.0, i, rate) + 0.08 * square
        })
        .collect();
    // A menu click and a softer tick for focus moves.
    let click: Vec<f64> = (0..600).map(|i| 0.6 * triangle(2000.0, i, 22_050) * envelope(i, 600, 10)).collect();
    let tick: Vec<f64> = (0..800).map(|i| 0.4 * triangle(3000.0, i, 22_050) * envelope(i, 800, 8)).collect();
    // Music: a four-bar arpeggio, 4 s, that loops.
    let rate = 24_000;
    let notes = [261.63, 329.63, 392.0, 523.25, 220.0, 261.63, 329.63, 440.0];
    let step = rate as usize / 4;
    let song: Vec<i16> = (0..rate as usize * 4)
        .map(|i| {
            let (note, at) = (notes[(i / step) % notes.len()], i % step);
            let bass = 0.15 * triangle(notes[(i / (step * 4)) % 2 * 4] / 2.0, i, rate);
            let v = 0.3 * triangle(note, i, rate) * envelope(at, step, 60) + bass;
            (v * 32767.0).round() as i16
        })
        .collect();
    vec![
        ("chime.wav", wav(&chime, 22_050, 16)),
        ("hum.wav", wav(&hum, 24_000, 32)),
        ("click.wav", wav(&click, 22_050, 16)),
        ("tick.wav", wav(&tick, 22_050, 8)),
        ("song.qoa", lumel::audio::encode_qoa(&song, 1, rate)),
    ]
}

#[test]
fn the_example_sounds_are_what_the_generator_makes() {
    let update = std::env::var_os("UPDATE_PICTURES").is_some();
    if update {
        std::fs::create_dir_all(DIR).unwrap();
    }
    for (name, bytes) in files() {
        let path = format!("{DIR}/{name}");
        if update {
            std::fs::write(&path, &bytes).unwrap();
        }
        let on_disk = std::fs::read(&path).unwrap_or_default();
        assert!(on_disk == bytes, "{path} differs from the generator; run with UPDATE_PICTURES=1 to write it");
        let sound = lumel::audio::load(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(sound.frames() > 1000, "{name}");
    }
}
