//! Reading PNG files from any program into 8-bit RGBA: every color type and
//! bit depth of the standard (1, 2, 4, 8 and 16 bits; gray, gray + alpha,
//! RGB, RGBA, palette with or without tRNS), both interlace modes (Adam7),
//! all five row filters. Damaged or hostile input gives an error that says
//! what is wrong, never a panic: chunk checksums, sizes, palette indexes and
//! deflate back-references are all checked, and the picture size is capped
//! before anything is unpacked.
//!
//! Rules this reader picks:
//! - 16-bit samples become 8-bit by rounding `v * 255 / 65535` to the nearest
//!   whole number (`(v * 255 + 32767) / 65535`). There is never a tie, so this
//!   is exact rounding; `v = 257 * k` gives exactly `k`.
//! - Gray samples of 1, 2 or 4 bits are scaled to fill 0..255 (`v * 255 / max`, exact).
//! - Color is always treated as sRGB: gAMA, cHRM, sRGB and iCCP chunks are
//!   ignored, so every viewer, both renderers and every PC agree on the colors.
//! - Without alpha or tRNS, alpha is 255. A tRNS color (gray or RGB) is
//!   compared with the full-depth sample, before any rounding.

//!
//! (Test only: the reader as it was before it was made fast, kept frozen as
//! the reference the fast one must match result for result, errors included.)

use super::super::{adler32, crc32, Rgba, MAX_PIXELS, MAX_SIDE, SIGNATURE};
use super::old_inflate as inflate;

/// The row filters as they were.
mod filter {
    /// Undoes the row filters: `data` holds rows of 1 + `stride` bytes.
    pub fn unfilter(data: &[u8], stride: usize, bpp: usize) -> Result<Vec<u8>, String> {
        let rows = data.len() / (stride + 1);
        let mut out = vec![0u8; stride * rows];
        for y in 0..rows {
            let kind = data[y * (stride + 1)];
            let src = &data[y * (stride + 1) + 1..][..stride];
            let (done, rest) = out.split_at_mut(y * stride);
            let above = if y == 0 { None } else { Some(&done[(y - 1) * stride..]) };
            let row = &mut rest[..stride];
            for x in 0..stride {
                let a = if x >= bpp { row[x - bpp] } else { 0 };
                let b = above.map_or(0, |r| r[x]);
                let c = if x >= bpp { above.map_or(0, |r| r[x - bpp]) } else { 0 };
                row[x] = src[x].wrapping_add(match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    4 => paeth(a, b, c),
                    _ => return Err(format!("row {y} has an unknown filter {kind}")),
                });
            }
        }
        Ok(out)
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
}

/// The Adam7 passes: first column, first row, column step, row step.
const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// What the header says.
struct Header {
    width: usize,
    height: usize,
    depth: u8,
    color: u8,
    interlaced: bool,
}

impl Header {
    fn channels(&self) -> usize {
        match self.color {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1, // gray, palette
        }
    }

    /// Bytes in one row of `width` pixels (without its filter byte).
    fn stride(&self, width: usize) -> usize {
        (width * self.channels() * self.depth as usize).div_ceil(8)
    }

    /// The pixel size the filters step by: whole bytes, at least one.
    fn filter_step(&self) -> usize {
        (self.channels() * self.depth as usize).div_ceil(8)
    }
}

/// The chunks a picture needs.
struct Chunks<'a> {
    header: Header,
    palette: Option<&'a [u8]>,
    transparency: Option<&'a [u8]>,
    zlib: Vec<u8>,
}

/// Reads PNG file bytes as 8-bit RGBA.
pub fn decode_rgba(bytes: &[u8]) -> Result<Rgba, String> {
    decode_rgba_within(bytes, MAX_SIDE)
}

