//! Route questions on the walk map: regions (which cells connect at all),
//! the cell nearest a point, and A* with whole-number costs and a cap (the
//! module doc says how). Everything breaks ties by node id.

use super::{WalkMap, MAX_NODES, MAX_SNAP};
use crate::math::Vec3;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// The eight steps to a neighbour column: four straight, then four diagonal.
pub(super) const STEPS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

/// A search's notes on one cell: the search that wrote them, the cost so far, where it came from.
#[derive(Clone, Copy, Debug, Default)]
struct Note {
    search: u32,
    cost: u32,
    from: u32,
    done: bool,
}

/// What searches write on cells, kept between them (only tiles a search reached get any).
#[derive(Clone, Debug, Default)]
pub(super) struct Scratch {
    search: u32,
    notes: Vec<Vec<Note>>,
}

/// A route: its points (the first where the walker starts, the last where it
/// ends), whether it ends at the goal's cell, and how many cells the search looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Route {
    pub points: Vec<Vec3>,
    pub reached: bool,
    pub looked: usize,
}

impl WalkMap {
    /// The cells a walker at `node` steps to, as (neighbour, step cost before the cell's own cost).
    pub(super) fn neighbours(&self, node: u32, out: &mut Vec<(u32, u32)>) {
        out.clear();
        let (at, y) = (self.column_at(node), self.cell(node).y);
        let mut straight = [None; 4];
        for (i, &step) in STEPS.iter().enumerate() {
            let Some(col) = self.beside(at, step) else { continue };
            if i >= 4 {
                // Diagonal: both straight neighbours on its way must connect.
                let (a, b) = ((step.0, 0), (0, step.1));
                let index = |s: (i32, i32)| STEPS.iter().position(|&t| t == s).expect("a straight step");
                if straight[index(a)].is_none() || straight[index(b)].is_none() {
                    continue;
                }
            }
            if let Some(n) = self.step_to(col, y) {
                if i < 4 {
                    straight[i] = Some(n);
                }
                out.push((n, if i < 4 { 10 } else { 14 }));
            }
        }
    }

    /// Each cell's region (cells that connect share one), worked out once
    /// after a build or rebuild, by flooding from each cell in node order.
    pub(super) fn regions(&mut self) -> &Vec<Vec<u32>> {
        if self.regions.is_none() {
            let mut regions: Vec<Vec<u32>> = self.tiles.iter().map(|t| vec![u32::MAX; t.cells.len()]).collect();
            let (mut next, mut queue, mut around) = (0u32, Vec::new(), Vec::new());
            for t in 0..self.tiles.len() {
                for i in 0..self.tiles[t].cells.len() {
                    if regions[t][i] != u32::MAX {
                        continue;
                    }
                    regions[t][i] = next;
                    queue.push(t as u32 * 4096 + i as u32);
                    while let Some(n) = queue.pop() {
                        self.neighbours(n, &mut around);
                        for &(m, _) in around.iter() {
                            let r = &mut regions[(m / 4096) as usize][(m % 4096) as usize];
                            if *r == u32::MAX {
                                *r = next;
                                queue.push(m);
                            }
                        }
                    }
                    next += 1;
                }
            }
            self.regions = Some(regions);
        }
        self.regions.as_ref().expect("made above")
    }

    /// The region of `node`.
    pub fn region(&mut self, node: u32) -> u32 {
        self.regions()[(node / 4096) as usize][(node % 4096) as usize]
    }

