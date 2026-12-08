//! The decoder against pictures saved by Windows' own JPEG encoder (GDI+,
//! `tests/jpeg/`, made once with System.Drawing, each next to GDI+'s own
//! decoding as a PNG), against a baseline encoder written here (gray,
//! 4:4:4, 4:2:0, restart intervals), and against broken and mutated files.

use super::idct::ZIGZAG;
use super::*;

/// How two RGBA pictures differ: the largest and the mean channel difference.
fn difference(a: &[[u8; 4]], b: &[[u8; 4]]) -> (u8, f64) {
    let diffs: Vec<u8> = a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| p[c].abs_diff(q[c]))).collect();
    (*diffs.iter().max().unwrap(), diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64)
}

#[test]
fn windows_jpegs_decode_like_windows_decodes_them() {
    for (name, size) in [("odd-q75", (37, 21)), ("even-q95", (64, 48))] {
        let jpeg = std::fs::read(format!("tests/jpeg/{name}.jpg")).unwrap();
        let reference = crate::png::decode_rgba(&std::fs::read(format!("tests/jpeg/{name}-gdi.png")).unwrap()).unwrap();
        let image = decode(&jpeg, 4096).unwrap();
        assert_eq!((image.width, image.height), size);
        let (max, mean) = difference(&image.pixels, &reference.pixels);
        // Measured: max 2, mean 0.02-0.03 (Windows' inverse DCT is whole-number, this one f32).
        assert!(mean < 0.1 && max <= 3, "{name}: max {max}, mean {mean:.3}");
    }
}

/// A picture with gradients and a hard-edged checker in blue.
fn picture(w: usize, h: usize) -> Vec<[u8; 3]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 255 / w.max(2)) as u8, (y * 255 / h.max(2)) as u8, if (x / 6 + y / 5) % 2 == 0 { 220 } else { 40 }]
        })
        .collect()
}

/// Gradients only: what halved chroma keeps almost exactly.
fn smooth(w: usize, h: usize) -> Vec<[u8; 3]> {
    (0..w * h).map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, ((i % w + i / w) * 2) as u8]).collect()
}

/// Writes bits MSB first, stuffing a 0x00 after every 0xFF (F.1.2.3).
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    count: u32,
}

impl BitWriter {
    fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            self.acc = (self.acc << 1) | (value >> i & 1);
            self.count += 1;
            if self.count == 8 {
                self.out.push(self.acc as u8);
                if self.acc == 0xFF {
                    self.out.push(0);
                }
                (self.acc, self.count) = (0, 0);
            }
        }
    }

    fn flush(&mut self) {
        while self.count != 0 {
            self.put(1, 1);
        }
    }
}

fn category(v: i32) -> u32 {
    32 - v.unsigned_abs().leading_zeros()
}

