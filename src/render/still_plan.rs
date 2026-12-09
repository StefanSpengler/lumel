//! The shadow cache's plan: per sun zone, a layer holding the depth of the
//! casters that hold still (`still`), kept between frames, so a frame draws
//! only the moving casters over it (`still_layer`). The CPU renderer only:
//! the graphics card draws every caster each frame (well under a
//! millisecond there; layers on the card measured slower), the same values.
//!
//! A layer covers the zone's map, stored by place on the sun's grid
//! (texel X at column X mod the map's side, rows alike), so when the map
//! moves by whole texels (`sun_grid`) what both maps cover stays where it
//! is and only the new strips are drawn. A layer holds exactly what drawing
//! its still casters into the map now would, because:
//! - casters are drawn on the sun's grid, the same bits wherever the map lies;
//! - its key holds everything else that decides those bits (the sun, the
//!   texel size, the map's side, the grid's anchor and depth range, the
//!   smallest caster, the scene's meshes); another key draws it whole;
//! - a caster that joins or leaves the still ones marks the 128x128 pages
//!   (on the sun's grid) under its sphere, and they are drawn again;
//! - only casters whose sphere stays within the grid's exact reach
//!   (`Grid::exact`) are kept; the rest are drawn every frame as moving.
//!
//! So a frame's map, the layer with the moving casters drawn over it
//! (nearer wins), is the same bits as drawing every caster afresh; the
//! culling of moving casters against the view (`casters`) changes no lookup.
//!
//! Memory: a layer is the map's size again (4 bytes a texel: 16 MiB at 2048).
//! `shadow-cache` (megabytes) caps it: zones keep a layer nearest first
//! while their layers fit; the others draw every caster every frame, as
//! without the cache. Either way the pixels are the same. With several
//! cameras (panes) no zone keeps a layer: each camera's zones lie apart.

use super::cascades::{Cascade, Zones, MAX_CASCADES};
use super::still::Still;
use crate::math::{Mat4, Vec3};

/// Texels along a page's side.
pub const PAGE: i64 = 128;
/// Changes kept for a zone that has not drawn since; past this it draws its layer whole.
const MOST_PENDING: usize = 4096;

/// Which zones of `zones` keep a layer within `megabytes`: nearest first while they fit.
pub fn cached(zones: &Zones, megabytes: f32) -> [bool; MAX_CASCADES] {
    let budget = (megabytes.max(0.0) as f64 * 1024.0 * 1024.0) as u64;
    let mut used = 0u64;
    let mut on = [false; MAX_CASCADES];
    for (i, c) in zones.cascades[..zones.count].iter().enumerate() {
        used += layer_bytes(c.size);
        if used > budget || c.size > 8192 {
            break;
        }
        on[i] = true;
    }
    on
}

/// Bytes a layer for a map `size` texels square takes.
pub fn layer_bytes(size: usize) -> u64 {
    (size * size * 4) as u64
}

/// Everything but the map's place that decides a layer's bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Key {
    sun: [[u32; 4]; 3],
    texel: u32,
    size: usize,
    anchor: [i64; 2],
    depth: [u32; 2],
    min_caster: u32,
    meshes: u64,
}

impl Key {
    fn of(c: &Cascade, sun_view: &Mat4, meshes: u64) -> Key {
        let g = &c.grid;
        Key {
            sun: [0, 1, 2].map(|r| sun_view.m[r].map(f32::to_bits)),
            texel: g.texel.to_bits(),
            size: g.size,
            anchor: g.anchor,
            depth: [g.top.to_bits(), g.depth.to_bits()],
            min_caster: c.min_caster.to_bits(),
            meshes,
        }
    }
}

/// One zone's layer: what it was drawn as, the changes since, and this
/// frame's part to draw again ([`ZoneCache::plan`]).
#[derive(Default)]
pub struct ZoneCache {
    key: Option<Key>,
    origin: [i64; 2],
    /// Spheres whose texels changed since the zone last drew.
    pending: Vec<(Vec3, f32)>,
    /// Too much changed to keep track: draw it whole.
    lost: bool,
    /// This frame: the pages to draw again (the map's pages, row by row from `page0`), how many across.
    pages: Vec<bool>,
    page0: [i64; 2],
    across: usize,
    /// This frame: the parts of the map (x0, y0, x1, y1 texels, half-open) to draw again.
    pub rects: Vec<[usize; 4]>,
}

