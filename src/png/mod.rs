//! PNG files, written and read without an image library: `filter` prepares
//! rows, `deflate` compresses them, `inflate` unpacks files from any program.
//! Reading handles 8-bit gray, RGB, palette and alpha pictures (alpha is
//! ignored), not interlaced or 16-bit ones.

mod deflate;
mod filter;
mod inflate;

/// Length codes 257..285 of deflate: the shortest length of each, and its extra bits.
const LENGTH_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
/// Distance codes 0..29 of deflate: the shortest distance of each, and its extra bits.
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] =
    [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
/// Largest side of a picture this reader accepts.
const MAX_SIDE: usize = 16384;
/// Most pixels this reader accepts, as many as the largest `--size`, so a
/// small damaged file cannot make it reserve gigabytes.
const MAX_PIXELS: usize = 8192 * 8192;

/// A picture: `0x00RRGGBB` pixels, row by row from the top-left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

/// Saves `0x00RRGGBB` pixels (row by row from the top) as a PNG file.
pub fn save(path: &str, width: usize, height: usize, pixels: &[u32]) -> Result<(), String> {
    let rgb: Vec<u8> = pixels.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
    std::fs::write(path, encode_rgb(width as u32, height as u32, &rgb)).map_err(|e| format!("can't write {path}: {e}"))
}

/// Reads a PNG file.
pub fn load(path: &str) -> Result<Image, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("can't read {path}: {e}"))?;
    decode(&bytes).map_err(|e| format!("{path}: {e}"))
}

/// Encodes 8-bit RGB bytes (3 per pixel, row by row) as a PNG file.
pub fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let stride = width as usize * 3;
    assert_eq!(rgb.len(), stride * height as usize, "pixel data has the wrong size");
    let raw = filter::filter(rgb, stride, 3);
    let mut zlib = vec![0x78, 0x01]; // deflate, no preset dictionary
    zlib.extend(deflate::deflate(&raw));
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 bits per channel, RGB, no interlace

    let mut out = SIGNATURE.to_vec();
    write_chunk(&mut out, b"IHDR", &header);
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    out
}

/// Reads PNG file bytes.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    let rest = bytes.strip_prefix(SIGNATURE).ok_or("not a PNG file")?;
    let (mut header, mut palette, mut zlib) = (None, None, Vec::new());
    let mut pos = 0;
    loop {
        let field = |at: usize, len: usize| rest.get(at..at + len).ok_or("the file ends in the middle of a chunk");
        let length = u32::from_be_bytes(field(pos, 4)?.try_into().unwrap()) as usize;
        let (kind, data) = (field(pos + 4, 4)?, field(pos + 8, length)?);
        let crc = u32::from_be_bytes(field(pos + 8 + length, 4)?.try_into().unwrap());
        if crc32(&rest[pos + 4..pos + 8 + length]) != crc {
            return Err(format!("the {} chunk is damaged (checksum mismatch)", String::from_utf8_lossy(kind)));
        }
        match kind {
            b"IHDR" => header = Some(data),
            b"PLTE" => palette = Some(data),
            b"IDAT" => zlib.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + length;
    }
    let h = header.filter(|h| h.len() == 13).ok_or("the file has no IHDR chunk")?;
    let (width, height) = (
        u32::from_be_bytes(h[0..4].try_into().unwrap()) as usize,
        u32::from_be_bytes(h[4..8].try_into().unwrap()) as usize,
    );
    let (depth, color, interlace) = (h[8], h[9], h[12]);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || width * height > MAX_PIXELS {
        return Err(format!(
            "a {width}x{height} picture is not supported (each side 1 to {MAX_SIDE}, at most {MAX_PIXELS} pixels)"
        ));
    }
    if depth != 8 || interlace != 0 {
        return Err(format!(
            "only 8-bit, not interlaced PNGs are supported (this one: {depth}-bit, interlace {interlace})"
        ));
    }
    let channels = match color {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(format!("unknown PNG color type {color}")),
    };
    let stride = width * channels;
    if zlib.len() < 6 || zlib[0] & 0x0f != 8 || zlib[1] & 0x20 != 0 || u16::from_be_bytes([zlib[0], zlib[1]]) % 31 != 0
    {
        return Err("the picture data is not zlib deflate data".into());
    }
    let raw = inflate::inflate(&zlib[2..zlib.len() - 4], (stride + 1) * height)?;
    if raw.len() != (stride + 1) * height {
        return Err(format!(
            "the picture data has {} bytes, a {width}x{height} picture needs {}",
            raw.len(),
            (stride + 1) * height
        ));
    }
    if adler32(&raw).to_be_bytes() != zlib[zlib.len() - 4..] {
        return Err("the picture data is damaged (checksum mismatch)".into());
    }
    let data = filter::unfilter(&raw, stride, channels)?;
    let rgb = |r: u8, g: u8, b: u8| (r as u32) << 16 | (g as u32) << 8 | b as u32;
    let pixels = match color {
        0 | 4 => data.chunks(channels).map(|p| rgb(p[0], p[0], p[0])).collect(),
        2 | 6 => data.chunks(channels).map(|p| rgb(p[0], p[1], p[2])).collect(),
        _ => {
            let palette = palette.ok_or("a palette picture has no PLTE chunk")?;
            let entry =
                |i: u8| palette.get(i as usize * 3..i as usize * 3 + 3).ok_or(format!("palette entry {i} is missing"));
            data.iter().map(|&i| entry(i).map(|c| rgb(c[0], c[1], c[2]))).collect::<Result<_, _>>()?
        }
    };
    Ok(Image { width, height, pixels })
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|n| (0..8).fold(n as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }))
    });
    !data.iter().fold(0xffff_ffffu32, |c, &b| table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the largest run that cannot overflow before taking the remainder.
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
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
    }

    #[test]
    fn reads_stored_blocks_and_other_color_types() {
        // A 2x1 gray+alpha picture in a stored (uncompressed) deflate block, as other programs write it.
        let raw = [0u8, 10, 255, 200, 0];
        let mut zlib = vec![0x78, 0x01, 1, 5, 0, 0xfa, 0xff];
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut png = SIGNATURE.to_vec();
        write_chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 4, 0, 0, 0]);
        write_chunk(&mut png, b"IDAT", &zlib);
        write_chunk(&mut png, b"IEND", &[]);
        assert_eq!(decode(&png).unwrap().pixels, [0x0a0a0a, 0xc8c8c8]);
    }

    #[test]
    fn broken_files_give_clear_errors() {
        let good = encode_rgb(4, 4, &[9; 48]);
        let mut damaged = good.clone();
        damaged[40] ^= 0xff;
        for (bytes, wanted) in
            [(&b"GIF89a"[..], "not a PNG"), (&good[..30], "ends in the middle"), (&damaged[..], "damaged")]
        {
            let err = decode(bytes).unwrap_err();
            assert!(err.contains(wanted), "{wanted}: {err}");
        }
        let mut sixteen = SIGNATURE.to_vec();
        write_chunk(&mut sixteen, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 16, 2, 0, 0, 0]);
        write_chunk(&mut sixteen, b"IEND", &[]);
        assert!(decode(&sixteen).unwrap_err().contains("only 8-bit"));
        // A header claiming 16384x16384 is turned away before anything is unpacked.
        let mut huge = SIGNATURE.to_vec();
        write_chunk(&mut huge, b"IHDR", &[0, 0, 0x40, 0, 0, 0, 0x40, 0, 8, 6, 0, 0, 0]);
        write_chunk(&mut huge, b"IEND", &[]);
        assert!(decode(&huge).unwrap_err().contains("at most 67108864 pixels"));
    }
}
