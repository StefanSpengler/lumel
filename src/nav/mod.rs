//! The walk map and route questions: where a walker of one size can stand,
//! and the way from one place to another around what is in the way. The
//! map is built from the world's solid shapes; nothing here knows about
//! objects, scripts or the step (`game::walkmap` connects it).
//!
//! # How the map is made
//!
//! The ground is cut into square columns `cell` metres wide (x and z). In
//! each column, every solid's top surface under the column's centre is a
//! candidate floor if it is flat enough (`slope`); it is a walkable *cell*
//! if an upright capsule of the walker's `radius`, from `climb` above that
//! floor to `height` above it, overlaps no solid. That one test keeps cells
//! away from walls by the radius, out of low gaps, and off floors buried in
//! other solids. A column keeps at most [`LAYERS`] cells (floors above each
//! other), lowest first. Two cells in side-by-side columns connect when
//! their floors differ by at most `climb`; a diagonal step needs both
//! straight neighbours connected too, so no route cuts a corner.
//!
//! Columns are grouped in square tiles of [`TILE`] a side, each holding its
//! own cells, so rebuilding a small area (a moved blocker) redoes only the
//! columns there ([`WalkMap::rebuild`]). A cell's number (node id) is its
//! tile times 4096 plus its place in the tile: ties in every search go to
//! the lower number.
//!
//! # How a route is found
//!
//! A* over the cells with whole-number costs (10 a straight step, 14 a
//! diagonal one, each times the cost of the cell stepped onto), the octile
//! distance weighted by 1.5 as the estimate (a route costs at most 1.5
//! times the cheapest, in practice about the same, and a long one looks at
//! tens of times fewer cells), and ties broken by node id: the same question
//! gives the same answer on any machine. The search stops after
//! [`MAX_NODES`] cells and returns the way to the cell it got nearest the
//! goal (a partial route). A goal no route reaches (another *region*:
//! cells not connected) is replaced by the nearest cell of the start's
//! region before searching, so asking for an unreachable place costs no
//! more than a near one. Regions don't know a question's own avoid, so a
//! goal only that cuts off gets a search of a quarter of the cap (the full
//! cap only if nothing was avoided). The cell path is then straightened: a point is
//! dropped while the straight line past it crosses only connected cells no
//! dearer than the ones it replaces (`smooth.rs`).
//!
//! Files: `mod.rs` (Settings, Cell, WalkMap: columns, tiles, lookups),
//! `build.rs` (the columns' cells from solid shapes; [`Source`]),
//! `regions.rs` (which cells connect, updated tile by tile), `route.rs`
//! (the nearest cell to a point, A*), `smooth.rs`
//! (line of sight over cells, straightening), `tests.rs`.

mod build;
mod regions;
mod route;
mod smooth;
#[cfg(test)]
mod tests;

pub use build::Source;
pub use route::Route;

use crate::math::Vec3;

/// Columns a tile has along each side.
pub const TILE: u32 = 32;
/// Cells a column keeps at most (floors above each other).
pub const LAYERS: usize = 4;
/// Cells a route search looks at before it gives the best way so far.
pub const MAX_NODES: usize = 65_536;
/// Columns a map may have along each side.
pub const MAX_COLUMNS: u32 = 4096;
/// How far from a point [`WalkMap::closest`] looks for a cell, in metres.
pub const MAX_SNAP: f32 = 8.0;

/// The walker the map is made for, and how fine it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The walker's radius, metres: cells keep this far from walls.
    pub radius: f32,
    /// Its height, metres: the room it needs above a floor.
    pub height: f32,
    /// The highest step it walks up, metres.
    pub climb: f32,
    /// The steepest floor it walks on, degrees.
    pub slope: f32,
    /// The side of a column, metres.
    pub cell: f32,
}

impl Default for Settings {
    /// The player's own walking body: radius 0.35, 1.8 tall, steps of 0.3,
    /// slopes to 45 degrees; columns of 0.25 m (a route keeps within half a
    /// cell of walls it passes, inside the radius' room).
    fn default() -> Self {
        Settings { radius: 0.35, height: 1.8, climb: 0.3, slope: 45.0, cell: 0.25 }
    }
}

/// One place a walker can stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// The floor's height.
    pub y: f32,
    /// What stepping onto it costs (1 is plain ground).
    pub cost: u8,
    /// Its column inside the tile (x + z * TILE).
    col: u16,
    /// The slot of the solid it stands on.
    pub owner: u32,
}

