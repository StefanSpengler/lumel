//! Reading and writing sound files: every WAV kind gives exact values, a
//! written WAV reads back bit for bit, QOA follows the specification's
//! tables and round-trips closely, and `load` brings both to 48 kHz.

use super::*;
use crate::audio::wav::encode_any;

#[test]
fn every_wav_kind_reads_exact_values() {
    let pcm8 = encode_any(1, 1, 8000, 8, &[0, 128, 255, 64]);
    assert_eq!(decode_wav(&pcm8).unwrap(), (8000, 1, vec![-1.0, 0.0, 127.0 / 128.0, -0.5]));
    let mut d16 = Vec::new();
    for v in [i16::MIN, -1, 0, 16384, i16::MAX, 1] {
        d16.extend_from_slice(&v.to_le_bytes());
    }
    let (rate, ch, s) = decode_wav(&encode_any(1, 2, 44_100, 16, &d16)).unwrap();
    assert_eq!((rate, ch), (44_100, 2));
    assert_eq!(s, [-1.0, -1.0 / 32768.0, 0.0, 0.5, 32767.0 / 32768.0, 1.0 / 32768.0]);
    let d24 = [0x00, 0x00, 0x80, 0xff, 0xff, 0x7f, 0x00, 0x00, 0x40];
    assert_eq!(decode_wav(&encode_any(1, 1, 96_000, 24, &d24)).unwrap().2, [-1.0, 8_388_607.0 / 8_388_608.0, 0.5]);
    let mut df = Vec::new();
    for v in [0.25f32, -2.0, f32::NAN, 1.0] {
        df.extend_from_slice(&v.to_le_bytes());
    }
    // Out of range is clamped, not-a-number is silence.
    assert_eq!(decode_wav(&encode_any(3, 2, 48_000, 32, &df)).unwrap().2, [0.25, -1.0, 0.0, 1.0]);
}

#[test]
fn extensible_headers_and_extra_chunks_are_read() {
    let mut f = encode_any(1, 1, 22_050, 16, &[0, 64]);
    // Turn the 16-byte fmt into a 40-byte extensible one, with a LIST chunk (odd size, padded) before it.
    let mut ext = f[20..36].to_vec();
    ext[0..2].copy_from_slice(&0xFFFEu16.to_le_bytes());
    ext.extend_from_slice(&[
        22, 0, 16, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    let mut file = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x28\0\0\0".to_vec();
    file.extend_from_slice(&ext);
    file.extend_from_slice(&f.split_off(36));
    assert_eq!(decode_wav(&file).unwrap(), (22_050, 1, vec![0.5]));
}

#[test]
fn a_data_size_past_the_end_takes_what_is_there() {
    // Cut-off files and streaming writers (size 0xFFFFFFFF): the whole frames present are read.
    let mut f = encode_any(1, 2, 8000, 16, &[0, 64, 0, 192, 0, 32, 0, 0, 7]);
    for size in [100u32, u32::MAX] {
        f[40..44].copy_from_slice(&size.to_le_bytes());
        assert_eq!(decode_wav(&f).unwrap(), (8000, 2, vec![0.5, -0.5, 0.25, 0.0]), "{size}");
    }
}

#[test]
fn a_written_wav_reads_back_bit_for_bit() {
    let samples: Vec<f32> = (0..1000).map(|i| ((i as f32) * 0.37).sin() * 0.9).collect();
    let bytes = encode_wav(&samples);
    assert_eq!(decode_wav(&bytes).unwrap(), (48_000, 2, samples));
}

#[test]
fn qoa_tables_are_the_specifications() {
    use crate::audio::qoa::dequant_row;
    assert_eq!(dequant_row(0), [1, -1, 3, -3, 5, -5, 7, -7]);
    assert_eq!(dequant_row(1), [5, -5, 18, -18, 32, -32, 49, -49]);
    assert_eq!(dequant_row(15), [1536, -1536, 5120, -5120, 9216, -9216, 14336, -14336]);
}

fn pcm(sound: &Sound) -> Vec<i16> {
    sound.samples.iter().map(|&s| (s * 32767.0).round() as i16).collect()
}

#[test]
fn qoa_round_trips_closely() {
    // Stereo, three frames, the last one short (12000 = 5120 + 5120 + 1760 samples).
    let left = tone(440.0, 12_000, 0.5);
    let right = tone(1250.0, 12_000, 0.3);
    let mut both = Vec::new();
    for i in 0..12_000 {
        both.extend([left.samples[i], right.samples[i]]);
    }
    let input = pcm(&Sound { channels: 2, samples: both.into() });
    let file = encode_qoa(&input, 2, 44_100);
    assert_eq!(file.len(), 8 + 3 * (8 + 32) + 8 * 2 * (256 + 256 + 88));
    let (rate, ch, out) = decode_qoa(&file).unwrap();
    assert_eq!((rate, ch, out.len()), (44_100, 2, 24_000));
    let worst = input.iter().zip(&out).map(|(&a, &b)| (a as f32 / 32768.0 - b).abs()).fold(0.0, f32::max);
    let (_, noise) = peak_and_rms(&input.iter().zip(&out).map(|(&a, &b)| a as f32 / 32768.0 - b).collect::<Vec<_>>());
    assert!(worst < 0.01 && noise < 0.001, "worst {worst}, noise {noise}");
    // The same input encodes to the same bytes, and decodes the same.
    assert_eq!(encode_qoa(&input, 2, 44_100), file);
    // Samples 0 in the header ("streaming"): the frames tell how many.
    let mut streaming = file.clone();
    streaming[4..8].fill(0);
    assert_eq!(decode_qoa(&streaming).unwrap().2, out);
}

#[test]
fn load_reads_both_kinds_at_48k() {
    let t = tone(1000.0, 4800, 0.5);
    let qoa = encode_qoa(&pcm(&t), 1, 48_000);
    let sound = load(&qoa).unwrap();
    assert_eq!((sound.channels, sound.frames()), (1, 4800));
    let wav = encode_any(1, 1, 24_000, 16, &[0; 2 * 2400]);
    let sound = load(&wav).unwrap();
    assert_eq!((sound.channels, sound.frames()), (1, 4800));
    assert!(sound.samples.iter().all(|&s| s == 0.0));
}
