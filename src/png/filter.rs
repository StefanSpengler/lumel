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
    for y in 0..rows {
        let row = &data[y * stride..][..stride];
        let above = if y == 0 { &zeros[..] } else { &data[(y - 1) * stride..][..stride] };
        // Each filter's sum of differences first, then only the smallest's
        // row is written. The first `bpp` bytes have no left neighbours (0);
        // the rest go as plain slices side by side, one filter at a time,
        // which the compiler turns into vector code.
        let first = bpp.min(stride);
        let (v, a) = (&row[first..], &row[..stride - first]);
        let (b, c) = (&above[first..], &above[..stride - first]);
        let size = |v: u8| (v as i8).unsigned_abs() as u32;
        let mut sizes = [0u32; 5];
        for x in 0..first {
            sizes.iter_mut().zip(tries(row[x], 0, above[x], 0)).for_each(|(s, t)| *s += size(t));
        }
        for (f, s) in sizes.iter_mut().enumerate() {
            *s += match f {
                0 => v.iter().map(|&v| size(v)).sum::<u32>(),
                1 => v.iter().zip(a).map(|(&v, &a)| size(v.wrapping_sub(a))).sum(),
                2 => v.iter().zip(b).map(|(&v, &b)| size(v.wrapping_sub(b))).sum(),
                3 => v.iter().zip(a.iter().zip(b)).map(|(&v, (&a, &b))| size(v.wrapping_sub(average(a, b)))).sum(),
                _ => v
                    .iter()
                    .zip(a)
                    .zip(b.iter().zip(c))
                    .map(|((&v, &a), (&b, &c))| size(v.wrapping_sub(paeth(a, b, c))))
                    .sum(),
            };
        }
        // The first of the smallest, as `min_by_key` picks.
        let best = (0..5).min_by_key(|&f| sizes[f]).unwrap_or(0);
        out.push(best as u8);
        out.extend((0..first).map(|x| tries(row[x], 0, above[x], 0)[best]));
        match best {
            0 => out.extend_from_slice(v),
            1 => out.extend(v.iter().zip(a).map(|(&v, &a)| v.wrapping_sub(a))),
            2 => out.extend(v.iter().zip(b).map(|(&v, &b)| v.wrapping_sub(b))),
            3 => out.extend(v.iter().zip(a.iter().zip(b)).map(|(&v, (&a, &b))| v.wrapping_sub(average(a, b)))),
            _ => out.extend(
                v.iter().zip(a).zip(b.iter().zip(c)).map(|((&v, &a), (&b, &c))| v.wrapping_sub(paeth(a, b, c))),
            ),
        }
    }
    out
}

/// A byte `v` under each of the five filters (none, left, above, average,
/// Paeth), from its left `a`, above `b` and above-left `c` neighbours.
fn tries(v: u8, a: u8, b: u8, c: u8) -> [u8; 5] {
    [v, v.wrapping_sub(a), v.wrapping_sub(b), v.wrapping_sub(average(a, b)), v.wrapping_sub(paeth(a, b, c))]
}

#[inline(always)]
fn average(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16) / 2) as u8
}

/// Undoes [`filter`]: `data` holds rows of 1 + `stride` bytes.
#[cfg(test)]
pub fn unfilter(data: &[u8], stride: usize, bpp: usize) -> Result<Vec<u8>, String> {
    let rows = data.len() / (stride + 1);
    let mut out = vec![0u8; stride * rows];
    for y in 0..rows {
        let kind = data[y * (stride + 1)];
        if kind > 4 {
            return Err(format!("row {y} has an unknown filter {kind}"));
        }
        let (done, rest) = out.split_at_mut(y * stride);
        let above = if y == 0 { vec![0; stride] } else { done[(y - 1) * stride..].to_vec() };
        rest[..stride].copy_from_slice(&data[y * (stride + 1) + 1..][..stride]);
        unfilter_row(kind, &mut rest[..stride], &above, bpp);
    }
    Ok(out)
}

/// Undoes filter `kind` (0 to 4) on one `row` in place, given the row
/// `above` it already undone (zeros for the first row). Each filter has its
/// own loop, over whole pixels of `bpp` bytes, so the bytes of a pixel are
/// worked on side by side.
pub fn unfilter_row(kind: u8, row: &mut [u8], above: &[u8], bpp: usize) {
    match bpp {
        1 => unfilter_pixels::<1>(kind, row, above),
        2 => unfilter_pixels::<2>(kind, row, above),
        3 => unfilter_pixels::<3>(kind, row, above),
        4 => unfilter_pixels::<4>(kind, row, above),
        6 => unfilter_pixels::<6>(kind, row, above),
        _ => unfilter_pixels::<8>(kind, row, above),
    }
}

/// [`unfilter_row`] for pixels of `B` bytes (rows are whole pixels).
fn unfilter_pixels<const B: usize>(kind: u8, row: &mut [u8], above: &[u8]) {
    let pixels = row.chunks_exact_mut(B).zip(above.chunks_exact(B));
    // Left (a) and above-left (c) start as zeros before the first pixel.
    let (mut a, mut c) = ([0u8; B], [0u8; B]);
    match kind {
        1 => {
            for (px, _) in pixels {
                for k in 0..B {
                    px[k] = px[k].wrapping_add(a[k]);
                }
                a.copy_from_slice(px);
            }
        }
        2 => {
            for (r, &b) in row.iter_mut().zip(above) {
                *r = r.wrapping_add(b);
            }
        }
        3 => {
            for (px, up) in pixels {
                for k in 0..B {
                    px[k] = px[k].wrapping_add(((a[k] as u16 + up[k] as u16) / 2) as u8);
                }
                a.copy_from_slice(px);
            }
        }
        4 => {
            for (px, up) in pixels {
                for k in 0..B {
                    px[k] = px[k].wrapping_add(paeth(a[k], up[k], c[k]));
                }
                a.copy_from_slice(px);
                c.copy_from_slice(up);
            }
        }
        _ => {}
    }
}

/// The neighbour (left, above or above-left) closest to left + above - above-left.
#[inline(always)]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a16, b16, c16) = (a as i16, b as i16, c as i16);
    // |p - a|, |p - b| and |p - c| for p = a + b - c.
    let (pa, pb, pc) = ((b16 - c16).abs(), (a16 - c16).abs(), (a16 + b16 - 2 * c16).abs());
    // Selects, not branches: the same pick, with no jumps to mispredict.
    let b_or_c = if pb <= pc { b } else { c };
    if pa <= pb && pa <= pc {
        a
    } else {
        b_or_c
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
