//! Tests for PNG files: writing and reading back, and a reader for every
//! kind of PNG. Test files are made here by a small independent encoder
//! (every color type, bit depth, filter and interlace), so nothing is downloaded.

use super::decode::to_8bit;
use super::*;

/// A picture with smooth parts, hard edges and noise.
fn test_picture(width: usize, height: usize) -> Vec<u32> {
    (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let noise = (i as u32).wrapping_mul(2_654_435_761) >> 28;
            if x < width / 2 {
                (y as u32 * 3) << 16 | 0x80
            } else {
                noise * 0x111111
            }
        })
        .collect()
}

/// A file made of these chunks, with correct checksums.
fn file(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    for (kind, data) in chunks {
        write_chunk(&mut out, kind, data);
    }
    out
}

fn header(width: u32, height: u32, depth: u8, color: u8, interlace: u8) -> Vec<u8> {
    let mut h = width.to_be_bytes().to_vec();
    h.extend_from_slice(&height.to_be_bytes());
    h.extend_from_slice(&[depth, color, 0, 0, interlace]);
    h
}

/// `raw` as zlib data with fixed codes (`deflate`) and its checksum.
fn zlib(raw: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01];
    z.extend(deflate::deflate(raw));
    z.extend_from_slice(&adler32(raw).to_be_bytes());
    z
}

/// One picture to encode: samples at full depth, `channels` a pixel.
struct Case {
    width: usize,
    height: usize,
    depth: u8,
    color: u8,
    interlaced: bool,
    samples: Vec<u16>,
    palette: Vec<u8>,
    transparency: Vec<u8>,
}

impl Case {
    fn new(width: usize, height: usize, depth: u8, color: u8, interlaced: bool) -> Case {
        let channels = [1, 0, 3, 1, 2, 0, 4][color as usize];
        let colors = if color == 3 { 1usize << depth.min(8) } else { 0 };
        let count = width * height * channels;
        let max = if color == 3 { colors as u32 } else { 1u32 << depth };
        let samples = (0..count).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 7) % max).map(|v| v as u16);
        let palette = (0..colors * 3).map(|i| (i * 37 % 256) as u8).collect();
        Case { width, height, depth, color, interlaced, samples: samples.collect(), palette, transparency: vec![] }
    }

    fn channels(&self) -> usize {
        self.samples.len() / (self.width * self.height)
    }

    /// The filtered rows of every pass, filter `(row number) % 5` on each row.
    fn raw(&self) -> Vec<u8> {
        let passes: &[(usize, usize, usize, usize)] = if self.interlaced {
            &[(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
        } else {
            &[(0, 0, 1, 1)]
        };
        let (ch, bits) = (self.channels(), self.depth as usize);
        let step = (ch * bits).div_ceil(8);
        let mut out = Vec::new();
        let mut row_number = 0;
        for &(x0, y0, dx, dy) in passes {
            let mut above: Option<Vec<u8>> = None;
            for y in (y0..self.height).step_by(dy) {
                let mut row = Vec::new();
                let mut acc = (0u32, 0usize);
                for x in (x0..self.width).step_by(dx) {
                    for c in 0..ch {
                        let v = self.samples[(y * self.width + x) * ch + c] as u32;
                        if bits == 16 {
                            row.extend_from_slice(&(v as u16).to_be_bytes());
                            continue;
                        }
                        acc = ((acc.0 << bits) | v, acc.1 + bits);
                        if acc.1 == 8 {
                            row.push(acc.0 as u8);
                            acc = (0, 0);
                        }
                    }
                }
                if acc.1 > 0 {
                    row.push((acc.0 << (8 - acc.1)) as u8);
                }
                if row.is_empty() {
                    continue;
                }
                let kind = row_number % 5;
                row_number += 1;
                out.push(kind as u8);
                let up = |i: usize| above.as_ref().map_or(0, |a| a[i]);
                for i in 0..row.len() {
                    let (a, b) = (if i >= step { row[i - step] } else { 0 }, up(i));
                    let c = if i >= step { up(i - step) } else { 0 };
                    let guess = match kind {
                        0 => 0,
                        1 => a,
                        2 => b,
                        3 => ((a as u16 + b as u16) / 2) as u8,
                        _ => paeth(a, b, c),
                    };
                    out.push(row[i].wrapping_sub(guess));
                }
                above = Some(row);
            }
        }
        out
    }

    fn png(&self) -> Vec<u8> {
        let h = header(self.width as u32, self.height as u32, self.depth, self.color, self.interlaced as u8);
        let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"IHDR", &h)];
        if !self.palette.is_empty() {
            chunks.push((b"PLTE", &self.palette));
        }
        if !self.transparency.is_empty() {
            chunks.push((b"tRNS", &self.transparency));
        }
        let z = zlib(&self.raw());
        // Split the data over two IDAT chunks, as encoders may.
        let (first, second) = z.split_at(z.len() / 2);
        chunks.extend([(b"IDAT", first), (b"IDAT", second), (b"IEND", &[][..])]);
        file(&chunks)
    }

    /// What the reader should make of it, worked out separately with floats.
    fn expected(&self) -> Vec<[u8; 4]> {
        let ch = self.channels();
        let scale = |v: u16| (v as f64 * 255.0 / ((1u32 << self.depth) - 1) as f64).round() as u8;
        let t = if self.color == 3 { &[][..] } else { &self.transparency[..] };
        let key: Vec<u16> = t.chunks(2).map(|w| u16::from_be_bytes([w[0], w[1]])).collect();
        self.samples
            .chunks(ch)
            .map(|s| {
                let alpha = if !key.is_empty() && key == s { 0 } else { 255 };
                match self.color {
                    0 => [scale(s[0]), scale(s[0]), scale(s[0]), alpha],
                    2 => [scale(s[0]), scale(s[1]), scale(s[2]), alpha],
                    3 => {
                        let i = s[0] as usize;
                        let p = &self.palette[i * 3..i * 3 + 3];
                        [p[0], p[1], p[2], self.transparency.get(i).copied().unwrap_or(255)]
                    }
                    4 => [scale(s[0]), scale(s[0]), scale(s[0]), scale(s[1])],
                    _ => [scale(s[0]), scale(s[1]), scale(s[2]), scale(s[3])],
                }
            })
            .collect()
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[test]
fn checksums_match_known_values() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
}

