//! Regions: which cells connect at all (a route can only reach cells of
//! its start's region). Kept cheap to update: each tile floods its own
//! cells into *parts*, notes which cells of other tiles its cells step to,
//! and parts joined that way are merged into regions (union-find over the
//! parts, a few per tile). A rebuild marks only the tiles it touched and
//! their neighbours (whose notes name its cells) to be flooded again; the
//! merge is redone over every tile's notes, which is small.

use super::WalkMap;

/// The regions of a map's cells. See the module doc.
#[derive(Clone, Debug, Default)]
pub(super) struct Regions {
    /// Per tile: each cell's part inside the tile.
    local: Vec<Vec<u16>>,
    /// Per tile: how many parts it has.
    parts: Vec<u16>,
    /// Per tile: (a part of it, a cell of another tile one of its cells steps to).
    edges: Vec<Vec<(u16, u32)>>,
    /// Per tile: whether it must be flooded again.
    stale: Vec<bool>,
    /// Per tile: the number of its first part among all parts.
    first: Vec<u32>,
    /// Each part's region (the lowest part number joined to it).
    root: Vec<u32>,
}

impl Regions {
    /// Regions for `tiles` tiles, all to be worked out.
    pub(super) fn new(tiles: usize) -> Regions {
        Regions {
            local: vec![Vec::new(); tiles],
            parts: vec![0; tiles],
            edges: vec![Vec::new(); tiles],
            stale: vec![true; tiles],
            first: Vec::new(),
            root: Vec::new(),
        }
    }

    /// Marks tile (tx, tz) and the tiles round it to be flooded again.
    pub(super) fn touch(&mut self, (tx, tz): (u32, u32), tiles_x: u32) {
        let tiles_z = self.stale.len() as u32 / tiles_x;
        for z in tz.saturating_sub(1)..(tz + 2).min(tiles_z) {
            for x in tx.saturating_sub(1)..(tx + 2).min(tiles_x) {
                self.stale[(z * tiles_x + x) as usize] = true;
            }
        }
    }

    /// The region of `node` (the regions must be fresh: [`WalkMap::fresh_regions`]).
    pub(super) fn of(&self, node: u32) -> u32 {
        let (t, i) = ((node / 4096) as usize, (node % 4096) as usize);
        self.root[(self.first[t] + self.local[t][i] as u32) as usize]
    }
}

impl WalkMap {
    /// Floods the stale tiles again and merges the parts, if any tile was stale.
    pub(super) fn fresh_regions(&mut self) {
        let mut r = std::mem::take(&mut self.regions);
        if !r.stale.iter().any(|&s| s) {
            self.regions = r;
            return;
        }
        let (mut queue, mut around) = (Vec::new(), Vec::new());
        for t in 0..self.tiles.len() {
            if !std::mem::take(&mut r.stale[t]) {
                continue;
            }
            let count = self.tiles[t].cells.len();
            let (mut local, mut edges, mut parts) = (vec![u16::MAX; count], Vec::new(), 0u16);
            for i in 0..count {
                if local[i] != u16::MAX {
                    continue;
                }
                local[i] = parts;
                queue.push(i);
                while let Some(c) = queue.pop() {
                    self.neighbours((t * 4096 + c) as u32, &mut around);
                    for &(m, _) in &around {
                        let (mt, mi) = ((m / 4096) as usize, (m % 4096) as usize);
                        if mt != t {
                            edges.push((parts, m));
                        } else if local[mi] == u16::MAX {
                            local[mi] = parts;
                            queue.push(mi);
                        }
                    }
                }
                parts += 1;
            }
            (r.local[t], r.edges[t], r.parts[t]) = (local, edges, parts);
        }
        // Merge: every part joins the parts its edges reach; the lowest number is the root.
        r.first.clear();
        let mut total = 0u32;
        for &p in &r.parts {
            r.first.push(total);
            total += p as u32;
        }
        let mut root: Vec<u32> = (0..total).collect();
        fn find(root: &mut [u32], mut a: u32) -> u32 {
            while root[a as usize] != a {
                root[a as usize] = root[root[a as usize] as usize];
                a = root[a as usize];
            }
            a
        }
        for t in 0..r.edges.len() {
            for &(part, m) in &r.edges[t] {
                let (mt, mi) = ((m / 4096) as usize, (m % 4096) as usize);
                let a = find(&mut root, r.first[t] + part as u32);
                let b = find(&mut root, r.first[mt] + r.local[mt][mi] as u32);
                let (lo, hi) = (a.min(b), a.max(b));
                root[hi as usize] = lo;
            }
        }
        for i in 0..total {
            root[i as usize] = find(&mut root, i);
        }
        r.root = root;
        self.regions = r;
    }
}
