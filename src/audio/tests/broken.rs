//! Damaged and hostile sound files: each gives an error that says what is
//! wrong, and randomly damaged files never make a reader panic.

use super::*;
use crate::audio::wav::encode_any;

#[test]
fn broken_wav_files_give_clear_errors() {
    let good = encode_any(1, 2, 44_100, 16, &[1, 2, 3, 4, 5, 6, 7, 8]);
    // A chunk before the data running past the end (a too-long data chunk is fine: files.rs).
    let mut long_list = good.clone();
    long_list[36..44].copy_from_slice(b"LIST\x64\0\0\0");
    let mut no_data = good.clone();
    no_data[36..40].copy_from_slice(b"junk");
    let mut bad_align = good.clone();
    bad_align[32] = 3;
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"OggS".to_vec(), "not a WAV file"),
        (good[..11].to_vec(), "not a WAV file"),
        (good[..30].to_vec(), "ends in the middle of its 'fmt ' chunk"),
        (long_list, "ends in the middle of its 'LIST' chunk"),
        (no_data, "no 'data' chunk"),
        (good[..12].to_vec(), "no 'fmt ' chunk"),
        (b"RIFF\0\0\0\0WAVEdata\0\0\0\0".to_vec(), "data before its 'fmt ' chunk"),
        (encode_any(1, 6, 48_000, 16, &[]), "6 channels; lumel plays mono or stereo"),
        (encode_any(1, 0, 48_000, 16, &[]), "0 channels"),
        (encode_any(1, 1, 4_000, 16, &[]), "4000 Hz is outside"),
        (encode_any(1, 1, 400_000, 16, &[]), "400000 Hz is outside"),
        (encode_any(1, 1, 48_000, 12, &[]), "12-bit PCM WAV is not supported"),
        (encode_any(3, 1, 48_000, 64, &[]), "64-bit float WAV is not supported"),
        (encode_any(2, 1, 48_000, 4, &[]), "WAV format 2 is not supported"),
        (bad_align, "block align is 3"),
        (b"RIFF\0\0\0\0WAVEfmt \x04\0\0\0abcd".to_vec(), "has 4 bytes, it needs at least 16"),
    ];
    for (bytes, wanted) in cases {
        let err = decode_wav(&bytes).unwrap_err();
        assert!(err.contains(wanted), "{wanted}: {err}");
    }
    // A last partial frame is dropped, not an error.
    assert_eq!(decode_wav(&encode_any(1, 2, 8000, 16, &[0, 0, 0, 0, 0])).unwrap().2.len(), 2);
}

#[test]
fn broken_qoa_files_give_clear_errors() {
    let good = encode_qoa(&[100; 2 * 30], 2, 32_000);
    let set = |at: usize, v: u8| {
        let mut b = good.clone();
        b[at] = v;
        b
    };
    let mut rate_1 = good.clone();
    rate_1[9..12].copy_from_slice(&[0, 0, 1]);
    let mut two_frames = encode_qoa(&[7; 6000], 1, 32_000);
    two_frames[8 + 8 + 16 + 8 * 256 + 2] = 0x7e; // the second frame says another rate
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"qoa".to_vec(), "not a QOA file"),
        (b"qoaf\0\0\0\0".to_vec(), "has no frames"),
        (b"qoaf\xff\xff\xff\xff".to_vec(), "too long"),
        (good[..12].to_vec(), "middle of a frame header"),
        (good[..good.len() - 1].to_vec(), "ends in the middle of frame 0"),
        (set(8, 3), "3 channels"),
        (set(8, 0), "0 channels"),
        (rate_1, "1 Hz is outside"),
        (set(15, 0), "says 0 bytes"),
        (set(12, 0x7f), "has 32542 samples"),
        (set(7, 200), "ends after 30 of its 200 samples"),
        (two_frames, "frame 1 changes the channels or rate"),
    ];
    for (bytes, wanted) in cases {
        let err = decode_qoa(&bytes).unwrap_err();
        assert!(err.contains(wanted), "{wanted}: {err}");
    }
}

#[test]
fn mutated_files_never_panic() {
    let t = tone(700.0, 6000, 0.6);
    let ints: Vec<i16> = t.samples.iter().map(|&s| (s * 30000.0) as i16).collect();
    let qoa = [encode_qoa(&ints, 1, 44_100), encode_qoa(&ints[..5000], 2, 22_050)];
    let mut d16 = Vec::new();
    for v in &ints[..600] {
        d16.extend_from_slice(&v.to_le_bytes());
    }
    let wavs = [
        encode_any(1, 2, 44_100, 16, &d16),
        encode_any(1, 1, 8000, 8, &d16),
        encode_any(1, 1, 96_000, 24, &d16[..999]),
        encode_any(3, 2, 48_000, 32, &d16),
    ];
    let mut random = Random(0x0bad_5eed_1234_5678);
    let mut tries = 0;
    let mut check = |bytes: &[u8]| {
        // Errors are fine; a panic fails the test.
        let _ = load(bytes);
        tries += 1;
    };
    for file in qoa.iter().chain(&wavs) {
        for _ in 0..400 {
            let mut bytes = file.clone();
            for _ in 0..1 + random.next(4) {
                // Mostly the headers, where the numbers that size things live.
                let i = if random.next(2) == 0 { random.next(48.min(bytes.len())) } else { random.next(bytes.len()) };
                bytes[i] = random.next(256) as u8;
            }
            bytes.truncate(bytes.len() - random.next(3) * random.next(bytes.len() / 2));
            check(&bytes);
        }
    }
    for _ in 0..500 {
        // Random headers on random bodies.
        let mut bytes: Vec<u8> = (0..random.next(200)).map(|_| random.next(256) as u8).collect();
        let magic: &[u8] = if random.next(2) == 0 { b"qoaf" } else { b"RIFF\x40\0\0\0WAVEfmt " };
        bytes.splice(0..0, magic.iter().copied());
        check(&bytes);
    }
    assert_eq!(tries, 6 * 400 + 500);
}
