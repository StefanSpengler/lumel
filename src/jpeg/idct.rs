//! From coefficients to pixels: the zigzag order, the inverse DCT (T.81
//! A.3.3) and YCbCr to RGB (JFIF / T.871 §7). The DCT runs in `f32` with
//! fixed sums in a fixed order and cosines written out as numbers, and the
//! color conversion in whole numbers, so every PC gets the same bytes.

/// Where the k-th coefficient of the zigzag order goes in the 8x8 block (row-major).
pub const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

/// cos(k * pi / 16) for k = 0 to 7.
const COS: [f32; 8] =
    [1.0, 0.980_785_3, 0.923_879_5, 0.831_469_6, 0.707_106_77, 0.555_570_24, 0.382_683_43, 0.195_090_32];

/// cos(m * pi / 16) for any whole m, from the eight above.
fn cos16(m: usize) -> f32 {
    let m = m % 32;
    let m = if m > 16 { 32 - m } else { m };
    match m {
        8 => 0.0,
        m if m > 8 => -COS[16 - m],
        m => COS[m],
    }
}

/// `basis()[x][u]` = C(u) / 2 * cos((2x + 1) u pi / 16), with C(0) = 1 / sqrt(2).
fn basis() -> [[f32; 8]; 8] {
    std::array::from_fn(|x| {
        std::array::from_fn(|u| {
            let c = if u == 0 { COS[4] } else { 1.0 };
            c * 0.5 * cos16((2 * x + 1) * u)
        })
    })
}

/// Inverse DCT of one block of dequantized coefficients (row-major), level
/// shifted by 128, rounded and clamped, into `out` at `stride` bytes a row.
pub fn block(coefficients: &[f32; 64], out: &mut [u8], stride: usize) {
    let t = basis();
    let mut rows = [0f32; 64];
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0;
            for u in 0..8 {
                sum += t[x][u] * coefficients[y * 8 + u];
            }
            rows[y * 8 + x] = sum;
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            let mut sum = 0.0;
            for v in 0..8 {
                sum += t[y][v] * rows[v * 8 + x];
            }
            out[y * stride + x] = ((sum + 128.5) as i32).clamp(0, 255) as u8;
        }
    }
}

/// Component `c` at the picture's full size, `width * height` samples. Half
/// width (and half height) chroma is upsampled the way the IJG reference
/// decoder does by default ("fancy" upsampling: each output sample weighs
/// its nearer input 3 to 1 against the next, in whole numbers, edges
/// repeated); any other ratio repeats each sample.
pub fn upsample(c: &super::Component, f: &super::Frame) -> Vec<u8> {
    let stride = c.blocks_wide * 8;
    let (w, h) = (f.width, f.height);
    let at = |x: usize, y: usize| c.plane[y * stride + x] as i32;
    let (fx, fy) = (f.h_max / c.h, f.v_max / c.v);
    let fancy = (fx, fy) == (2, 2) || (fx, fy) == (2, 1);
    if !fancy || f.h_max % c.h != 0 || f.v_max % c.v != 0 {
        return (0..w * h).map(|i| c.plane[(i / w) * c.v / f.v_max * stride + (i % w) * c.h / f.h_max]).collect();
    }
    let (cw, ch) = ((w * c.h).div_ceil(f.h_max), (h * c.v).div_ceil(f.v_max));
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        // The column sums for this output row: nearer row times 3 plus the
        // farther one (h2v2), or the row itself times 4 (h2v1).
        let near = y / fy;
        let sums: Vec<i32> = match fy {
            2 => {
                let far = if y % 2 == 0 { near.saturating_sub(1) } else { (near + 1).min(ch - 1) };
                (0..cw).map(|x| at(x, near) * 3 + at(x, far)).collect()
            }
            _ => (0..cw).map(|x| at(x, near)).collect(),
        };
        // Rounding as libjpeg's jdsample.c: 16ths with biases 8 and 7 (h2v2),
        // 4ths with biases 1 and 2 (h2v1); an edge sample keeps its own value.
        for x in 0..w {
            let (i, even) = (x / 2, x % 2 == 0);
            let other = if even { i.saturating_sub(1) } else { (i + 1).min(cw - 1) };
            let value = match (fy, i == other) {
                (2, true) => (sums[i] * 4 + if even { 8 } else { 7 }) >> 4,
                (2, false) => (sums[i] * 3 + sums[other] + if even { 8 } else { 7 }) >> 4,
                (_, true) => sums[i],
                (_, false) => (sums[i] * 3 + sums[other] + if even { 1 } else { 2 }) >> 2,
            };
            out[y * w + x] = value.clamp(0, 255) as u8;
        }
    }
    out
}

/// YCbCr (each 0 to 255, chroma centred on 128) to RGB, in 16-bit fixed point.
pub fn rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let (y, cb, cr) = (y as i32, cb as i32 - 128, cr as i32 - 128);
    const HALF: i32 = 1 << 15;
    let r = y + ((91_881 * cr + HALF) >> 16); // 1.402
    let g = y + ((-22_554 * cb - 46_802 * cr + HALF) >> 16); // 0.344136, 0.714136
    let b = y + ((116_130 * cb + HALF) >> 16); // 1.772
    [r, g, b].map(|c| c.clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zigzag_visits_every_place_once() {
        let mut seen = [false; 64];
        ZIGZAG.iter().for_each(|&i| seen[i] = true);
        assert!(seen.iter().all(|&s| s));
        assert_eq!((ZIGZAG[2], ZIGZAG[3], ZIGZAG[63]), (8, 16, 63));
    }

    #[test]
    fn the_cosines_match_the_library_ones() {
        for m in 0..64 {
            let wanted = (m as f64 * std::f64::consts::PI / 16.0).cos() as f32;
            assert!((cos16(m) - wanted).abs() < 1e-6, "{m}");
        }
    }

    #[test]
    fn a_dc_only_block_is_flat_and_a_known_pattern_comes_back() {
        let mut c = [0f32; 64];
        c[0] = 80.0; // DC: 80 / 8 = 10 above the middle
        let mut out = [0u8; 64];
        block(&c, &mut out, 8);
        assert!(out.iter().all(|&v| v == 138), "{out:?}");
        // One horizontal frequency: brighter on the left, darker on the right.
        c[1] = 100.0;
        block(&c, &mut out, 8);
        assert!(out[0] > out[7] && out[0] == out[8], "{out:?}");
    }

    #[test]
    fn grey_stays_grey_and_primaries_land_where_jfif_says() {
        assert_eq!(rgb(128, 128, 128), [128, 128, 128]);
        assert_eq!(rgb(76, 85, 255), [254, 0, 0], "JFIF red");
        assert_eq!(rgb(29, 255, 107), [0, 0, 254]);
    }
}
