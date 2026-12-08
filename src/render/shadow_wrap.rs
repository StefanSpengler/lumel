//! Where a sun zone with a layer (`still_plan`) stores each texel: like its
//! layer, by place on the sun's grid, texel X of the grid at column X mod
//! the map's side, and rows alike. The map's texel (x, y) is then at
//! ((x + turn.0) mod side, (y + turn.1) mod side), `turn` being its
//! top-left texel's place (`ShadowMap::shift`). When the map moves by whole
//! texels, every texel both cover stays where it is: nothing is copied.
//!
//! Drawing goes by bands of the map's rows as everywhere, cut where the
//! stored rows wrap ([`bands`]), so each band's rows lie in a row in memory;
//! columns wrap per texel (`raster::fill_depth_wrapped`).

/// `buf` (a map's rows, `width` items each, stored turned by `turn` rows)
/// cut into bands of the map's rows: each band's first row and its items.
/// No band crosses where the stored rows wrap, nor a multiple of `rows`
/// (so each band's triangles are those `Bins::of_row` gives its first row).
pub fn bands<T>(buf: &mut [T], width: usize, rows: usize, turn: usize) -> Vec<(usize, &mut [T])> {
    let n = buf.len() / width;
    // Stored rows from `turn` on are the map's first `n - turn` rows; those before it, the rest.
    let (wrapped, first) = buf.split_at_mut(turn * width);
    let mut out = Vec::new();
    for (mut y, mut rest) in [(0, first), (n - turn, wrapped)] {
        while !rest.is_empty() {
            let end = ((y / rows + 1) * rows).min(y + rest.len() / width);
            let (band, tail) = std::mem::take(&mut rest).split_at_mut((end - y) * width);
            out.push((y, band));
            (y, rest) = (end, tail);
        }
    }
    out
}

/// The map's columns `x0..x1` (within its side `n`) as stored, turned by
/// `turn`: one or two runs.
pub fn runs(x0: usize, x1: usize, turn: usize, n: usize) -> [(usize, usize); 2] {
    let (a, b) = (x0 + turn, x1 + turn);
    if b <= n {
        [(a, b), (0, 0)]
    } else if a >= n {
        [(a - n, b - n), (0, 0)]
    } else {
        [(a, n), (0, b - n)]
    }
}

/// One run of stored columns that holds all of [`runs`]: the whole row when they wrap.
pub fn span(x0: usize, x1: usize, turn: usize, n: usize) -> (usize, usize) {
    match runs(x0, x1, turn, n) {
        [one, (0, 0)] => one,
        _ => (0, n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_hold_every_row_once_in_map_order_and_never_cross_the_wrap() {
        for (turn, rows) in [(0, 4), (3, 4), (9, 5), (1, 10)] {
            let n = 10;
            // Stored row s holds the map's row (s - turn) mod n.
            let mut buf: Vec<usize> = (0..n).map(|s| (s + n - turn) % n).collect();
            let mut seen = Vec::new();
            for (y0, band) in bands(&mut buf, 1, rows, turn) {
                for (k, row) in band.iter().enumerate() {
                    assert_eq!(*row, y0 + k, "turn {turn}");
                    seen.push(*row);
                }
                assert_eq!(y0 / rows, (y0 + band.len() - 1) / rows, "within one multiple of {rows}");
            }
            seen.sort();
            assert_eq!(seen, (0..n).collect::<Vec<_>>());
        }
    }

    #[test]
    fn columns_wrap_into_one_or_two_runs() {
        assert_eq!(runs(2, 5, 3, 10), [(5, 8), (0, 0)]);
        assert_eq!(runs(2, 9, 3, 10), [(5, 10), (0, 2)]);
        assert_eq!(runs(8, 10, 3, 10), [(1, 3), (0, 0)]);
        assert_eq!((span(2, 5, 3, 10), span(2, 9, 3, 10)), ((5, 8), (0, 10)));
    }
}
