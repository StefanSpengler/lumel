//! The game's icon from one square PNG: scaled to the sizes Windows asks
//! for at each display scale (16 to 64 for lists and title bars, 256 for
//! large views; none larger than the picture), each pixel the exact area
//! average of the picture under it, in linear light with premultiplied
//! alpha (so edges don't darken or fringe). 256 is stored as PNG, the
//! smaller ones as 32-bit bitmaps (the form every Windows API reads), as an
//! `RT_ICON` each and one `RT_GROUP_ICON` (ID 1) that lists them: Explorer
//! shows it for the file and the window loads it for its title bar.

use super::resources::{Id, Resource, LANGUAGE, RT_GROUP_ICON, RT_ICON};

/// The sizes made, at most the picture's own.
pub const SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// The icon resources for the PNG in `bytes`.
pub fn resources(bytes: &[u8], shown: &str) -> Result<Vec<Resource>, String> {
    let image = lumel::png::decode_rgba(bytes).map_err(|e| format!("--icon {shown}: {e}"))?;
    let (w, h) = (image.width, image.height);
    if w != h {
        return Err(format!("--icon {shown} is {w}x{h}; an icon must be square"));
    }
    if w < SIZES[0] {
        return Err(format!("--icon {shown} is {w}x{h}; an icon needs at least {0}x{0}", SIZES[0]));
    }
    let linear = premultiplied_linear(&image.pixels);
    let (mut out, mut entries) = (Vec::new(), Vec::new());
    for (i, &size) in SIZES.iter().filter(|&&s| s <= w).enumerate() {
        let pixels = scaled(&linear, w, size);
        let data = if size == 256 { lumel::png::encode_rgba(256, 256, &pixels) } else { bitmap(&pixels, size) };
        let id = i as u16 + 1;
        let side = if size == 256 { 0 } else { size as u8 };
        entries.extend_from_slice(&[side, side, 0, 0]); // width, height (0 means 256), colours, reserved
        entries.extend_from_slice(&1u16.to_le_bytes()); // planes
        entries.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        entries.extend_from_slice(&(data.len() as u32).to_le_bytes());
        entries.extend_from_slice(&id.to_le_bytes());
        out.push(Resource { kind: Id::Num(RT_ICON), name: Id::Num(id), lang: LANGUAGE, data });
    }
    // GRPICONDIR: reserved, type 1 (icon), count, then the entries.
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&(out.len() as u16).to_le_bytes());
    group.extend_from_slice(&entries);
    out.push(Resource { kind: Id::Num(RT_GROUP_ICON), name: Id::Num(1), lang: LANGUAGE, data: group });
    Ok(out)
}

fn to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

fn premultiplied_linear(pixels: &[[u8; 4]]) -> Vec<[f32; 4]> {
    let table: Vec<f32> = (0..=255).map(to_linear).collect();
    pixels
        .iter()
        .map(|&[r, g, b, a]| {
            let a = a as f32 / 255.0;
            [table[r as usize] * a, table[g as usize] * a, table[b as usize] * a, a]
        })
        .collect()
}

/// For each of `to` cells across `from` source pixels: (first pixel, weights), weights summing to 1.
fn footprints(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f64 / to as f64;
    (0..to)
        .map(|o| {
            let (lo, hi) = (o as f64 * scale, (o + 1) as f64 * scale);
            let first = lo.floor() as usize;
            let last = (hi.ceil() as usize).min(from);
            let weights = (first..last).map(|i| ((hi.min(i as f64 + 1.0) - lo.max(i as f64)) / scale) as f32).collect();
            (first, weights)
        })
        .collect()
}

