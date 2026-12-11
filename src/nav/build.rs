//! Making the cells of columns from solid shapes (the module doc says how a
//! cell is decided). A tile asks its [`Source`] once for every solid near
//! it, then tests each column against that short list.

use super::{Cell, Settings, Tile, WalkMap, LAYERS, MAX_COLUMNS, TILE};
use crate::collision::{boxes_meet, overlaps, Capsule, Shape};
use crate::math::{Aabb, Vec3};

/// Where the map's shapes come from: the world's solids.
pub trait Source {
    /// Every solid the map stands on or keeps clear of whose shape meets
    /// `area`, as (slot, shape), by slot, into `out` (cleared first).
    fn near(&self, area: &Aabb, out: &mut Vec<(u32, Shape)>);
    /// What stepping onto a floor of `slot` costs (1: plain), or `None`
    /// when walkers must not stand on it.
    fn cost(&self, slot: u32) -> Option<u8>;
}

/// How high and how far down the map looks (a world taller than this is not one to walk).
const REACH_Y: f32 = 100_000.0;

/// Where a vertical line through (x, z) leaves `shape` at the top, and how
/// upward that surface faces (the y of its normal); `None` if it misses.
fn top(shape: &Shape, x: f32, z: f32) -> Option<(f32, f32)> {
    match shape {
        Shape::Sphere { center, radius } => {
            let d2 = (x - center.x) * (x - center.x) + (z - center.z) * (z - center.z);
            let h2 = radius * radius - d2;
            (h2 >= 0.0).then(|| {
                let h = h2.sqrt();
                (center.y + h, if *radius > 0.0 { h / radius } else { 1.0 })
            })
        }
        Shape::Box(o) | Shape::Rect(o) => {
            // The line is p(t) = (x, t, z); along each axis it must stay within the half size.
            let to = Vec3::new(x, 0.0, z) - o.center;
            let half = [o.half.x, o.half.y, o.half.z];
            let (mut low, mut high, mut face) = (f32::NEG_INFINITY, f32::INFINITY, 1.0f32);
            for (axis, h) in o.axes.iter().zip(half) {
                let (along, rate) = (to.dot(*axis), axis.y);
                if rate.abs() < 1e-6 {
                    if along.abs() > h {
                        return None;
                    }
                    continue;
                }
                let (a, b) = ((-h - along) / rate, (h - along) / rate);
                let (a, b) = (a.min(b), a.max(b));
                low = low.max(a);
                if b < high {
                    (high, face) = (b, rate.abs());
                }
            }
            (low <= high && high.is_finite()).then_some((high, face))
        }
    }
}

/// The cells of the column whose centre is (x, z), lowest first, from `shapes`.
fn column(
    s: &Settings,
    walkable: f32,
    x: f32,
    z: f32,
    shapes: &[(u32, Shape, Aabb)],
    source: &dyn Source,
    scratch: &mut Scratch,
) {
    let Scratch { floors, cells } = scratch;
    floors.clear();
    cells.clear();
    for (slot, shape, b) in shapes {
        if x < b.min.x || x > b.max.x || z < b.min.z || z > b.max.z {
            continue;
        }
        if let Some((y, _)) = top(shape, x, z).filter(|&(_, up)| up >= walkable) {
            floors.push((y, *slot));
        }
    }
    floors.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let body = (s.height - s.climb).max(2.0 * s.radius);

    // Floors within a centimetre are one floor: the dearest of them decides
    // (one to avoid makes it no cell at all), so a tagged strip laid flush
    // into a floor still counts; between equal costs the later slot owns it
    // (a detail laid on a base floor usually comes after it).
    let mut i = 0;
    while i < floors.len() && cells.len() < LAYERS {
        let (y, first) = floors[i];
        let mut same = i;
        while same + 1 < floors.len() && floors[same + 1].0 - y < 0.01 {
            same += 1;
        }
        let mut owner = Some((1u8, first));
        for &(_, slot) in &floors[i..=same] {
            owner = match (owner, source.cost(slot)) {
                (Some((c, o)), Some(cost)) => Some(if cost.max(1) >= c { (cost.max(1), slot) } else { (c, o) }),
                _ => None,
            };
        }
        i = same + 1;
        let capsule = Capsule::standing(Vec3::new(x, y + s.climb, z), s.radius, body);
        let room = capsule.bounds();
        let blocked = shapes.iter().any(|(_, sh, bounds)| boxes_meet(bounds, &room) && overlaps(&capsule, sh));
        if let (false, Some((cost, owner))) = (blocked, owner) {
            cells.push(Cell { y, cost, col: 0, owner });
        }
    }
}

#[derive(Default)]
struct Scratch {
    floors: Vec<(f32, u32)>,
    cells: Vec<Cell>,
}

