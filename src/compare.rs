//! Comparing two pictures of the same size pixel by pixel, for picture tests
//! and `rust3d diff`: how many pixels differ by more than a tolerance, by how
//! much, where, and a picture that shows where.

/// How two pictures differ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    /// Pixels where a color channel differs by more than the tolerance.
    pub different: usize,
    /// The largest difference of any channel, 0 to 255.
    pub max: u8,
    /// The average channel difference over the whole picture.
    pub mean: f64,
    /// Smallest rectangle around the different pixels: [left, top, right, bottom], inclusive.
    pub area: Option<[usize; 4]>,
}

/// The largest difference of the three channels of two `0x00RRGGBB` pixels.
fn channel_difference(a: u32, b: u32) -> u8 {
    (0..3).map(|i| ((a >> (8 * i)) as u8).abs_diff((b >> (8 * i)) as u8)).max().unwrap_or(0)
}

/// Compares two pictures `width` pixels wide. Differences up to `tolerance` count as equal.
pub fn compare(a: &[u32], b: &[u32], width: usize, tolerance: u8) -> Difference {
    assert_eq!(a.len(), b.len(), "pictures of different sizes");
    let (mut different, mut max, mut sum) = (0, 0u8, 0u64);
    let mut area: Option<[usize; 4]> = None;
    for (i, (&pa, &pb)) in a.iter().zip(b).enumerate() {
        let d = channel_difference(pa, pb);
        sum += (0..3).map(|c| ((pa >> (8 * c)) as u8).abs_diff((pb >> (8 * c)) as u8) as u64).sum::<u64>();
        max = max.max(d);
        if d > tolerance {
            different += 1;
            let (x, y) = (i % width, i / width);
            area = Some(match area {
                None => [x, y, x, y],
                Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(x), b.max(y)],
            });
        }
    }
    let mean = if a.is_empty() { 0.0 } else { sum as f64 / (a.len() * 3) as f64 };
    Difference { different, max, mean, area }
}

/// A picture of the differences: `b` faded to gray, with every pixel that
/// differs by more than `tolerance` in red (darker red for small differences).
pub fn highlight(a: &[u32], b: &[u32], tolerance: u8) -> Vec<u32> {
    a.iter()
        .zip(b)
        .map(|(&pa, &pb)| {
            let d = channel_difference(pa, pb);
            if d > tolerance {
                let red = 128 + d as u32 / 2;
                red << 16 | 0x10 << 8 | 0x10
            } else {
                let gray = ((pb >> 16 & 0xff) + (pb >> 8 & 0xff) + (pb & 0xff)) / 3 / 3 + 40;
                gray * 0x010101
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_measures_and_finds_differences() {
        let a = vec![0x102030; 12];
        let mut b = a.clone();
        b[5] = 0x102033; // 3 levels: within a tolerance of 3
        b[6] = 0x10a030; // 128 levels
        b[9] = 0x112030; // 1 level
        let d = compare(&a, &b, 4, 3);
        assert_eq!((d.different, d.max, d.area), (1, 128, Some([2, 1, 2, 1])));
        assert!((d.mean - 132.0 / 36.0).abs() < 1e-9);
        assert_eq!(compare(&a, &b, 4, 0).area, Some([1, 1, 2, 2]));
        assert_eq!(compare(&a, &a, 4, 0), Difference { different: 0, max: 0, mean: 0.0, area: None });
    }

    #[test]
    fn the_highlight_shows_only_real_differences_in_red() {
        let (a, b) = ([0xffffff, 0x000000], [0xfffffe, 0xff0000]);
        let h = highlight(&a, &b, 3);
        assert_eq!(h[0] >> 16 & 0xff, h[0] & 0xff, "within the tolerance: gray");
        assert!(h[1] >> 16 & 0xff > 200 && h[1] & 0xff < 0x20, "a big difference: bright red");
    }
}