impl ZoneCache {
    /// Takes in the last update of `still` (the zone may draw later).
    pub fn note(&mut self, still: &Still) {
        if still.reset || self.pending.len() + still.changed.len() > MOST_PENDING {
            self.lost = true;
            self.pending.clear();
        } else if self.key.is_some() && !self.lost {
            self.pending.extend_from_slice(&still.changed);
        }
    }

    /// Drops the layer: the zone draws without it.
    pub fn forget(&mut self) {
        self.key = None;
        self.pending.clear();
        self.rects.clear();
    }

    /// Plans this frame for zone `c` (under `sun_view`, the scene's meshes
    /// `meshes`): fills [`ZoneCache::rects`] with what to draw again, and
    /// says whether the map moved or is drawn whole.
    pub fn plan(&mut self, c: &Cascade, sun_view: &Mat4, meshes: u64) -> bool {
        let (key, size) = (Key::of(c, sun_view, meshes), c.size);
        let (dx, dy) = (c.grid.origin[0] - self.origin[0], c.grid.origin[1] - self.origin[1]);
        let whole = self.key != Some(key) || self.lost || dx.abs() >= size as i64 || dy.abs() >= size as i64;
        let moved = whole || dx != 0 || dy != 0;
        (self.key, self.origin, self.lost) = (Some(key), c.grid.origin, false);
        self.rects.clear();
        let n = size as i64;
        self.page0 = c.grid.origin.map(|o| o.div_euclid(PAGE));
        self.across = ((c.grid.origin[0] + n - 1).div_euclid(PAGE) - self.page0[0] + 1) as usize;
        let down = ((c.grid.origin[1] + n - 1).div_euclid(PAGE) - self.page0[1] + 1) as usize;
        // Room for the most they hold, made once (frames allocate nothing).
        let most = (size / PAGE as usize + 2).pow(2);
        self.pages.clear();
        self.pages.reserve(most);
        self.rects.reserve(most + 2);
        self.pages.resize(self.across * down, whole);
        if !whole {
            for &(center, radius) in &self.pending {
                let r = c.grid.footprint(sun_view, center, radius);
                let pages = self.pages_of(&r, down);
                for (px, py) in pages {
                    self.pages[py * self.across + px] = true;
                }
            }
            // The strips the map moved onto.
            let s = size;
            if dx != 0 {
                let w = dx.unsigned_abs() as usize;
                self.rects.push(if dx > 0 { [s - w, 0, s, s] } else { [0, 0, w, s] });
            }
            if dy != 0 {
                let h = dy.unsigned_abs() as usize;
                self.rects.push(if dy > 0 { [0, s - h, s, s] } else { [0, 0, s, h] });
            }
        }
        self.pending.clear();
        self.pending.reserve(MOST_PENDING);
        if 2 * self.pages.iter().filter(|p| **p).count() > self.pages.len() {
            self.pages.iter_mut().for_each(|p| *p = true); // most of it: once, whole
        }
        if self.pages.iter().all(|p| *p) {
            self.rects.clear();
            self.rects.push([0, 0, size, size]);
            return moved;
        }
        // Each row of pages: runs of marked ones, cut to the map.
        for py in 0..down {
            let mut px = 0;
            while px < self.across {
                if !self.pages[py * self.across + px] {
                    px += 1;
                    continue;
                }
                let start = px;
                while px < self.across && self.pages[py * self.across + px] {
                    px += 1;
                }
                let local = |p: i64, page: i64, o: i64| ((p + page) * PAGE - o).clamp(0, n) as usize;
                let (x0, x1) = (
                    local(start as i64, self.page0[0], c.grid.origin[0]),
                    local(px as i64, self.page0[0], c.grid.origin[0]),
                );
                let (y0, y1) = (
                    local(py as i64, self.page0[1], c.grid.origin[1]),
                    local(py as i64 + 1, self.page0[1], c.grid.origin[1]),
                );
                if x0 < x1 && y0 < y1 {
                    self.rects.push([x0, y0, x1, y1]);
                }
            }
        }
        moved
    }