#[test]
fn png_has_signature_header_and_end_chunk() {
    let png = encode_rgb(2, 2, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    assert_eq!(&png[..8], SIGNATURE);
    assert_eq!(&png[12..16], b"IHDR");
    assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 2]);
    assert_eq!(&png[png.len() - 12..], &[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
}

#[test]
fn what_is_written_reads_back_the_same_and_smaller() {
    for (w, h) in [(1, 1), (3, 2), (64, 48), (301, 7)] {
        let pixels = test_picture(w, h);
        let rgb: Vec<u8> = pixels.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
        let png = encode_rgb(w as u32, h as u32, &rgb);
        assert_eq!(decode(&png).unwrap(), Image { width: w, height: h, pixels }, "{w}x{h}");
    }
    let flat = encode_rgb(200, 200, &vec![7; 200 * 200 * 3]);
    assert!(flat.len() < 1500, "a flat picture shrinks from 120 KB to {} bytes", flat.len());
    let rgba: Vec<[u8; 4]> = (0..15u8).map(|i| [i, 255 - i, i * 9, i * 17]).collect();
    let back = decode_rgba(&encode_rgba(5, 3, &rgba)).unwrap();
    assert_eq!((back.width, back.height, back.pixels), (5, 3, rgba), "RGBA keeps its alpha");
}

#[test]
fn reads_stored_blocks_and_other_color_types() {
    // A 2x1 gray+alpha picture in a stored (uncompressed) deflate block, as other programs write it.
    let raw = [0u8, 10, 255, 200, 0];
    let mut z = vec![0x78, 0x01, 1, 5, 0, 0xfa, 0xff];
    z.extend_from_slice(&raw);
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let png = file(&[(b"IHDR", &header(2, 1, 8, 4, 0)), (b"IDAT", &z), (b"IEND", &[])]);
    assert_eq!(decode(&png).unwrap().pixels, [0x0a0a0a, 0xc8c8c8]);
    assert_eq!(decode_rgba(&png).unwrap().pixels, [[10, 10, 10, 255], [200, 200, 200, 0]]);
}

/// Made by another deflate encoder (level 9 picks a block with its own codes):
/// a 16x4 gray picture, rows of filter 0, pixel (x, y) = (x * x + y * 7) % 23 + 65.
const OWN_CODES: [u8; 65] = [
    120, 218, 5, 193, 137, 17, 192, 32, 8, 0, 48, 86, 67, 228, 16, 124, 17, 173, 251, 111, 210, 4, 48, 177, 57, 141,
    28, 93, 69, 180, 7, 20, 109, 142, 118, 43, 157, 53, 198, 58, 4, 115, 5, 22, 231, 109, 249, 221, 251, 178, 193, 247,
    168, 76, 108, 201, 171, 48, 75, 245, 31, 126, 30, 18, 217,
];

fn own_codes_png() -> Vec<u8> {
    file(&[(b"IHDR", &header(16, 4, 8, 0, 0)), (b"IDAT", &OWN_CODES), (b"IEND", &[])])
}

#[test]
fn reads_blocks_with_their_own_codes() {
    let image = decode_rgba(&own_codes_png()).unwrap();
    let wanted: Vec<[u8; 4]> = (0..64)
        .map(|i| ((i % 16) * (i % 16) + (i / 16) * 7) % 23 + 65)
        .map(|v| [v as u8, v as u8, v as u8, 255])
        .collect();
    assert_eq!(image.pixels, wanted);
}

#[test]
fn every_color_type_depth_filter_and_interlace_reads_right() {
    let mut count = 0;
    for (color, depths) in [(0, &[1, 2, 4, 8, 16][..]), (2, &[8, 16]), (3, &[1, 2, 4, 8]), (4, &[8, 16]), (6, &[8, 16])]
    {
        for &depth in depths {
            for interlaced in [false, true] {
                // Odd sizes, and ones smaller than an Adam7 block (empty passes).
                for (w, h) in [(1, 1), (3, 5), (9, 9), (17, 3), (2, 11)] {
                    let case = Case::new(w, h, depth, color, interlaced);
                    let what = format!("color {color}, {depth}-bit, interlaced {interlaced}, {w}x{h}");
                    let image = decode_rgba(&case.png()).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!((image.width, image.height), (w, h), "{what}");
                    assert_eq!(image.pixels, case.expected(), "{what}");
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 15 * 2 * 5);
}

#[test]
fn sixteen_bit_samples_round_to_the_nearest_8_bit_value() {
    // v * 255 / 65535 rounded: 128 is 0.498, 129 is 0.502, 65406 is 254.498, 65407 is 254.502.
    assert_eq!(
        [0, 128, 129, 32767, 32768, 65406, 65407, 65535].map(|v| to_8bit(v, 16)),
        [0, 0, 1, 127, 128, 254, 255, 255]
    );
    for k in 0..=255u16 {
        assert_eq!(to_8bit(k * 257, 16), k as u8, "257 * k is exactly k");
    }
    for v in (0..=65535u32).step_by(7) {
        assert_eq!(to_8bit(v as u16, 16), (v as f64 * 255.0 / 65535.0).round() as u8, "{v}");
    }
    assert_eq!([0, 1].map(|v| to_8bit(v, 1)), [0, 255]);
    assert_eq!([0, 1, 2, 3].map(|v| to_8bit(v, 2)), [0, 85, 170, 255]);
    assert_eq!([1, 15].map(|v| to_8bit(v, 4)), [17, 255]);
}

#[test]
fn transparency_chunks_make_pixels_clear() {
    let mut gray = Case::new(4, 4, 16, 0, false);
    let key = gray.samples[5];
    gray.transparency = key.to_be_bytes().to_vec();
    let image = decode_rgba(&gray.png()).unwrap();
    assert_eq!(image.pixels, gray.expected());
    assert_eq!(image.pixels[5][3], 0, "the keyed gray is clear");

    let mut rgb = Case::new(5, 3, 8, 2, true);
    let k = &rgb.samples[6..9];
    rgb.transparency = k.iter().flat_map(|v| v.to_be_bytes()).collect();
    let image = decode_rgba(&rgb.png()).unwrap();
    assert_eq!((image.pixels.clone(), image.pixels[2][3]), (rgb.expected(), 0), "the keyed color is clear");

    let mut palette = Case::new(6, 6, 4, 3, false);
    palette.transparency = vec![0, 64, 128];
    let image = decode_rgba(&palette.png()).unwrap();
    assert_eq!(image.pixels, palette.expected());
    assert!(image.pixels.iter().any(|p| p[3] == 64) && image.pixels.iter().any(|p| p[3] == 255));
}

#[test]
fn color_profiles_and_other_extras_are_skipped() {
    let case = Case::new(3, 3, 8, 2, false);
    let png = case.png();
    // gAMA, iCCP and a text chunk after IHDR: the colors stay as written (treated as sRGB).
    let at = 8 + 25;
    let mut extras = Vec::new();
    write_chunk(&mut extras, b"gAMA", &100_000u32.to_be_bytes());
    write_chunk(&mut extras, b"iCCP", b"profile\0\0junk");
    write_chunk(&mut extras, b"tEXt", b"Comment\0hello");
    let with = [&png[..at], &extras, &png[at..]].concat();
    assert_eq!(decode_rgba(&with).unwrap(), decode_rgba(&png).unwrap());
}

#[test]
fn broken_files_give_clear_errors() {
    let good = encode_rgb(4, 4, &[9; 48]);
    let mut damaged = good.clone();
    damaged[40] ^= 0xff;
    let idat = zlib(&[0, 0]); // one row of one 8-bit sample
    let tiny = |h: Vec<u8>| file(&[(b"IHDR", &h), (b"IDAT", &idat), (b"IEND", &[])]);
    let palette = |plte: &[u8], trns: &[u8], raw: &[u8]| {
        let z = zlib(raw);
        file(&[(b"IHDR", &header(1, 1, 8, 3, 0)), (b"PLTE", plte), (b"tRNS", trns), (b"IDAT", &z), (b"IEND", &[])])
    };
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"GIF89a".to_vec(), "not a PNG"),
        (good[..30].to_vec(), "ends in the middle"),
        (good[..good.len() - 12].to_vec(), "ends in the middle"),
        (damaged, "damaged"),
        (tiny(header(1, 1, 16, 3, 0)), "can't have 16-bit"),
        (tiny(header(1, 1, 3, 0, 0)), "can't have 3-bit"),
        (tiny(header(1, 1, 4, 2, 0)), "can't have 4-bit"),
        (tiny(header(1, 1, 8, 1, 0)), "unknown PNG color type 1"),
        (tiny(header(1, 1, 8, 9, 0)), "unknown PNG color type 9"),
        (tiny(header(1, 1, 8, 0, 2)), "unknown interlace method 2"),
        (tiny(header(0, 1, 8, 0, 0)), "0x1 picture is not supported"),
        // A header claiming 16384x16384 is turned away before anything is unpacked.
        (tiny(header(16384, 16384, 8, 6, 0)), "at most 67108864 pixels"),
        (tiny(header(2, 1, 8, 0, 0)), "has 2 bytes, a 2x1 picture needs 3"),
        (file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"IEND", &[])]), "no IDAT"),
        (file(&[(b"IDAT", &idat), (b"IEND", &[])]), "not IHDR"),
        (file(&[(b"IHDR", &[0; 12])]), "13"),
        (file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"IHDR", &header(1, 1, 8, 0, 0))]), "two IHDR"),
        (file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"ABCD", &[]), (b"IEND", &[])]), "a ABCD chunk"),
        (palette(&[1, 2, 3], &[], &[0, 1]), "palette color 1, but the palette has 1"),
        (palette(&[1, 2, 3, 4], &[], &[0, 0]), "the PLTE chunk has 4 bytes"),
        (palette(&[1, 2, 3], &[9, 9], &[0, 0]), "tRNS has 2 alphas"),
        (tiny(header(1, 1, 8, 3, 0)), "no PLTE"),
        (
            file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"tRNS", &[1]), (b"IDAT", &zlib(&[0, 0])), (b"IEND", &[])]),
            "tRNS",
        ),
        (file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"IDAT", &zlib(&[7, 0])), (b"IEND", &[])]), "unknown filter 7"),
        (file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"IDAT", &[0x78, 0x01, 0, 0]), (b"IEND", &[])]), "not zlib"),
    ];
    for (bytes, wanted) in cases {
        let err = decode_rgba(&bytes).unwrap_err();
        assert!(err.contains(wanted), "{wanted}: {err}");
    }
    let mut bad_sum = zlib(&[0, 5]);
    *bad_sum.last_mut().unwrap() ^= 1;
    let png = file(&[(b"IHDR", &header(1, 1, 8, 0, 0)), (b"IDAT", &bad_sum), (b"IEND", &[])]);
    assert!(decode_rgba(&png).unwrap_err().contains("picture data is damaged"));
}