    /// The cell nearest `p` (a point on the ground, or up to `height` above
    /// it) within [`MAX_SNAP`] metres, among cells `keep` accepts.
    pub fn closest_where(&self, p: Vec3, keep: &dyn Fn(u32) -> bool) -> Option<u32> {
        let c = self.settings.cell;
        let (fx, fz) = ((p.x - self.origin.0) / c, (p.z - self.origin.1) / c);
        let (cx, cz) = (fx.floor() as i64, fz.floor() as i64);
        let rings = (MAX_SNAP / c).ceil() as i64;
        let (climb, height) = (self.settings.climb, self.settings.height);
        let mut best: Option<(f32, u32)> = None;
        for ring in 0..=rings {
            // Every cell of a later ring is at least this far away.
            let near = ((ring - 1).max(0) as f32 * c).powi(2);
            if best.is_some_and(|(d, _)| d < near) {
                break;
            }
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs() != ring && dz.abs() != ring {
                        continue;
                    }
                    let (x, z) = (cx + dx, cz + dz);
                    if x < 0 || z < 0 || x >= self.cols.0 as i64 || z >= self.cols.1 as i64 {
                        continue;
                    }
                    for n in self.column((x as u32, z as u32)).filter(|&n| keep(n)) {
                        let q = self.point(n);
                        let below = p.y - q.y;
                        // Standing on it with the point at most `height` up: no height to pay.
                        let dy = if below >= -climb && below <= height {
                            0.0
                        } else if below > height {
                            below - height
                        } else {
                            -below * 4.0
                        };
                        let d = (q.x - p.x).powi(2) + (q.z - p.z).powi(2) + dy * dy;
                        if best.map_or(true, |(b, m)| d < b || d == b && n < m) {
                            best = Some((d, n));
                        }
                    }
                }
            }
        }
        best.filter(|&(d, _)| d <= MAX_SNAP * MAX_SNAP).map(|(_, n)| n)
    }

    /// The cell nearest `p` (see [`WalkMap::closest_where`]).
    pub fn closest(&self, p: Vec3) -> Option<u32> {
        self.closest_where(p, &|_| true)
    }

    /// The cells from `start` towards `goal` (both included), A* within
    /// [`MAX_NODES`] cells, never onto a floor of a slot `avoid` names; if the goal is
    /// not reached, the way to the cell nearest it. Also how many it looked at.
    pub(super) fn search(&mut self, start: u32, goal: u32, avoid: &dyn Fn(u32) -> bool) -> (Vec<u32>, bool, usize) {
        self.search_within(start, goal, avoid, MAX_NODES)
    }

    /// [`WalkMap::search`] looking at no more than `cap` cells.
    pub(super) fn search_within(
        &mut self,
        start: u32,
        goal: u32,
        avoid: &dyn Fn(u32) -> bool,
        cap: usize,
    ) -> (Vec<u32>, bool, usize) {
        let s = &mut self.scratch;
        s.search = s.search.wrapping_add(1);
        if s.search == 0 {
            s.notes.iter_mut().for_each(Vec::clear);
            s.search = 1;
        }
        let search = s.search;
        if s.notes.len() < self.tiles.len() {
            s.notes.resize(self.tiles.len(), Vec::new());
        }
        let goal_at = self.column_at(goal);
        let guess = |m: &WalkMap, n: u32| {
            let (x, z) = m.column_at(n);
            let (dx, dz) = (x.abs_diff(goal_at.0), z.abs_diff(goal_at.1));
            10 * dx.max(dz) + 4 * dx.min(dz)
        };
        let mut open = BinaryHeap::new();
        self.note(start, Note { search, cost: 0, from: u32::MAX, done: false });
        open.push(Reverse((guess(self, start), start)));
        let (mut best, mut best_guess, mut looked, mut around) = (start, u32::MAX, 0usize, Vec::new());
        while let Some(Reverse((_, n))) = open.pop() {
            let note = self.read(n);
            if note.done {
                continue;
            }
            self.write(n).done = true;
            looked += 1;
            let h = guess(self, n);
            if h < best_guess || h == best_guess && n < best {
                (best, best_guess) = (n, h);
            }
            if n == goal || looked >= cap {
                break;
            }
            self.neighbours(n, &mut around);
            for &(m, step) in &around {
                if avoid(self.cell(m).owner) {
                    continue;
                }
                let cost = note.cost + step * self.cell(m).cost as u32;
                let old = self.read(m);
                if old.search == search && (old.done || old.cost <= cost) {
                    continue;
                }
                self.note(m, Note { search, cost, from: n, done: false });
                open.push(Reverse((cost + guess(self, m), m)));
            }
        }
        let mut path = vec![best];
        while let Some(&n) = path.last().filter(|&&n| n != start) {
            path.push(self.read(n).from);
        }
        path.reverse();
        (path, best == goal, looked)
    }

    /// This search's note on `n` (a blank one if it has none).
    fn read(&self, n: u32) -> Note {
        let notes = &self.scratch.notes[(n / 4096) as usize];
        notes.get((n % 4096) as usize).copied().filter(|x| x.search == self.scratch.search).unwrap_or_default()
    }

    fn note(&mut self, n: u32, note: Note) {
        *self.write(n) = note;
    }

    fn write(&mut self, n: u32) -> &mut Note {
        let (t, i) = ((n / 4096) as usize, (n % 4096) as usize);
        let notes = &mut self.scratch.notes[t];
        if notes.len() < self.tiles[t].cells.len() {
            notes.resize(self.tiles[t].cells.len(), Note::default());
        }
        &mut notes[i]
    }

    /// The route from `from` to `to` for a walker that must not step on
    /// floors of the slots `avoid` names (see the module doc); no points
    /// when `from` is not on the map.
    pub fn route(&mut self, from: Vec3, to: Vec3, avoid: &dyn Fn(u32) -> bool) -> Route {
        let Some(start) = self.closest_where(from, &|n| !avoid(self.cell(n).owner)) else { return Route::default() };
        let region = self.region(start);
        let regions = self.regions.take().expect("worked out above");
        let region_of = |n: u32| regions[(n / 4096) as usize][(n % 4096) as usize];
        let near_goal = self.closest_where(to, &|n| !avoid(self.cell(n).owner));
        let goal = near_goal.filter(|&g| region_of(g) == region);
        // Unreachable: the nearest cell of the start's region instead; if none is
        // within reach of the goal, the way a shorter search gets towards it.
        let target = goal.or_else(|| self.closest_where(to, &|n| !avoid(self.cell(n).owner) && region_of(n) == region));
        self.regions = Some(regions);
        let (path, reached, looked) = match (target, near_goal) {
            (Some(t), _) => self.search(start, t, avoid),
            (None, Some(g)) => self.search_within(start, g, avoid, MAX_NODES / 16),
            (None, None) => (vec![start], false, 1),
        };
        let reached = reached && goal.is_some();
        let points = self.straighten(&path, avoid);
        Route { points, reached, looked }
    }

    /// Whether a walker standing at `from` can walk to `to` (both on the map, in one region).
    pub fn reachable(&mut self, from: Vec3, to: Vec3) -> bool {
        match (self.closest(from), self.closest(to)) {
            (Some(a), Some(b)) => self.region(a) == self.region(b),
            _ => false,
        }
    }
}
