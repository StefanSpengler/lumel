//! The shadow cache on the CPU: a sun zone's layer of still casters' depth
//! (`still_plan`) and the frame that draws its map from it. Map and layer
//! store texels the same way, by place on the sun's grid (`shadow_wrap`),
//! so a map that moved finds what both cover where it was. Per band of
//! rows, on as many threads as the map takes:
//! 1. the texels the moving casters wrote last time (`ShadowMap::dirty`),
//!    or all of them when the map was not drawn from this layer before,
//!    come back from the layer;
//! 2. each part the plan names is emptied, its still casters are drawn into
//!    it (cut to the part), and it goes into the layer;
//! 3. the moving casters are drawn over it, nearer wins.

use super::cascades::Cascade;
use super::geometry::{Cull, TriangleList};
use super::parallel::{self, rows_per_band};
use super::shadow::{fill_caster, Cast, ShadowMap};
use super::shadow_wrap::{bands, runs, span};
use super::still_plan::ZoneCache;
use super::target::Band;
use crate::math::Mat4;

/// One zone's kept depth and the list its still casters are set up in.
pub struct Layer {
    depth: Vec<f32>,
    size: usize,
    still: TriangleList,
}

impl Layer {
    pub fn new(size: usize) -> Layer {
        let mut still = TriangleList::default();
        still.depth_only = true;
        Layer { depth: vec![f32::INFINITY; size * size], size, still }
    }

    pub fn size(&self) -> usize {
        self.size
    }
}

/// Draws zone `c`'s `map` (under `sun_view`) from `layer`: `plan` says which
/// parts to draw again; `restore_all` takes the whole map from the layer
/// first (it was not drawn from it last time); `add_still` and `add_moving`
/// put the casters into their lists, and `cast` is how each object casts
/// (its share of 9 pattern cells, its cutout: `shadow::Cast`).
#[allow(clippy::too_many_arguments)]
pub fn draw<'a>(
    map: &mut ShadowMap,
    layer: &mut Layer,
    (plan, restore_all): (&ZoneCache, bool),
    (c, sun_view): (&Cascade, &Mat4),
    threads: usize,
    add_still: impl FnOnce(&mut TriangleList),
    add_moving: impl FnOnce(&mut TriangleList),
    cast: impl Fn(usize) -> Cast<'a> + Sync,
) {
    let n = map.size;
    assert_eq!(layer.size, n, "a layer is as big as its map");
    let (drawing, offset) = (c.grid.drawing(sun_view), c.grid.offset());
    let turn = c.grid.origin.map(|o| o.rem_euclid(n as i64) as usize);
    (map.light_vp, map.shift) = (c.light_vp, turn);
    let rows = rows_per_band(n, threads);
    for list in [&mut map.geometry, &mut layer.still] {
        (list.threads, list.grid) = (threads, Some(offset));
        list.begin(drawing, n, n, Cull::Off);
    }
    add_moving(&mut map.geometry);
    if !plan.rects.is_empty() {
        add_still(&mut layer.still);
    }
    map.geometry.sort(n, rows);
    layer.still.sort(n, rows);

    let (moving, still) = (&map.geometry, &layer.still);
    let parts = bands(&mut map.depth, n, rows, turn[1]).into_iter();
    let dirt = bands(&mut map.dirty, 1, rows, turn[1]).into_iter().map(|b| b.1);
    let stored = bands(&mut layer.depth, n, rows, turn[1]).into_iter().map(|b| b.1);
    let jobs: Vec<_> = parts.zip(dirt).zip(stored).collect();
    parallel::run_each(jobs, threads, |(((y0, depth), dirty), stored)| {
        let y1 = y0 + depth.len() / n;
        let mut band = Band::<u32> { width: n, image_height: n, y0, y1, color: None, depth };
        // 1. Back from the layer: the same places in both.
        // A whole redraw clears each row before using it.
        let whole = plan.rects.as_slice() == [[0, 0, n, n]];
        for (k, span) in dirty.iter_mut().enumerate() {
            if whole {
                *span = (n, 0);
                continue;
            }
            let (a, b) = if restore_all { (0, n) } else { *span };
            band.depth[k * n + a..k * n + b].copy_from_slice(&stored[k * n + a..k * n + b]);
            *span = (n, 0);
        }
        // 2. The parts to draw again, into the layer.
        for r in &plan.rects {
            let (top, bottom) = (r[1].max(y0), r[3].min(y1));
            if top >= bottom {
                continue;
            }
            let each_run = |f: &mut dyn FnMut(usize, usize)| {
                for y in top..bottom {
                    for (a, b) in runs(r[0], r[2], turn[0], n) {
                        f((y - y0) * n + a, (y - y0) * n + b);
                    }
                }
            };
            each_run(&mut |a, b| band.depth[a..b].fill(f32::INFINITY));
            let cut = |v: u32, lo: usize, hi: usize| (v as usize).clamp(lo, hi) as u32;
            for (t, corners) in still.in_band_depth(y0) {
                let mut t = *t;
                (t.x0, t.x1) = (cut(t.x0, r[0], r[2]), cut(t.x1, r[0], r[2]));
                (t.y0, t.y1) = (cut(t.y0, top, bottom), cut(t.y1, top, bottom));
                if t.x0 < t.x1 && t.y0 < t.y1 {
                    fill_caster(&mut band, &t, corners, cast(t.object as usize), Some(turn[0]));
                }
            }
            each_run(&mut |a, b| stored[a..b].copy_from_slice(&band.depth[a..b]));
        }
        // 3. The moving casters over it.
        for (t, corners) in moving.in_band_depth(y0) {
            if fill_caster(&mut band, t, corners, cast(t.object as usize), Some(turn[0])) > 0 {
                let (a, b) = span(t.x0 as usize, t.x1 as usize, turn[0], n);
                for s in &mut dirty[(t.y0 as usize).max(y0) - y0..(t.y1 as usize).min(y1) - y0] {
                    *s = (s.0.min(a), s.1.max(b));
                }
            }
        }
        for s in dirty.iter_mut() {
            s.1 = s.1.max(s.0);
        }
    });
}
