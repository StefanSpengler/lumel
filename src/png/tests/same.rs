//! The fast reader against the plain one it replaced (`old_inflate.rs`,
//! `old_decode.rs`, frozen): the same result, pixels or error message, for
//! every kind of picture, real files from other programs (own-code blocks),
//! and thousands of damaged and cut-short streams.

use super::broken::Random;
use super::*;

/// The deflate stream inside a PNG file (its IDAT chunks joined, without the zlib wrapper).
pub(super) fn stream(png: &[u8]) -> Vec<u8> {
    let (mut pos, mut zlib) = (8, Vec::new());
    while pos + 8 <= png.len() {
        let length = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
        if &png[pos + 4..pos + 8] == b"IDAT" {
            zlib.extend_from_slice(&png[pos + 8..pos + 8 + length]);
        }
        pos += 12 + length;
    }
    zlib[2..zlib.len() - 4].to_vec()
}

fn same_inflate(data: &[u8], limit: usize) {
    let (new, old) = (inflate::inflate(data, limit), old_inflate::inflate(data, limit));
    assert_eq!(new, old, "{} bytes, limit {limit}", data.len());
}

#[test]
fn real_files_unpack_the_same() {
    for name in ["granite-arm", "sandstone-color"] {
        let png = std::fs::read(format!("scenes/showcase/{name}.png")).unwrap();
        assert_eq!(decode_rgba(&png), old_decode::decode_rgba(&png), "{name}");
        let data = stream(&png);
        same_inflate(&data, usize::MAX);
        same_inflate(&data, 1000); // too big, mid-block
    }
    for name in ["bricks", "planks", "tiles", "rings", "frame9", "bricks-normal"] {
        let png = std::fs::read(format!("scenes/{name}.png")).unwrap();
        assert_eq!(decode_rgba(&png), old_decode::decode_rgba(&png), "{name}");
    }
}

#[test]
fn damaged_and_cut_streams_fail_the_same_way() {
    let mut random = Random(0x5eed_1234_abcd_0001);
    let real = stream(&std::fs::read("scenes/showcase/granite-arm.png").unwrap());
    let own = OWN_CODES[2..OWN_CODES.len() - 4].to_vec();
    let fixed = stream(&encode_rgb(23, 9, &(0..23 * 9 * 3).map(|i| (i * 7 / 5) as u8).collect::<Vec<_>>()));
    for _ in 0..3000 {
        for (data, front) in [(&real, 3000), (&own, own.len()), (&fixed, fixed.len())] {
            // Cut short anywhere near the front: every way of running out of bits.
            let cut = random.next(front.min(data.len()) + 1);
            same_inflate(&data[..cut], 1 << 20);
            // Damaged near the front: broken code tables, codes that mean nothing, bad distances.
            let mut bad = data[..front.min(data.len())].to_vec();
            for _ in 0..1 + random.next(3) {
                let i = random.next(bad.len());
                bad[i] ^= 1 << random.next(8);
            }
            same_inflate(&bad, 1 << 20);
            same_inflate(&bad, random.next(4000));
        }
    }
}

#[test]
fn every_kind_of_picture_and_its_damage_reads_the_same() {
    let mut random = Random(0x0dd_ba11_0000_0007);
    for &(color, depths) in
        &[(0u8, &[1u8, 2, 4, 8, 16][..]), (2, &[8, 16]), (3, &[1, 2, 4, 8]), (4, &[8, 16]), (6, &[8, 16])]
    {
        for &depth in depths {
            for interlaced in [false, true] {
                let (w, h) = (1 + random.next(19), 1 + random.next(13));
                let mut case = Case::new(w, h, depth, color, interlaced);
                if color == 3 {
                    case.transparency = vec![7, 99];
                }
                if color == 2 && depth == 8 {
                    let s = &case.samples;
                    case.transparency = [s[0], s[1], s[2]].iter().flat_map(|&v| v.to_be_bytes()).collect();
                }
                let png = case.png();
                assert_eq!(decode_rgba(&png), old_decode::decode_rgba(&png), "{color} {depth} {interlaced}");
                for _ in 0..40 {
                    let mut rows = case.raw();
                    for _ in 0..1 + random.next(3) {
                        let i = random.next(rows.len());
                        rows[i] = random.next(256) as u8;
                    }
                    let h2 = header(w as u32, h as u32, depth, color, interlaced as u8);
                    let z = zlib(&rows);
                    let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"IHDR", &h2)];
                    // Sometimes too few colors: pixels past the palette.
                    let colors = if random.next(3) == 0 { case.palette.len().min(6) } else { case.palette.len() };
                    if !case.palette.is_empty() {
                        chunks.push((b"PLTE", &case.palette[..colors]));
                    }
                    if !case.transparency.is_empty() {
                        chunks.push((b"tRNS", &case.transparency));
                    }
                    chunks.extend([(b"IDAT", &z[..]), (b"IEND", &[][..])]);
                    let png = file(&chunks);
                    assert_eq!(decode_rgba(&png), old_decode::decode_rgba(&png), "{color} {depth} {interlaced}");
                }
            }
        }
    }
}