impl WalkMap {
    /// The map of everything `source` has inside `area` (only its x and z
    /// count). Errors when the settings make no sense or the map would be
    /// too big.
    pub fn build(settings: Settings, area: Aabb, source: &dyn Source) -> Result<WalkMap, String> {
        let s = settings;
        let fine = [s.radius, s.height, s.climb, s.slope, s.cell].iter().all(|v| v.is_finite());
        if !fine
            || s.cell <= 0.0
            || s.radius <= 0.0
            || s.height <= 0.0
            || s.climb < 0.0
            || !(0.0..90.0).contains(&s.slope)
        {
            return Err(format!("a walk map needs sizes above 0 and a slope under 90 degrees, got {s:?}"));
        }
        let span = |lo: f32, hi: f32| ((hi - lo) / s.cell).ceil().max(1.0);
        let (wx, wz) = (span(area.min.x, area.max.x), span(area.min.z, area.max.z));
        if wx > MAX_COLUMNS as f32 || wz > MAX_COLUMNS as f32 {
            return Err(format!(
                "the walk map would be {wx} x {wz} columns, more than {MAX_COLUMNS} a side: use a bigger cell"
            ));
        }
        let cols = (wx as u32, wz as u32);
        let tiles_x = cols.0.div_ceil(TILE);
        let tiles = (tiles_x * cols.1.div_ceil(TILE)) as usize;
        let empty = Tile { starts: vec![0; (TILE * TILE + 1) as usize], cells: Vec::new() };
        let mut map = WalkMap {
            settings,
            origin: (area.min.x, area.min.z),
            cols,
            tiles_x,
            tiles: vec![empty; tiles],
            regions: super::regions::Regions::new(tiles),
            scratch: Default::default(),
        };
        map.rebuild_columns((0, 0), (cols.0, cols.1), source);
        // Now, not at the first question: flooding a whole map is the slow part.
        map.fresh_regions();
        Ok(map)
    }

    /// Makes the columns under `area` (grown by the radius and a cell, so
    /// cells near a moved solid see it) again; returns how many columns.
    pub fn rebuild(&mut self, area: &Aabb, source: &dyn Source) -> usize {
        let grow = self.settings.radius + self.settings.cell;
        let c = self.settings.cell;
        let col = |v: f32, o: f32, most: u32| (((v - o) / c).floor().max(0.0) as u32).min(most);
        let from =
            (col(area.min.x - grow, self.origin.0, self.cols.0), col(area.min.z - grow, self.origin.1, self.cols.1));
        let to = (
            col(area.max.x + grow, self.origin.0, self.cols.0 - 1) + 1,
            col(area.max.z + grow, self.origin.1, self.cols.1 - 1) + 1,
        );
        if from.0 >= to.0 || from.1 >= to.1 {
            return 0;
        }
        self.rebuild_columns(from, to, source);
        ((to.0 - from.0) * (to.1 - from.1)) as usize
    }

    /// Makes columns x in from.0..to.0, z in from.1..to.1 again, tile by tile.
    fn rebuild_columns(&mut self, from: (u32, u32), to: (u32, u32), source: &dyn Source) {
        let s = self.settings;
        let walkable = crate::control::walk::walkable(s.slope);
        let mut shapes = Vec::new();
        let mut bounded = Vec::new();
        let mut scratch = Scratch::default();
        let mut next = Vec::new();
        let mut starts = vec![0u16; (TILE * TILE + 1) as usize];
        for tz in from.1 / TILE..to.1.div_ceil(TILE) {
            for tx in from.0 / TILE..to.0.div_ceil(TILE) {
                let x0 = (tx * TILE).max(from.0);
                let x1 = ((tx + 1) * TILE).min(to.0);
                let z0 = (tz * TILE).max(from.1);
                let z1 = ((tz + 1) * TILE).min(to.1);
                let (lo, hi) = (self.centre((x0, z0), -REACH_Y), self.centre((x1 - 1, z1 - 1), REACH_Y));
                let r = Vec3::new(s.radius + s.cell, 0.0, s.radius + s.cell);
                source.near(&Aabb::new(lo - r, hi + r), &mut shapes);
                let tile = (tz * self.tiles_x + tx) as usize;
                self.regions.touch((tx, tz), self.tiles_x);
                bounded.clear();
                bounded.extend(shapes.iter().map(|&(slot, shape)| (slot, shape, shape.bounds())));
                next.clear();
                for local in 0..TILE * TILE {
                    let (x, z) = (tx * TILE + local % TILE, tz * TILE + local / TILE);
                    let i = local as usize;
                    starts[i] = next.len() as u16;
                    if (x0..x1).contains(&x) && (z0..z1).contains(&z) {
                        let p = self.centre((x, z), 0.0);
                        column(&s, walkable, p.x, p.z, &bounded, source, &mut scratch);
                        for c in &mut scratch.cells {
                            c.col = local as u16;
                        }
                        next.extend_from_slice(&scratch.cells);
                    } else {
                        let t = &self.tiles[tile];
                        next.extend_from_slice(&t.cells[t.starts[i] as usize..t.starts[i + 1] as usize]);
                    }
                }
                starts[(TILE * TILE) as usize] = next.len() as u16;
                let t = &mut self.tiles[tile];
                std::mem::swap(&mut t.cells, &mut next);
                std::mem::swap(&mut t.starts, &mut starts);
            }
        }
    }
}