#[test]
fn back_references_before_the_start_are_turned_away() {
    // Fixed codes: literal 0, then length 3 at distance 2, with only one byte written so far.
    // Bits (first bit first): final 1, type 01, literal 0 = 00110000, length 3 = 0000001,
    // distance code 1 = 00001, end 0000000.
    let mut bits = vec![1u8, 1, 0];
    bits.extend([0, 0, 1, 1, 0, 0, 0, 0]);
    bits.extend([0, 0, 0, 0, 0, 0, 1]);
    bits.extend([0, 0, 0, 0, 1]);
    bits.extend([0; 7]);
    let mut stream = vec![0u8; bits.len().div_ceil(8)];
    for (i, b) in bits.iter().enumerate() {
        stream[i / 8] |= b << (i % 8);
    }
    let err = inflate::inflate(&stream, 100).unwrap_err();
    assert!(err.contains("points back before its start"), "{err}");
    // The same with distance 1 is fine: four zeros.
    bits[3 + 8 + 7 + 4] = 0;
    let mut stream = vec![0u8; bits.len().div_ceil(8)];
    for (i, b) in bits.iter().enumerate() {
        stream[i / 8] |= b << (i % 8);
    }
    assert_eq!(inflate::inflate(&stream, 100).unwrap(), [0, 0, 0, 0]);
}