/// [`decode_rgba`] for pictures at most `max_side` on each side, turned away
/// from the header, before any picture data is unpacked.
pub fn decode_rgba_within(bytes: &[u8], max_side: usize) -> Result<Rgba, String> {
    let chunks = read_chunks(bytes, max_side.min(MAX_SIDE))?;
    let h = &chunks.header;
    let passes: Vec<(usize, usize, usize, usize, usize, usize)> = if h.interlaced {
        ADAM7
            .iter()
            .map(|&(x0, y0, dx, dy)| {
                let (w, ht) = ((h.width + dx - 1 - x0) / dx, (h.height + dy - 1 - y0) / dy);
                (x0, y0, dx, dy, w, ht)
            })
            .filter(|p| p.4 > 0 && p.5 > 0)
            .collect()
    } else {
        vec![(0, 0, 1, 1, h.width, h.height)]
    };
    let expected: usize = passes.iter().map(|p| (h.stride(p.4) + 1) * p.5).sum();
    let zlib = &chunks.zlib;
    if zlib.len() < 6
        || zlib[0] & 0x0f != 8
        || zlib[0] >> 4 > 7
        || zlib[1] & 0x20 != 0
        || u16::from_be_bytes([zlib[0], zlib[1]]) % 31 != 0
    {
        return Err("the picture data is not zlib deflate data".into());
    }
    let raw = inflate::inflate(&zlib[2..zlib.len() - 4], expected)?;
    if raw.len() != expected {
        let (w, ht) = (h.width, h.height);
        return Err(format!("the picture data has {} bytes, a {w}x{ht} picture needs {expected}", raw.len()));
    }
    if adler32(&raw).to_be_bytes() != zlib[zlib.len() - 4..] {
        return Err("the picture data is damaged (checksum mismatch)".into());
    }
    let colors = Colors::new(&chunks)?;
    let mut pixels = vec![[0u8; 4]; h.width * h.height];
    let mut at = 0;
    let mut samples = Vec::new();
    for (x0, y0, dx, dy, w, ht) in passes {
        let size = (h.stride(w) + 1) * ht;
        let rows = filter::unfilter(&raw[at..at + size], h.stride(w), h.filter_step())?;
        at += size;
        for (row, bytes) in rows.chunks(h.stride(w)).enumerate() {
            unpack(bytes, h.depth, w * h.channels(), &mut samples);
            let y = y0 + row * dy;
            for (i, pixel) in samples.chunks(h.channels()).enumerate() {
                pixels[y * h.width + x0 + i * dx] = colors.rgba(pixel)?;
            }
        }
    }
    Ok(Rgba { width: h.width, height: h.height, pixels })
}

fn read_chunks(bytes: &[u8], max_side: usize) -> Result<Chunks<'_>, String> {
    let rest = bytes.strip_prefix(SIGNATURE).ok_or("not a PNG file")?;
    let (mut header, mut palette, mut transparency, mut zlib, mut idat) = (None, None, None, Vec::new(), false);
    let mut pos = 0;
    loop {
        let field = |at: usize, len: usize| rest.get(at..at + len).ok_or("the file ends in the middle of a chunk");
        let length = u32::from_be_bytes(field(pos, 4)?.try_into().unwrap()) as usize;
        if length > 0x7fff_ffff {
            return Err("a chunk claims to be longer than any PNG chunk can be".into());
        }
        let (kind, data) = (field(pos + 4, 4)?, field(pos + 8, length)?);
        let crc = u32::from_be_bytes(field(pos + 8 + length, 4)?.try_into().unwrap());
        let name = String::from_utf8_lossy(kind).into_owned();
        if crc32(&rest[pos + 4..pos + 8 + length]) != crc {
            return Err(format!("the {name} chunk is damaged (checksum mismatch)"));
        }
        if header.is_none() && kind != b"IHDR" {
            return Err(format!("the file starts with a {name} chunk, not IHDR"));
        }
        match kind {
            b"IHDR" if header.is_some() => return Err("the file has two IHDR chunks".into()),
            b"IHDR" => header = Some(read_header(data, max_side)?),
            b"PLTE" => palette = Some(data),
            b"tRNS" => transparency = Some(data),
            b"IDAT" => {
                zlib.extend_from_slice(data);
                idat = true;
            }
            b"IEND" => break,
            // Bit 5 of the first letter: lowercase means a reader may skip it (gAMA, iCCP, text...).
            _ if kind[0] & 0x20 == 0 => return Err(format!("the file needs a {name} chunk this reader doesn't know")),
            _ => {}
        }
        pos += 12 + length;
    }
    let header = header.ok_or("the file has no IHDR chunk")?;
    if !idat {
        return Err("the file has no IDAT chunk (no picture data)".into());
    }
    Ok(Chunks { header, palette, transparency, zlib })
}

