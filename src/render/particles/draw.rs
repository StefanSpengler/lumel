//! The CPU's particle pixels: each [`Sprite`] of a band's rows blended into
//! its light, in drawing order (the maths is in the parent's doc; the card
//! does the same in `ps_particle`).

use super::{Lens, Prepared, Sprite};
use crate::render::half;
use crate::render::target::Band;

/// Draws into `band` every group of `prepared` from `*next` on whose rank
/// is at most `rank`, in order, and moves `*next` past them; how many
/// pixels it blended. Call it with each see-through object's rank before
/// that object, then with `usize::MAX`.
pub fn draw_until(band: &mut Band<u64>, prepared: &Prepared, next: &mut usize, rank: usize) -> usize {
    let Some(lens) = prepared.lens else { return 0 };
    // Each sprite's rows were worked out once (`Prepared::rows`): a sprite
    // that misses this band costs one comparison.
    let known = prepared.height == band.image_height && prepared.rows.len() == prepared.sprites.len();
    let mut shaded = 0;
    while let Some(g) = prepared.groups.get(*next).filter(|g| g.rank <= rank) {
        for (i, s) in prepared.sprites[g.start..g.end].iter().enumerate() {
            if known {
                let [y0, y1] = prepared.rows[g.start + i];
                if y1 as usize <= band.y0 || y0 as usize >= band.y1 {
                    continue;
                }
            }
            shaded += sprite(band, s, &lens);
        }
        *next += 1;
    }
    shaded
}

/// The pixels from `lo` to `hi` (in pixels from the edge) whose centres are
/// inside, as a range within `0..end`.
#[inline(always)]
fn pixels(lo: f32, hi: f32, end: usize) -> (usize, usize) {
    let first = (lo - 0.5).ceil().max(0.0) as usize;
    let last = ((hi - 0.5).floor() + 1.0).clamp(0.0, end as f32) as usize;
    (first, last)
}

/// The rows of a view `height` pixels tall that sprite `s` can touch.
pub(super) fn rows(s: &Sprite, height: usize) -> [u32; 2] {
    let reach = s.across[1].abs() + s.along[1].abs();
    let (y0, y1) = pixels(s.center[1] - reach, s.center[1] + reach, height);
    [y0 as u32, y1 as u32]
}

/// Blends one sprite over the band's pixels it covers; how many.
fn sprite(band: &mut Band<u64>, s: &Sprite, lens: &Lens) -> usize {
    let (a, b) = (s.across, s.along);
    let reach = [a[0].abs() + b[0].abs(), a[1].abs() + b[1].abs()];
    let (x0, x1) = pixels(s.center[0] - reach[0], s.center[0] + reach[0], band.width);
    let (y0, y1) = pixels(s.center[1] - reach[1], s.center[1] + reach[1], band.image_height);
    let (y0, y1) = (y0.max(band.y0), y1.min(band.y1));
    if x0 >= x1 || y0 >= y1 {
        return 0;
    }
    let (inv_a, inv_b) = (1.0 / (a[0] * a[0] + a[1] * a[1]), 1.0 / (b[0] * b[0] + b[1] * b[1]));
    let color = band.color.as_deref_mut().expect("the lit pass has a light buffer");
    let mut shaded = 0;
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - s.center[1];
        let row = (y - band.y0) * band.width;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - s.center[0];
            let (u, v) = ((dx * a[0] + dy * a[1]) * inv_a, (dx * b[0] + dy * b[1]) * inv_b);
            let k = coverage(u, v, band.depth[row + x], s, lens);
            if k > 0.0 {
                let p = &mut color[row + x];
                *p = over(*p, s.color, k);
                shaded += 1;
            }
        }
    }
    shaded
}

/// How much of the sprite a pixel at (`u`, `v`) across its shape gets, with
/// the opaque depth `scene` there: the round dot times the soft fade.
#[inline(always)]
pub fn coverage(u: f32, v: f32, scene: f32, s: &Sprite, lens: &Lens) -> f32 {
    let r2 = u * u + v * v;
    if r2 >= 1.0 {
        return 0.0;
    }
    let dot = (1.0 - r2) * (1.0 - r2);
    let fade = if scene >= 1.0 { 1.0 } else { ((lens.distance(scene) - s.distance) * s.soft).clamp(0.0, 1.0) };
    dot * fade
}

/// `light * k + dst * (1 - alpha * k)` per channel in float32, rounded
/// toward zero into float16, as the card's ONE / INV_SRC_ALPHA blend does.
#[inline(always)]
fn over(dst: u64, light: [f32; 4], k: f32) -> u64 {
    let (d, keep) = (half::unpack(dst), 1.0 - light[3] * k);
    let c = |i: usize| half::to_half(light[i] * k + d[i] * keep) as u64;
    c(0) | c(1) << 16 | c(2) << 32 | (dst & 0xffff << 48)
}