/// A baseline JPEG of `pixels`: gray, or YCbCr with luma sampled `sampling`
/// times the chroma; every quantizer `q`; a restart every `restart` units.
pub(crate) fn encode(
    w: usize,
    h: usize,
    pixels: &[[u8; 3]],
    gray: bool,
    sampling: (usize, usize),
    q: u8,
    restart: u16,
) -> Vec<u8> {
    let ycc = |p: [u8; 3]| {
        let [r, g, b] = p.map(|c| c as f32);
        [
            0.299 * r + 0.587 * g + 0.114 * b,
            -0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0,
            0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0,
        ]
    };
    let (hs, vs) = if gray { (1, 1) } else { sampling };
    let comps: Vec<(usize, usize)> = if gray { vec![(1, 1)] } else { vec![(hs, vs), (1, 1), (1, 1)] };
    // Each component's samples at its own size, averaged down from the pixels.
    let planes: Vec<(usize, usize, Vec<f32>)> = comps
        .iter()
        .enumerate()
        .map(|(ci, &(ch, cv))| {
            let (fx, fy) = (hs / ch, vs / cv);
            let (pw, ph) = (w.div_ceil(fx), h.div_ceil(fy));
            let plane = (0..pw * ph)
                .map(|i| {
                    let (px, py) = (i % pw, i / pw);
                    let mut sum = 0.0;
                    for dy in 0..fy {
                        for dx in 0..fx {
                            sum += ycc(pixels[(py * fy + dy).min(h - 1) * w + (px * fx + dx).min(w - 1)])[ci];
                        }
                    }
                    sum / (fx * fy) as f32
                })
                .collect();
            (pw, ph, plane)
        })
        .collect();
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    out.extend([q; 64]);
    let n = comps.len() as u8;
    out.extend([0xFF, 0xC0, 0, 8 + 3 * n, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, n]);
    for (i, &(ch, cv)) in comps.iter().enumerate() {
        out.extend([i as u8 + 1, (ch << 4 | cv) as u8, 0]);
    }
    // DC: symbols 0..=11 all 4 bits long. AC: 162 symbols all 8 bits long.
    let ac: Vec<u8> =
        [0x00, 0xF0].into_iter().chain((0..16u8).flat_map(|r| (1..=10u8).map(move |s| r << 4 | s))).collect();
    for (class, length, symbols) in [(0u8, 4usize, (0..12u8).collect::<Vec<_>>()), (0x10, 8, ac.clone())] {
        let mut counts = [0u8; 16];
        counts[length - 1] = symbols.len() as u8;
        out.extend([0xFF, 0xC4, 0, (19 + symbols.len()) as u8, class]);
        out.extend(counts);
        out.extend(&symbols);
    }
    if restart > 0 {
        out.extend([0xFF, 0xDD, 0, 4, (restart >> 8) as u8, restart as u8]);
    }
    out.extend([0xFF, 0xDA, 0, 6 + 2 * n, n]);
    for i in 0..n {
        out.extend([i + 1, 0]);
    }
    out.extend([0, 63, 0]);
    let mut bits = BitWriter::default();
    let mut prediction = vec![0i32; comps.len()];
    let (units_wide, units_high) = (w.div_ceil(8 * hs), h.div_ceil(8 * vs));
    let basis = |x: usize, u: usize| {
        let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        c * 0.5 * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos()
    };
    for unit in 0..units_wide * units_high {
        if restart > 0 && unit > 0 && unit % restart as usize == 0 {
            bits.flush();
            bits.out.extend([0xFF, 0xD0 + ((unit / restart as usize - 1) % 8) as u8]);
            prediction.fill(0);
        }
        let (ux, uy) = (unit % units_wide, unit / units_wide);
        for (ci, &(ch, cv)) in comps.iter().enumerate() {
            let (pw, ph, plane) = &planes[ci];
            for by in 0..cv {
                for bx in 0..ch {
                    let (x0, y0) = ((ux * ch + bx) * 8, (uy * cv + by) * 8);
                    let at = |x: usize, y: usize| plane[(y0 + y).min(ph - 1) * pw + (x0 + x).min(pw - 1)] - 128.0;
                    let coef: Vec<i32> = (0..64)
                        .map(|k| {
                            let (v, u) = (ZIGZAG[k] / 8, ZIGZAG[k] % 8);
                            let mut sum = 0.0;
                            for y in 0..8 {
                                for x in 0..8 {
                                    sum += basis(x, u) * basis(y, v) * at(x, y);
                                }
                            }
                            (sum / q as f32).round() as i32
                        })
                        .collect();
                    let diff = coef[0] - prediction[ci];
                    prediction[ci] = coef[0];
                    let s = category(diff);
                    bits.put(s, 4);
                    bits.put((if diff < 0 { diff - 1 } else { diff }) as u32 & ((1 << s) - 1), s);
                    let mut run = 0;
                    let last = (1..64).rev().find(|&k| coef[k] != 0).unwrap_or(0);
                    for &c in &coef[1..=last] {
                        if c == 0 {
                            run += 1;
                            continue;
                        }
                        while run > 15 {
                            bits.put(1, 8); // ZRL is the second AC symbol
                            run -= 16;
                        }
                        let s = category(c);
                        let symbol = (run << 4 | s) as u8;
                        bits.put(ac.iter().position(|&a| a == symbol).unwrap() as u32, 8);
                        bits.put((if c < 0 { c - 1 } else { c }) as u32 & ((1 << s) - 1), s);
                        run = 0;
                    }
                    if last < 63 {
                        bits.put(0, 8); // EOB
                    }
                }
            }
        }
    }
    bits.flush();
    out.extend(bits.out);
    out.extend([0xFF, 0xD9]);
    out
}