/// A tile's columns and their cells.
#[derive(Clone, Debug, Default)]
struct Tile {
    /// Where each column's cells start in `cells` (one more at the end).
    starts: Vec<u16>,
    cells: Vec<Cell>,
}

/// The walk map. See the module doc.
#[derive(Clone, Debug)]
pub struct WalkMap {
    pub settings: Settings,
    /// The corner of column (0, 0), smallest x and z.
    origin: (f32, f32),
    /// Columns along x and z.
    cols: (u32, u32),
    /// Tiles along x.
    tiles_x: u32,
    tiles: Vec<Tile>,
    /// Which cells connect (`regions.rs`), made again where a rebuild touched when a question needs them.
    regions: regions::Regions,
    scratch: route::Scratch,
}

impl WalkMap {
    /// Columns along x and z.
    pub fn columns(&self) -> (u32, u32) {
        self.cols
    }

    /// How many cells it has.
    pub fn cell_count(&self) -> usize {
        self.tiles.iter().map(|t| t.cells.len()).sum()
    }

    /// The column a point is over, if the map covers it.
    pub fn column_of(&self, p: Vec3) -> Option<(u32, u32)> {
        let c = self.settings.cell;
        let (fx, fz) = ((p.x - self.origin.0) / c, (p.z - self.origin.1) / c);
        let inside = fx >= 0.0 && fz >= 0.0 && fx < self.cols.0 as f32 && fz < self.cols.1 as f32;
        inside.then_some((fx as u32, fz as u32))
    }

    /// The centre of column (x, z) at height `y`.
    pub fn centre(&self, (x, z): (u32, u32), y: f32) -> Vec3 {
        let c = self.settings.cell;
        Vec3::new(self.origin.0 + (x as f32 + 0.5) * c, y, self.origin.1 + (z as f32 + 0.5) * c)
    }

    /// The tile index and the column inside it of column (x, z).
    fn place(&self, (x, z): (u32, u32)) -> (usize, usize) {
        let tile = (z / TILE) * self.tiles_x + x / TILE;
        (tile as usize, ((x % TILE) + (z % TILE) * TILE) as usize)
    }

    /// The node ids of column (x, z)'s cells, lowest first.
    pub fn column(&self, at: (u32, u32)) -> std::ops::Range<u32> {
        let (tile, col) = self.place(at);
        let t = &self.tiles[tile];
        let base = tile as u32 * 4096;
        base + t.starts[col] as u32..base + t.starts[col + 1] as u32
    }

    /// The cell with node id `node`.
    pub fn cell(&self, node: u32) -> &Cell {
        &self.tiles[(node / 4096) as usize].cells[(node % 4096) as usize]
    }

    /// The column (x, z) of node `node`.
    pub fn column_at(&self, node: u32) -> (u32, u32) {
        let tile = node / 4096;
        let col = self.cell(node).col as u32;
        ((tile % self.tiles_x) * TILE + col % TILE, (tile / self.tiles_x) * TILE + col / TILE)
    }

    /// Where a walker stands on node `node`: its column's centre on its floor.
    pub fn point(&self, node: u32) -> Vec3 {
        self.centre(self.column_at(node), self.cell(node).y)
    }

    /// The cell of column `at` a walker on a floor at height `y` steps onto
    /// (within `climb`, the nearest; ties to the lower), if any.
    pub fn step_to(&self, at: (u32, u32), y: f32) -> Option<u32> {
        let climb = self.settings.climb;
        let mut best: Option<(f32, u32)> = None;
        for n in self.column(at) {
            let d = (self.cell(n).y - y).abs();
            if d <= climb && best.map_or(true, |(b, _)| d < b) {
                best = Some((d, n));
            }
        }
        best.map(|(_, n)| n)
    }

    /// The neighbour column of `at` one step along (dx, dz), if the map has it.
    pub fn beside(&self, (x, z): (u32, u32), (dx, dz): (i32, i32)) -> Option<(u32, u32)> {
        let (nx, nz) = (x as i64 + dx as i64, z as i64 + dz as i64);
        let inside = nx >= 0 && nz >= 0 && nx < self.cols.0 as i64 && nz < self.cols.1 as i64;
        inside.then_some((nx as u32, nz as u32))
    }

    /// Every cell as (node, point, cost), by node id: for drawing the map.
    pub fn cells(&self) -> impl Iterator<Item = (u32, Vec3, u8)> + '_ {
        self.tiles.iter().enumerate().flat_map(move |(t, tile)| {
            (0..tile.cells.len()).map(move |i| {
                let n = t as u32 * 4096 + i as u32;
                (n, self.point(n), tile.cells[i].cost)
            })
        })
    }
}