fn read_header(h: &[u8], max_side: usize) -> Result<Header, String> {
    if h.len() != 13 {
        return Err(format!("the IHDR chunk has {} bytes, not 13", h.len()));
    }
    let (width, height) = (
        u32::from_be_bytes(h[0..4].try_into().unwrap()) as usize,
        u32::from_be_bytes(h[4..8].try_into().unwrap()) as usize,
    );
    if width == 0 || height == 0 || width > max_side || height > max_side || width * height > MAX_PIXELS {
        return Err(format!(
            "a {width}x{height} picture is not supported (each side 1 to {max_side}, at most {MAX_PIXELS} pixels)"
        ));
    }
    let (depth, color) = (h[8], h[9]);
    let depths: &[u8] = match color {
        0 => &[1, 2, 4, 8, 16],
        3 => &[1, 2, 4, 8],
        2 | 4 | 6 => &[8, 16],
        _ => return Err(format!("unknown PNG color type {color}")),
    };
    if !depths.contains(&depth) {
        return Err(format!("color type {color} can't have {depth}-bit samples (it allows {depths:?})"));
    }
    if h[10] != 0 || h[11] != 0 {
        return Err(format!("unknown compression {} or filter method {}", h[10], h[11]));
    }
    let interlaced = match h[12] {
        0 => false,
        1 => true,
        other => return Err(format!("unknown interlace method {other}")),
    };
    Ok(Header { width, height, depth, color, interlaced })
}

/// Splits a row into its samples at `depth` bits each (high bits first), `count` of them.
fn unpack(bytes: &[u8], depth: u8, count: usize, out: &mut Vec<u16>) {
    out.clear();
    match depth {
        16 => out.extend(bytes.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]))),
        8 => out.extend(bytes.iter().map(|&b| b as u16)),
        _ => {
            let per = 8 / depth as usize;
            let mask = (1u16 << depth) - 1;
            for i in 0..count {
                let shift = 8 - depth as usize * (i % per + 1);
                out.push((bytes[i / per] as u16 >> shift) & mask);
            }
        }
    }
    out.truncate(count);
}

/// How samples become RGBA for one picture.
struct Colors {
    color: u8,
    depth: u8,
    /// Palette entries as RGBA.
    palette: Vec<[u8; 4]>,
    /// The fully transparent gray or RGB sample, at full depth.
    key: Option<[u16; 3]>,
}

impl Colors {
    fn new(c: &Chunks) -> Result<Colors, String> {
        let (color, depth) = (c.header.color, c.header.depth);
        let mut palette = Vec::new();
        let mut key = None;
        let word = |t: &[u8], i: usize| u16::from_be_bytes([t[2 * i], t[2 * i + 1]]);
        match (color, c.transparency) {
            (3, t) => {
                let p = c.palette.ok_or("a palette picture has no PLTE chunk")?;
                if p.is_empty() || p.len() % 3 != 0 || p.len() > 256 * 3 {
                    return Err(format!("the PLTE chunk has {} bytes, not 3 for each of 1 to 256 colors", p.len()));
                }
                // Alphas past the last palette color are ignored, as other readers do.
                let t = t.unwrap_or(&[]);
                let alpha = |i: usize| t.get(i).copied().unwrap_or(255);
                palette = p.chunks(3).enumerate().map(|(i, c)| [c[0], c[1], c[2], alpha(i)]).collect();
            }
            (0, Some(t)) if t.len() == 2 => key = Some([word(t, 0); 3]),
            (2, Some(t)) if t.len() == 6 => key = Some([word(t, 0), word(t, 1), word(t, 2)]),
            (0 | 2, Some(t)) => return Err(format!("the tRNS chunk has {} bytes, which fits no color", t.len())),
            _ => {} // tRNS beside a picture with alpha is not allowed; ignored like other extras
        }
        Ok(Colors { color, depth, palette, key })
    }

    /// One pixel's samples (at full depth) as RGBA.
    fn rgba(&self, s: &[u16]) -> Result<[u8; 4], String> {
        let v = |x: u16| to_8bit(x, self.depth);
        let clear = |samples: [u16; 3]| if self.key == Some(samples) { 0 } else { 255 };
        Ok(match self.color {
            0 => [v(s[0]), v(s[0]), v(s[0]), clear([s[0]; 3])],
            2 => [v(s[0]), v(s[1]), v(s[2]), clear([s[0], s[1], s[2]])],
            3 => *self.palette.get(s[0] as usize).ok_or_else(|| {
                format!("a pixel uses palette color {}, but the palette has {}", s[0], self.palette.len())
            })?,
            4 => [v(s[0]), v(s[0]), v(s[0]), v(s[1])],
            _ => [v(s[0]), v(s[1]), v(s[2]), v(s[3])],
        })
    }
}

/// A sample of `depth` bits as 8 bits (the rules in the module's notes).
fn to_8bit(v: u16, depth: u8) -> u8 {
    match depth {
        16 => ((v as u32 * 255 + 32767) / 65535) as u8,
        8 => v as u8,
        _ => (v as u32 * 255 / ((1u32 << depth) - 1)) as u8,
    }
}