/// A small deterministic random number generator (xorshift).
struct Random(u64);

impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

#[test]
fn mutated_files_never_panic() {
    let mut palette = Case::new(13, 7, 2, 3, true);
    palette.transparency = vec![10, 20];
    let mut gray = Case::new(9, 5, 16, 0, false);
    gray.transparency = vec![1, 2];
    let cases =
        [palette, gray, Case::new(8, 8, 16, 6, true), Case::new(5, 6, 8, 4, false), Case::new(7, 3, 1, 0, true)];
    let mut random = Random(0x1234_5678_9abc_def0);
    let mut tries = 0;
    let mut check = |bytes: &[u8]| {
        // Errors are fine; a panic fails the test.
        let _ = decode_rgba(bytes);
        tries += 1;
    };
    for case in &cases {
        let (png, raw) = (case.png(), case.raw());
        for _ in 0..600 {
            // Whole-file damage: mostly stopped by the chunk checksums.
            let mut bytes = png.clone();
            for _ in 0..1 + random.next(4) {
                let i = random.next(bytes.len());
                bytes[i] = random.next(256) as u8;
            }
            bytes.truncate(bytes.len() - random.next(3) * random.next(bytes.len() / 2));
            check(&bytes);

            // Damage inside the compressed data, with correct chunk checksums: reaches inflate.
            let mut z = zlib(&raw);
            for _ in 0..1 + random.next(3) {
                let i = 2 + random.next(z.len() - 2);
                z[i] ^= 1 << random.next(8);
            }
            let h = header(case.width as u32, case.height as u32, case.depth, case.color, case.interlaced as u8);
            let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"IHDR", &h)];
            if !case.palette.is_empty() {
                chunks.push((b"PLTE", &case.palette));
            }
            chunks.extend([(b"IDAT", &z[..]), (b"IEND", &[][..])]);
            check(&file(&chunks));

            // Damage in the rows themselves, with correct checksums: reaches the filters and palette.
            let mut rows = raw.clone();
            for _ in 0..1 + random.next(3) {
                let i = random.next(rows.len());
                rows[i] = random.next(256) as u8;
            }
            let z = zlib(&rows);
            let n = chunks.len();
            chunks[n - 2] = (b"IDAT", &z);
            check(&file(&chunks));

            // A damaged header with correct checksums.
            let mut h2 = h.clone();
            h2[8 + random.next(5)] = random.next(20) as u8;
            chunks[0] = (b"IHDR", &h2);
            check(&file(&chunks));
        }
    }
    for _ in 0..2000 {
        let mut z = OWN_CODES.to_vec();
        for _ in 0..1 + random.next(3) {
            let i = 2 + random.next(z.len() - 2);
            z[i] ^= 1 << random.next(8);
        }
        check(&file(&[(b"IHDR", &header(16, 4, 8, 0, 0)), (b"IDAT", &z), (b"IEND", &[])]));
    }
    assert_eq!(tries, 5 * 600 * 4 + 2000);
}
