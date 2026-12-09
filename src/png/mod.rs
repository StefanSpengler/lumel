//! PNG files, written and read without an image library: `filter` prepares
//! rows, `deflate` compresses them, `inflate` unpacks files from any program,
//! and `decode` reads every kind of PNG (its notes say how 16-bit samples
//! round and why color profiles are ignored).
//!
//! Files: `mod.rs` (save, load, encode_rgb, encode_rgba, decode, Image),
//! `filter.rs` (row filters), `deflate.rs` (compress), `inflate.rs`
//! (decompress), `decode.rs` (decode_rgba, Rgba: every PNG kind, depths
//! 1-16, palette + tRNS, Adam7; 16-bit rounds v*255/65535 to nearest;
//! gAMA/iCCP ignored, sRGB assumed; sizes over 4096 refused from the
//! header), `tests.rs` (an independent encoder for every kind),
//! `tests/broken.rs` (errors, fuzz).

mod decode;
mod deflate;
mod filter;
mod inflate;
#[cfg(test)]
mod tests;

pub use decode::{decode_rgba, decode_rgba_within, Rgba};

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
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for &p in pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    std::fs::write(path, encode_rgb(width as u32, height as u32, &rgb)).map_err(|e| format!("can't write {path}: {e}"))
}

/// Reads a PNG file.
pub fn load(path: &str) -> Result<Image, String> {
    let bytes = crate::assets::read(path).map_err(|e| format!("can't read {path}: {e}"))?;
    decode(&bytes).map_err(|e| format!("{path}: {e}"))
}

/// Encodes 8-bit RGB bytes (3 per pixel, row by row) as a PNG file.
pub fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    encode(width, height, rgb, 2, 3)
}

/// Encodes 8-bit RGBA pixels (straight alpha, row by row) as a PNG file.
pub fn encode_rgba(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    encode(width, height, pixels.as_flattened(), 6, 4)
}

/// An 8-bit, not interlaced PNG of PNG color type `color` with `channels` bytes a pixel.
fn encode(width: u32, height: u32, bytes: &[u8], color: u8, channels: usize) -> Vec<u8> {
    let stride = width as usize * channels;
    assert_eq!(bytes.len(), stride * height as usize, "pixel data has the wrong size");
    let raw = filter::filter(bytes, stride, channels);
    let mut zlib = vec![0x78, 0x01]; // deflate, no preset dictionary
    zlib.extend(deflate::deflate(&raw));
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, color, 0, 0, 0]); // 8 bits per channel, no interlace

    let mut out = SIGNATURE.to_vec();
    write_chunk(&mut out, b"IHDR", &header);
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    out
}

/// Reads PNG file bytes as `0x00RRGGBB` pixels (alpha is dropped; [`decode_rgba`] keeps it).
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    let Rgba { width, height, pixels } = decode_rgba(bytes)?;
    let pixels = pixels.iter().map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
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

/// CRC-32 (the PNG chunk checksum), 8 bytes a step ("slicing by 8"):
/// `tables[k][n]` is the CRC of byte `n` followed by `k` zero bytes.
fn crc32(data: &[u8]) -> u32 {
    static TABLES: std::sync::OnceLock<[[u32; 256]; 8]> = std::sync::OnceLock::new();
    let t = TABLES.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        t[0] = std::array::from_fn(|n| {
            (0..8).fold(n as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 })
        });
        for k in 1..8 {
            for n in 0..256 {
                t[k][n] = t[0][(t[k - 1][n] & 0xff) as usize] ^ (t[k - 1][n] >> 8);
            }
        }
        t
    });
    let mut c = 0xffff_ffffu32;
    let mut words = data.chunks_exact(8);
    for w in &mut words {
        let lo = c ^ u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        c = t[7][(lo & 0xff) as usize]
            ^ t[6][(lo >> 8 & 0xff) as usize]
            ^ t[5][(lo >> 16 & 0xff) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][w[4] as usize]
            ^ t[2][w[5] as usize]
            ^ t[1][w[6] as usize]
            ^ t[0][w[7] as usize];
    }
    !words.remainder().iter().fold(c, |c, &b| t[0][((c ^ b as u32) & 0xff) as usize] ^ (c >> 8))
}

/// Adler-32 (the zlib checksum), 16 bytes a step: over a step `a` grows by
/// the bytes' sum and `b` by 16 times the old `a` plus each byte times how
/// many sums it is in, the same numbers as byte by byte.
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the largest run that cannot overflow before taking the remainder.
    for chunk in data.chunks(5552) {
        let mut steps = chunk.chunks_exact(16);
        for step in &mut steps {
            let (mut sum, mut weighted) = (0u32, 0u32);
            for (i, &x) in step.iter().enumerate() {
                sum += x as u32;
                weighted += (16 - i as u32) * x as u32;
            }
            b += 16 * a + weighted;
            a += sum;
        }
        for &x in steps.remainder() {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}
