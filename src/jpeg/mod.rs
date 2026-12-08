//! Reading JPEG pictures, written from scratch after ITU T.81 and JFIF
//! (T.871): baseline and extended sequential Huffman, 8-bit, grayscale or
//! three components (YCbCr, or RGB when an Adobe APP14 marker says so), any
//! sampling factors 1 to 4, interleaved or one component per scan, restart
//! intervals. Progressive, lossless and arithmetic-coded files, 12-bit
//! samples and CMYK are refused with an error naming what they are (save
//! them as baseline JPEG or PNG). Half-size chroma is upsampled as the IJG
//! reference decoder does; on pictures saved by Windows this decoder gives
//! Windows' own pixels within 2 levels (mean 0.03, `tests.rs`).
//!
//! Hostile files: every segment length is checked against the file, the
//! size is checked against the caller's limit before anything is allocated,
//! and running out of data reads zeros (a truncated picture, not a hang).
//!
//! Files: `mod.rs` (markers, frame, scans), `huffman.rs` (tables, the bit
//! reader), `idct.rs` (zigzag, inverse DCT, YCbCr to RGB), `tests.rs` (an
//! encoder in test code, pictures saved by Windows' own encoder with its
//! own decoding next to them, broken files).

mod huffman;
mod idct;
#[cfg(test)]
pub(crate) mod tests;

use huffman::{Bits, Table};

/// A decoded picture: 8-bit sRGB RGBA (alpha 255), rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

/// One component of the frame, and its samples once decoded.
struct Component {
    id: u8,
    h: usize,
    v: usize,
    table: usize,
    /// Samples, `blocks_wide * 8` a row.
    plane: Vec<u8>,
    blocks_wide: usize,
    blocks_high: usize,
}

struct Frame {
    width: usize,
    height: usize,
    components: Vec<Component>,
    h_max: usize,
    v_max: usize,
}

/// Decodes JPEG bytes whose sides are at most `max_side`.
pub fn decode(bytes: &[u8], max_side: usize) -> Result<Image, String> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return Err("not a JPEG (it must start with FF D8)".into());
    }
    let mut quant = [[0u16; 64]; 4];
    let (mut dc, mut ac): ([Option<Table>; 4], [Option<Table>; 4]) = Default::default();
    let (mut frame, mut restart, mut adobe_rgb) = (None::<Frame>, 0usize, false);
    let mut at = 2;
    loop {
        // Fill bytes (0xFF runs) may come before a marker (B.1.1.2).
        while bytes.get(at) == Some(&0xFF) && bytes.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let (Some(&0xFF), Some(&marker)) = (bytes.get(at), bytes.get(at + 1)) else {
            return Err(format!("JPEG byte {at}: expected a marker"));
        };
        if marker == 0xD9 {
            break;
        }
        let length = bytes.get(at + 2..at + 4).map(|l| u16::from_be_bytes([l[0], l[1]]) as usize);
        let body = match length {
            Some(n) if n >= 2 && at + 2 + n <= bytes.len() => &bytes[at + 4..at + 2 + n],
            _ => return Err(format!("JPEG byte {at}: a segment runs past the end of the file")),
        };
        let next = at + 2 + body.len() + 2;
        let bad = |what: &str| format!("JPEG byte {at}: {what}");
        match marker {
            0xDB => read_quant(body, &mut quant).map_err(|e| bad(&e))?,
            0xC4 => read_huffman(body, &mut dc, &mut ac).map_err(|e| bad(&e))?,
            0xDD => restart = u16::from_be_bytes([*body.first().unwrap_or(&0), *body.get(1).unwrap_or(&0)]) as usize,
            0xC0 | 0xC1 => {
                if frame.is_some() {
                    return Err(bad("a second frame"));
                }
                frame = Some(read_frame(body, max_side).map_err(|e| bad(&e))?);
            }
            0xC2 | 0xC6 | 0xCA | 0xCE => {
                return Err(bad("progressive JPEG isn't supported; save it as baseline JPEG or PNG"))
            }
            0xC3 | 0xC5 | 0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(bad(
                    "lossless, hierarchical or arithmetic-coded JPEG isn't supported; save it as baseline JPEG or PNG",
                ))
            }
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => adobe_rgb = body[11] == 0,
            0xDA => {
                let f = frame.as_mut().ok_or(bad("a scan before the frame header"))?;
                let end = scan(body, bytes, next, f, &quant, (&dc, &ac), restart).map_err(|e| bad(&e))?;
                at = end;
                continue;
            }
            _ => {} // APPn, COM and the like
        }
        at = next;
    }
    let frame = frame.ok_or("JPEG: no frame header (SOF0 or SOF1)")?;
    Ok(pixels(&frame, adobe_rgb))
}