#[test]
fn a_baseline_encoder_round_trips_gray_444_420_and_restarts() {
    let (w, h) = (45, 29);
    for (gray, sampling, restart, limit) in [
        (false, (1, 1), 0, (4, 1.0)),
        (false, (2, 2), 0, (6, 1.0)),
        (false, (2, 1), 3, (6, 1.0)),
        (true, (1, 1), 2, (2, 0.5)),
    ] {
        // Halved chroma can't keep hard color edges, so those cases get gradients.
        let source = if sampling == (1, 1) { picture(w, h) } else { smooth(w, h) };
        let rgba: Vec<[u8; 4]> = source.iter().map(|p| [p[0], p[1], p[2], 255]).collect();
        let jpeg = encode(w, h, &source, gray, sampling, 1, restart);
        let image = decode(&jpeg, 4096).unwrap();
        let wanted: Vec<[u8; 4]> = match gray {
            true => source
                .iter()
                .map(|p| {
                    let l = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8;
                    [l, l, l, 255]
                })
                .collect(),
            false => rgba.clone(),
        };
        let (max, mean) = difference(&image.pixels, &wanted);
        let case = format!("gray {gray}, sampling {sampling:?}, restart {restart}: max {max}, mean {mean:.2}");
        assert!(max <= limit.0 && mean <= limit.1, "{case}");
    }
}

#[test]
fn unsupported_and_broken_files_say_what_they_are() {
    let good = encode(16, 16, &picture(16, 16), false, (2, 2), 4, 0);
    let sof = good.windows(2).position(|p| p == [0xFF, 0xC0]).unwrap();
    let mut progressive = good.clone();
    progressive[sof + 1] = 0xC2;
    assert!(decode(&progressive, 4096).unwrap_err().contains("progressive JPEG isn't supported"));
    let mut twelve = good.clone();
    twelve[sof + 4] = 12;
    assert!(decode(&twelve, 4096).unwrap_err().contains("12-bit samples"));
    assert!(decode(&good, 8).unwrap_err().contains("16x16 picture is not supported (each side 1 to 8)"));
    assert!(decode(b"\x89PNG", 99).unwrap_err().contains("not a JPEG"));
    let cut = &good[..good.len() / 2];
    let _ = decode(cut, 4096); // truncated: an error or a part-gray picture, never a panic
    assert!(decode(&good[..sof + 6], 4096).unwrap_err().contains("runs past the end"));
}

#[test]
fn mutated_jpegs_decode_or_fail_but_never_panic() {
    let original = encode(24, 20, &picture(24, 20), false, (2, 2), 3, 2);
    let mut state = 0x1234_5678_9ABC_DEF1u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..3000 {
        let mut bytes = original.clone();
        for _ in 0..1 + next() % 3 {
            let at = (next() % bytes.len() as u64) as usize;
            match next() % 3 {
                0 => bytes[at] = next() as u8,
                1 => bytes[at] ^= 1 << (next() % 8),
                _ => bytes.truncate(at.max(2)),
            }
        }
        let result = std::panic::catch_unwind(|| decode(&bytes, 256));
        assert!(result.is_ok(), "a mutated JPEG panicked");
    }
}