/// `image` (`side` x `side`) as `size` x `size` straight sRGB pixels, each the area average under it.
fn scaled(image: &[[f32; 4]], side: usize, size: usize) -> Vec<[u8; 4]> {
    let cells = footprints(side, size);
    // Across each row first, then down each column.
    let mut rows = vec![[0f32; 4]; side * size];
    for y in 0..side {
        for (x, (first, weights)) in cells.iter().enumerate() {
            let mut sum = [0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let p = image[y * side + first + k];
                (0..4).for_each(|c| sum[c] += p[c] * w);
            }
            rows[y * size + x] = sum;
        }
    }
    let mut out = vec![[0u8; 4]; size * size];
    for (y, (first, weights)) in cells.iter().enumerate() {
        for x in 0..size {
            let mut sum = [0f32; 4];
            for (k, w) in weights.iter().enumerate() {
                let p = rows[(first + k) * size + x];
                (0..4).for_each(|c| sum[c] += p[c] * w);
            }
            let a = sum[3];
            let straight = |c: f32| if a > 0.0 { to_srgb(c / a) } else { 0 };
            out[y * size + x] =
                [straight(sum[0]), straight(sum[1]), straight(sum[2]), (a.clamp(0.0, 1.0) * 255.0).round() as u8];
        }
    }
    out
}

/// An icon image as Windows stores a bitmap one: a BITMAPINFOHEADER (height
/// doubled: colour then mask), BGRA rows bottom-up, then the 1-bit mask
/// (set where fully clear), each mask row padded to 4 bytes.
fn bitmap(pixels: &[[u8; 4]], size: usize) -> Vec<u8> {
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::with_capacity(40 + size * size * 4 + mask_row * size);
    for v in [40u32, size as u32, 2 * size as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((size * size * 4 + mask_row * size) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution, colours used, colours important
    for y in (0..size).rev() {
        for &[r, g, b, a] in &pixels[y * size..(y + 1) * size] {
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..size {
            if pixels[y * size + x][3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_averages_keep_flat_colour_and_blend_edges_in_linear_light() {
        // Left half opaque red, right half clear: 2x scaled down to 1 pixel per 2.
        let side = 4;
        let pixels: Vec<[u8; 4]> =
            (0..side * side).map(|i| if i % side < 2 { [255, 0, 0, 255] } else { [0, 0, 0, 0] }).collect();
        let out = scaled(&premultiplied_linear(&pixels), side, 2);
        assert_eq!(out[0], [255, 0, 0, 255], "inside the red: red, not darkened");
        assert_eq!(out[1], [0, 0, 0, 0]);
        let half = scaled(&premultiplied_linear(&pixels), side, 1);
        assert_eq!(half[0], [255, 0, 0, 128], "an edge keeps its colour, half covered");
        // 3 to 2: footprints overlap pixel 1 by halves.
        assert_eq!(footprints(3, 2), [(0, vec![2.0 / 3.0, 1.0 / 3.0]), (1, vec![1.0 / 3.0, 2.0 / 3.0])]);
        // Black and white average to the light middle grey, not 128.
        let bw: Vec<[u8; 4]> = vec![[0, 0, 0, 255], [255, 255, 255, 255], [0, 0, 0, 255], [255, 255, 255, 255]];
        assert_eq!(scaled(&premultiplied_linear(&bw), 2, 1)[0], [188, 188, 188, 255]);
    }

    #[test]
    fn the_group_lists_every_size_up_to_the_pictures() {
        let png = lumel::png::encode_rgba(48, 48, &vec![[10, 200, 30, 255]; 48 * 48]);
        let res = resources(&png, "a.png").unwrap();
        let group = &res.last().unwrap().data;
        assert_eq!(&group[..6], &[0, 0, 1, 0, 6, 0], "16, 20, 24, 32, 40 and 48");
        assert_eq!(res.len(), 7);
        let bmp = &res[0].data;
        assert_eq!(bmp.len(), 40 + 16 * 16 * 4 + 4 * 16, "16x16: header, pixels, mask rows of 4 bytes");
        assert_eq!(&bmp[40..44], &[30, 200, 10, 255], "BGRA");
        let wide = lumel::png::encode_rgba(32, 16, &vec![[0; 4]; 32 * 16]);
        assert!(resources(&wide, "w.png").unwrap_err().contains("must be square"));
        let tiny = lumel::png::encode_rgba(8, 8, &vec![[0; 4]; 64]);
        assert!(resources(&tiny, "t.png").unwrap_err().contains("at least 16x16"));
    }
}