    /// The pages (across, down from `page0`) the grid texels `r` touch.
    fn pages_of(&self, r: &[i64; 4], down: usize) -> impl Iterator<Item = (usize, usize)> {
        let (across, page0) = (self.across as i64, self.page0);
        let span = |lo: i64, hi: i64, first: i64, count: i64| {
            let a = (lo.div_euclid(PAGE) - first).max(0);
            let b = ((hi - 1).div_euclid(PAGE) - first).min(count - 1);
            a..=b
        };
        let xs = span(r[0], r[2], page0[0], across);
        let ys = span(r[1], r[3], page0[1], down as i64);
        ys.flat_map(move |y| xs.clone().map(move |x| (x as usize, y as usize)))
    }

    /// Whether this frame draws again any texel of `r` (grid texels from
    /// `Grid::footprint`), on a map at `origin`.
    pub fn touches(&self, r: &[i64; 4], origin: [i64; 2]) -> bool {
        self.rects.iter().any(|q| {
            let q =
                [q[0] as i64 + origin[0], q[1] as i64 + origin[1], q[2] as i64 + origin[0], q[3] as i64 + origin[1]];
            r[0] < q[2] && q[0] < r[2] && r[1] < q[3] && q[1] < r[3]
        })
    }
}

/// What both renderers keep for the cache: the still casters and each zone's layer plan.
#[derive(Default)]
pub struct Cache {
    pub still: Still,
    pub zones: [ZoneCache; MAX_CASCADES],
    /// Per zone, whether its map was last drawn from its layer.
    from_layer: [bool; MAX_CASCADES],
}

/// How a zone draws this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draw {
    /// Every caster, without a layer; `clear`: the map came from its layer
    /// last time, so all of it starts again from empty.
    Whole { clear: bool },
    /// From its layer ([`ZoneCache::rects`] drawn again); `restore`: the
    /// whole map comes back from the layer first (it was not drawn from it last time).
    Layer { restore: bool },
}

impl Cache {
    /// Takes in this frame's `scene`, each object placed by `models`.
    pub fn update(&mut self, scene: &crate::scene::Scene, models: &[Mat4]) {
        self.still.update(scene, models);
        self.zones.iter_mut().for_each(|z| z.note(&self.still));
    }

    /// Plans zone `i` of `zones` for this frame: with a layer if `on` and
    /// something holds still (else a layer would hold nothing: a single
    /// frame, a shot, fills and copies none), the scene's meshes being `meshes`.
    pub fn draw(&mut self, i: usize, zones: &Zones, on: bool, meshes: u64) -> Draw {
        let on = on && self.still.any();
        let was = std::mem::replace(&mut self.from_layer[i], on);
        if !on {
            self.zones[i].forget();
            return Draw::Whole { clear: was };
        }
        self.zones[i].plan(&zones.cascades[i], &zones.sun_view, meshes);
        Draw::Layer { restore: !was }
    }

    /// Zone `i`'s map was made anew: it holds nothing, and neither does its layer.
    pub fn new_map(&mut self, i: usize) {
        self.from_layer[i] = false;
        self.zones[i].forget();
    }

    /// How zone `i` of `zones` draws object `o` this frame (after [`Cache::draw`]).
    pub fn kind(&self, i: usize, o: usize, zones: &Zones) -> Kind {
        kind(&self.still, o, &zones.cascades[i], &zones.sun_view, &self.zones[i])
    }
}

/// How zone `i` draws object `o`: with the moving casters every frame, or into its layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Moving,
    /// Still and kept: drawn into the layer this frame if `true`.
    Kept(bool),
}

/// Object `o`'s kind in zone `c` with layer `cache` (on a frame its plan was made for).
pub fn kind(still: &Still, o: usize, c: &Cascade, sun_view: &Mat4, cache: &ZoneCache) -> Kind {
    if !still.is_still(o) {
        return Kind::Moving;
    }
    let (center, radius) = still.sphere(o);
    let r = c.grid.footprint(sun_view, center, radius);
    match c.grid.exact(&r) {
        true => Kind::Kept(cache.touches(&r, c.grid.origin)),
        false => Kind::Moving,
    }
}

#[cfg(test)]
#[path = "still_plan_tests.rs"]
mod tests;
