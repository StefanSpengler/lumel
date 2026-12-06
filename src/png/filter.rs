//! PNG row filters: each row is stored as its difference from a neighbour
//! (left, above, their average, or the Paeth guess), which turns smooth
//! pictures into runs of small numbers that compress well.

/// Filters every row of `data` (rows of `stride` bytes, `bpp` bytes per
/// pixel), picking per row the filter with the smallest differences. Each
/// row in the result starts with its filter's number.
pub fn filter(data: &[u8], stride: usize, bpp: usize) -> Vec<u8> {
    let rows = data.len() / stride.max(1);
    let mut out = Vec::with_capacity((stride + 1) * rows);
    let zeros = vec![0u8; stride];
    let mut tries = vec![vec![0u8; stride]; 5];
    for y in 0..rows {
        let row = &data[y * stride..][..stride];
        let above = if y == 0 { &zeros[..] } else { &data[(y - 1) * stride..][..stride] };
        for x in 0..stride {
            let (a, b) = (if x >= bpp { row[x - bpp] } else { 0 }, above[x]);
            let c = if x >= bpp { above[x - bpp] } else { 0 };
            let v = row[x];
            tries[0][x] = v;
            tries[1][x] = v.wrapping_sub(a);
            tries[2][x] = v.wrapping_sub(b);
            tries[3][x] = v.wrapping_sub(((a as u16 + b as u16) / 2) as u8);
            tries[4][x] = v.wrapping_sub(paeth(a, b, c));
        }
        let size = |t: &Vec<u8>| t.iter().map(|&v| (v as i8).unsigned_abs() as u32).sum::<u32>();
        let best = (0..5).min_by_key(|&f| size(&tries[f])).unwrap_or(0);
        out.push(best as u8);
        out.extend_from_slice(&tries[best]);
    }
    out
}

/// Undoes [`filter`]: `data` holds rows of 1 + `stride` bytes.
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

/// The neighbour (left, above or above-left) closest to left + above - above-left.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfilter_undoes_filter_and_smooth_rows_become_small() {
        let (stride, bpp) = (12, 3);
        let data: Vec<u8> = (0..stride * 5).map(|i| (i * 7 % 256) as u8 ^ (i / stride) as u8).collect();
        let filtered = filter(&data, stride, bpp);
        assert_eq!(filtered.len(), (stride + 1) * 5);
        assert_eq!(unfilter(&filtered, stride, bpp).unwrap(), data);

        let ramp: Vec<u8> = (0..stride * 3).map(|i| (i % stride) as u8 * 10).collect();
        let filtered = filter(&ramp, stride, bpp);
        assert!(filtered[stride + 2..].iter().all(|&v| v < 31), "after the first row, only small steps: {filtered:?}");
        assert!(unfilter(&[9, 0, 0, 0], 3, 3).unwrap_err().contains("unknown filter 9"));
    }

    #[test]
    fn paeth_picks_the_closest_neighbour() {
        assert_eq!((paeth(10, 20, 10), paeth(20, 10, 10), paeth(5, 5, 200)), (20, 20, 5));
    }
}