fn read_quant(mut body: &[u8], quant: &mut [[u16; 64]; 4]) -> Result<(), String> {
    while let Some(&head) = body.first() {
        let (precision, id) = (head >> 4, (head & 15) as usize);
        let size = if precision == 0 { 64 } else { 128 };
        if id > 3 || precision > 1 || body.len() < 1 + size {
            return Err("a broken quantization table".into());
        }
        for k in 0..64 {
            quant[id][k] = match precision {
                0 => body[1 + k] as u16,
                _ => u16::from_be_bytes([body[1 + 2 * k], body[2 + 2 * k]]),
            };
        }
        body = &body[1 + size..];
    }
    Ok(())
}

fn read_huffman(mut body: &[u8], dc: &mut [Option<Table>; 4], ac: &mut [Option<Table>; 4]) -> Result<(), String> {
    while body.len() >= 17 {
        let (class, id) = (body[0] >> 4, (body[0] & 15) as usize);
        let counts: [u8; 16] = body[1..17].try_into().expect("16 bytes");
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if class > 1 || id > 3 || total > 256 || body.len() < 17 + total {
            return Err("a broken Huffman table".into());
        }
        let table = Table::new(&counts, &body[17..17 + total])?;
        match class {
            0 => dc[id] = Some(table),
            _ => ac[id] = Some(table),
        }
        body = &body[17 + total..];
    }
    match body.is_empty() {
        true => Ok(()),
        false => Err("a broken Huffman table".into()),
    }
}

fn read_frame(body: &[u8], max_side: usize) -> Result<Frame, String> {
    let [precision, h0, h1, w0, w1, count, ..] = *body else { return Err("a frame header cut short".into()) };
    let (height, width, count) =
        (u16::from_be_bytes([h0, h1]) as usize, u16::from_be_bytes([w0, w1]) as usize, count as usize);
    if precision != 8 {
        return Err(format!("{precision}-bit samples aren't supported, only 8-bit"));
    }
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return Err(format!("a {width}x{height} picture is not supported (each side 1 to {max_side})"));
    }
    if count != 1 && count != 3 {
        return Err(format!("{count} components aren't supported (gray or color only, not CMYK)"));
    }
    if body.len() < 6 + 3 * count {
        return Err("a frame header cut short".into());
    }
    let mut components = Vec::new();
    for c in body[6..6 + 3 * count].chunks_exact(3) {
        let (h, v, table) = ((c[1] >> 4) as usize, (c[1] & 15) as usize, c[2] as usize);
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || table > 3 {
            return Err("a component's sampling or table is out of range".into());
        }
        components.push(Component { id: c[0], h, v, table, plane: Vec::new(), blocks_wide: 0, blocks_high: 0 });
    }
    let h_max = components.iter().map(|c| c.h).max().unwrap_or(1);
    let v_max = components.iter().map(|c| c.v).max().unwrap_or(1);
    let (mcus_wide, mcus_high) = (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max));
    for c in &mut components {
        (c.blocks_wide, c.blocks_high) = (mcus_wide * c.h, mcus_high * c.v);
        c.plane = vec![0; c.blocks_wide * c.blocks_high * 64];
    }
    Ok(Frame { width, height, components, h_max, v_max })
}

