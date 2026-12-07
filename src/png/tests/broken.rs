//! Tests for damaged and hostile PNG files: each gives an error that says
//! what is wrong, and randomly damaged files never make the reader panic.

use super::*;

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
    let pack = |bits: &[u8]| {
        let mut stream = vec![0u8; bits.len().div_ceil(8)];
        for (i, b) in bits.iter().enumerate() {
            stream[i / 8] |= b << (i % 8);
        }
        stream
    };
    let err = inflate::inflate(&pack(&bits), 100).unwrap_err();
    assert!(err.contains("points back before its start"), "{err}");
    // The same with distance 1 is fine: four zeros.
    bits[3 + 8 + 7 + 4] = 0;
    assert_eq!(inflate::inflate(&pack(&bits), 100).unwrap(), [0, 0, 0, 0]);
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