/// Decodes one scan whose header is `body`; its data starts at `data_at`.
/// Returns where the marker after the scan's data is.
fn scan(
    body: &[u8],
    bytes: &[u8],
    data_at: usize,
    f: &mut Frame,
    quant: &[[u16; 64]; 4],
    (dc, ac): (&[Option<Table>; 4], &[Option<Table>; 4]),
    restart: usize,
) -> Result<usize, String> {
    let count = *body.first().ok_or("a scan header cut short")? as usize;
    if count == 0 || count > 4 || body.len() < 1 + 2 * count + 3 {
        return Err("a scan header cut short".into());
    }
    let mut members = Vec::new();
    for s in body[1..1 + 2 * count].chunks_exact(2) {
        let c = f.components.iter().position(|c| c.id == s[0]).ok_or("a scan names a component the frame lacks")?;
        let (d, a) = ((s[1] >> 4) as usize, (s[1] & 15) as usize);
        let (Some(Some(d)), Some(Some(a))) = (dc.get(d), ac.get(a)) else {
            return Err("a scan uses a Huffman table that isn't defined".into());
        };
        members.push((c, d, a));
    }
    let spectral = &body[1 + 2 * count..];
    if spectral[..3] != [0, 63, 0] {
        return Err("a scan of part of the coefficients (a progressive file)".into());
    }
    // An interleaved scan's unit is each member's h x v blocks; a single
    // component's is one block of its own grid (A.2.2, A.2.3).
    let single = count == 1;
    let (units_wide, units_high) = match single {
        true => {
            let c = &f.components[members[0].0];
            ((f.width * c.h).div_ceil(f.h_max).div_ceil(8), (f.height * c.v).div_ceil(f.v_max).div_ceil(8))
        }
        false => (f.width.div_ceil(8 * f.h_max), f.height.div_ceil(8 * f.v_max)),
    };
    let mut bits = Bits::new(bytes, data_at);
    let mut predictions = vec![0i32; members.len()];
    let mut coefficients = [0f32; 64];
    for unit in 0..units_wide * units_high {
        if restart > 0 && unit > 0 && unit % restart == 0 {
            bits.restart(((unit / restart - 1) % 8) as u8)?;
            predictions.fill(0);
        }
        let (ux, uy) = (unit % units_wide, unit / units_wide);
        for (m, &(c, d, a)) in members.iter().enumerate() {
            let (h, v) = if single { (1, 1) } else { (f.components[c].h, f.components[c].v) };
            for by in 0..v {
                for bx in 0..h {
                    let q = &quant[f.components[c].table];
                    read_block(&mut bits, d, a, &mut predictions[m], q, &mut coefficients)?;
                    let comp = &mut f.components[c];
                    let (x, y) = ((ux * h + bx) * 8, (uy * v + by) * 8);
                    let stride = comp.blocks_wide * 8;
                    idct::block(&coefficients, &mut comp.plane[y * stride + x..], stride);
                }
            }
        }
    }
    // The data ends at the next marker that isn't a stuffed 0xFF or a restart.
    let mut at = bits.pos;
    while at + 1 < bytes.len() && !(bytes[at] == 0xFF && bytes[at + 1] != 0 && !(0xD0..=0xD7).contains(&bytes[at + 1]))
    {
        at += 1;
    }
    Ok(at)
}

/// One block's coefficients, dequantized, in row-major order (F.2.2).
fn read_block(
    bits: &mut Bits,
    dc: &Table,
    ac: &Table,
    prediction: &mut i32,
    q: &[u16; 64],
    out: &mut [f32; 64],
) -> Result<(), String> {
    out.fill(0.0);
    let size = bits.symbol(dc)? as u32;
    if size > 11 {
        return Err(format!("a DC difference of {size} bits"));
    }
    // Clamped so a hostile run of differences can't overflow (real ones stay within +-2047 * 8).
    *prediction = (*prediction + bits.signed(size)).clamp(-(1 << 20), 1 << 20);
    out[0] = *prediction as f32 * q[0] as f32;
    let mut k = 1;
    while k < 64 {
        let rs = bits.symbol(ac)?;
        let (run, size) = ((rs >> 4) as usize, (rs & 15) as u32);
        if size == 0 {
            if run != 15 {
                break; // end of block
            }
            k += 16;
            continue;
        }
        k += run;
        if k > 63 || size > 10 {
            return Err("a block's coefficients run past 64".into());
        }
        out[idct::ZIGZAG[k]] = (bits.signed(size) * q[k] as i32) as f32;
        k += 1;
    }
    Ok(())
}

/// The frame's samples as RGBA pixels, every component brought to full size first.
fn pixels(f: &Frame, adobe_rgb: bool) -> Image {
    let full: Vec<Vec<u8>> = f.components.iter().map(|c| idct::upsample(c, f)).collect();
    let pixels = (0..f.width * f.height)
        .map(|i| {
            let [r, g, b] = match full.as_slice() {
                [l] => [l[i]; 3],
                [r, g, b] if adobe_rgb => [r[i], g[i], b[i]],
                [l, cb, cr] => idct::rgb(l[i], cb[i], cr[i]),
                _ => unreachable!("read_frame allows 1 or 3 components"),
            };
            [r, g, b, 255]
        })
        .collect();
    Image { width: f.width as u32, height: f.height as u32, pixels }
}
