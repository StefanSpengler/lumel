//! The probe volume: where its probes sit ([`Layout`]), what each holds
//! and how a surface reads them ([`Volume::sample`]). `shaders.hlsl`'s
//! `bounce_fill` is the same lookup in the same order, from the same
//! numbers made into the same tiles (`atlas.rs`; `gpu12/bounce.rs` uploads
//! the numbers, `cs_bounce_atlas` makes the tiles), so both renderers draw
//! the same bounce light.
//!
//! A probe holds the light arriving at it from every side as nine
//! spherical harmonics per color, already turned into irradiance over π
//! (as the sky's light, `ambient`), and how far it sees each way: an 8x8
//! octahedral map of the mean distance and mean squared distance to what
//! its rays met. A surface reads the 8 probes around it (Majercik et al.
//! 2019, "Dynamic Diffuse Global Illumination with Ray-Traced Irradiance
//! Fields"): from a point moved off the surface toward its normal and the
//! eye (`bias`), each probe weighted by where it lies (trilinear), by
//! whether it is in front of the surface (a soft back-face test), and by
//! whether it can see the point (Chebyshev's bound on its distances: a
//! probe behind a wall sees the wall nearer than the point, so it hardly
//! counts and light doesn't leak through). Probes inside geometry (a
//! quarter of their rays met back faces) count nothing. Past the volume's
//! box the lookup fades to the plain sky light over one spacing.

use super::atlas::{Tiles, IRR_TILE};
use crate::math::Vec3;
use crate::scene::{Bounce, MAX_PROBES};

/// Texels along each side of a probe's distance map.
pub const OCT: usize = 8;
/// Floats per probe: nine harmonics times three colors, then 1 if the probe counts (0 inside geometry).
pub const FLOATS: usize = 28;
/// Probes along any one side at most: the card's textures of tiles are that many tiles wide
/// and high (16,384 texels, Direct3D's limit) and that many layers deep.
pub const MAX_SIDE: usize = 16_384 / IRR_TILE;

/// Where the probes sit: a box cut into equal cells, a probe in the middle of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The first probe (the box's low corner plus half a cell).
    pub origin: Vec3,
    /// The cell's size along each axis.
    pub step: Vec3,
    pub counts: [usize; 3],
    /// How far a lookup moves off its surface, metres.
    pub bias: f32,
    /// The farthest distance the maps keep, metres (twice a cell's diagonal).
    pub reach: f32,
}

impl Layout {
    /// The layout `b` asks for; a zero size takes `around` (the opaque
    /// objects' box). `None` when there is nothing to put it round.
    pub fn of(b: &Bounce, around: Option<(Vec3, Vec3)>) -> Option<Layout> {
        let (lo, hi) = if b.size == Vec3::ZERO {
            around?
        } else {
            let half = b.size.max(Vec3::ZERO) * 0.5;
            (b.center - half, b.center + half)
        };
        let size = (hi - lo).max(Vec3::splat(1e-3));
        let mut spacing = b.spacing.max(0.05);
        let counts = loop {
            let n = [size.x, size.y, size.z].map(|s| ((s / spacing).round() as usize).clamp(2, MAX_PROBES));
            if n[0] * n[1] * n[2] <= MAX_PROBES && n.iter().all(|&c| c <= MAX_SIDE) {
                break n;
            }
            spacing *= 1.1;
        };
        let step = Vec3::new(size.x / counts[0] as f32, size.y / counts[1] as f32, size.z / counts[2] as f32);
        Some(Layout {
            origin: lo + step * 0.5,
            step,
            counts,
            bias: b.bias * step.x.min(step.y).min(step.z),
            reach: step.length() * 2.0,
        })
    }

    pub fn count(&self) -> usize {
        self.counts[0] * self.counts[1] * self.counts[2]
    }

    /// Probe `i`'s grid place (x fastest, then y, then z).
    pub fn cell(&self, i: usize) -> [usize; 3] {
        let [nx, ny, _] = self.counts;
        [i % nx, i / nx % ny, i / (nx * ny)]
    }

    pub fn position(&self, [x, y, z]: [usize; 3]) -> Vec3 {
        self.origin + self.step * Vec3::new(x as f32, y as f32, z as f32)
    }
}

/// A unit direction onto the octahedron's square, -1 to 1 each way (y is up: the upper half in the middle).
pub fn oct_encode(d: Vec3) -> (f32, f32) {
    let s = 1.0 / (d.x.abs() + d.y.abs() + d.z.abs()).max(1e-20);
    let (a, b) = (d.x * s, d.z * s);
    if d.y >= 0.0 {
        (a, b)
    } else {
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        ((1.0 - b.abs()) * sign(a), (1.0 - a.abs()) * sign(b))
    }
}

/// [`oct_encode`] undone.
pub fn oct_decode(a: f32, b: f32) -> Vec3 {
    let y = 1.0 - a.abs() - b.abs();
    let (a, b) = if y >= 0.0 {
        (a, b)
    } else {
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        ((1.0 - b.abs()) * sign(a), (1.0 - a.abs()) * sign(b))
    };
    Vec3::new(a, y, b).normalize()
}

/// The middle of texel `i` of a distance map, as a direction.
pub fn texel_direction(i: usize) -> Vec3 {
    let at = |k: usize| (k as f32 + 0.5) / OCT as f32 * 2.0 - 1.0;
    oct_decode(at(i % OCT), at(i / OCT))
}

/// The probes and what they hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub layout: Layout,
    /// Per probe: [`FLOATS`] numbers (harmonic `k`'s color `c` at `3k + c`, then whether it counts).
    pub light: Vec<[f32; FLOATS]>,
    /// Per probe: its distance map, mean and mean squared, row by row.
    pub depth: Vec<[[f32; 2]; OCT * OCT]>,
    /// Per probe: what a surface reads of it, made from the two above ([`Volume::set`]).
    pub tiles: Vec<Tiles>,
}

/// Float4s before the first probe in the card's copy (`gpu12/bounce.rs`).
pub const HEADER: usize = 5;
/// Float4s per probe there: the [`FLOATS`] numbers.
pub const PROBE_FLOAT4S: usize = FLOATS / 4;

impl Volume {
    /// Every probe of `layout` dark and seeing nothing (counting nothing until traced).
    pub fn dark(layout: Layout) -> Volume {
        let n = layout.count();
        Volume {
            layout,
            light: vec![[0.0; FLOATS]; n],
            depth: vec![[[0.0; 2]; OCT * OCT]; n],
            tiles: vec![Tiles::dark(); n],
        }
    }

    /// The probes of `layout` holding `light` and `depth`.
    pub fn new(layout: Layout, light: Vec<[f32; FLOATS]>, depth: Vec<[[f32; 2]; OCT * OCT]>) -> Volume {
        let tiles = light.iter().zip(&depth).map(|(l, d)| Tiles::of(l, d)).collect();
        Volume { layout, light, depth, tiles }
    }

    /// A volume of `layout` holding `old`'s numbers wherever a probe of it
    /// sits where one of `old`'s sat (the same cell size, the grid moved by
    /// whole cells), the rest dark; and how many were kept.
    pub fn carried(old: &Volume, layout: Layout) -> (Volume, usize) {
        let mut v = Volume::dark(layout);
        let a = &old.layout;
        let (s, t) = ([a.step.x, a.step.y, a.step.z], [layout.step.x, layout.step.y, layout.step.z]);
        let d = layout.origin - a.origin;
        let shift = [d.x / t[0], d.y / t[1], d.z / t[2]];
        let same = (0..3).all(|k| (s[k] - t[k]).abs() <= 1e-4 * t[k] && (shift[k] - shift[k].round()).abs() < 1e-3);
        if !same {
            return (v, 0);
        }
        let shift = shift.map(|c| c.round() as i64);
        let mut kept = 0;
        for i in 0..layout.count() {
            let cell = layout.cell(i);
            let at: [i64; 3] = std::array::from_fn(|k| cell[k] as i64 + shift[k]);
            if (0..3).all(|k| at[k] >= 0 && (at[k] as usize) < a.counts[k]) {
                let j = at[0] as usize + a.counts[0] * (at[1] as usize + a.counts[1] * at[2] as usize);
                v.light[i] = old.light[j];
                v.depth[i] = old.depth[j];
                v.tiles[i] = old.tiles[j].clone();
                kept += 1;
            }
        }
        (v, kept)
    }

    /// Probe `i` now holds `light` and `depth`.
    pub fn set(&mut self, i: usize, light: [f32; FLOATS], depth: [[f32; 2]; OCT * OCT]) {
        self.tiles[i] = Tiles::of(&light, &depth);
        self.light[i] = light;
        self.depth[i] = depth;
    }

    /// The size of the card's two textures of tiles (light and distance, both
    /// alike): texels across and down, and layers. Probe (x, y, z)'s tiles
    /// are tile (x, y) of layer z.
    pub fn atlas_size(&self) -> [usize; 3] {
        let [x, y, z] = self.layout.counts;
        [x * IRR_TILE, y * IRR_TILE, z]
    }

    /// The card's header (`shaders.hlsl`'s `bounce_fill`): the first probe
    /// and 1 (on); one over the cell's size and the bias; the counts; the
    /// cell's size; one over the textures' width and height.
    pub fn header(&self) -> [[f32; 4]; HEADER] {
        let l = &self.layout;
        let (o, s) = (l.origin, l.step);
        let [x, y, z] = l.counts.map(|c| c as f32);
        let [w, h, _] = self.atlas_size().map(|v| v as f32);
        [
            [o.x, o.y, o.z, 1.0],
            [1.0 / s.x, 1.0 / s.y, 1.0 / s.z, l.bias],
            [x, y, z, 0.0],
            [s.x, s.y, s.z, 0.0],
            [1.0 / w, 1.0 / h, 0.0, 0.0],
        ]
    }

    /// The light at `p` on a surface with unit normal `geo` (the shading
    /// normal `n`, a normal map's), seen along the unit `v` toward the eye:
    /// irradiance over π, and how much of it to use (1 inside the box, down
    /// to 0 one spacing outside; the rest is the plain sky light). `None`
    /// outside, or when no probe sees `p`.
    pub fn sample(&self, p: Vec3, geo: Vec3, n: Vec3, v: Vec3) -> Option<(Vec3, f32)> {
        let l = &self.layout;
        let [_, [ix, iy, iz, _], ..] = self.header();
        let biased = p + (geo * 0.3 + v * 0.7) * l.bias;
        let g = (biased - l.origin) * Vec3::new(ix, iy, iz);
        let g = [g.x, g.y, g.z];
        let mut outside = 0.0f32;
        for (k, &c) in l.counts.iter().enumerate() {
            outside = outside.max(-0.5 - g[k]).max(g[k] - (c as f32 - 0.5));
        }
        let keep = (1.0 - outside).min(1.0);
        if keep <= 0.0 {
            return None;
        }
        let base: [usize; 3] = std::array::from_fn(|k| g[k].floor().clamp(0.0, (l.counts[k] - 2) as f32) as usize);
        let t: [f32; 3] = std::array::from_fn(|k| (g[k] - base[k] as f32).clamp(0.0, 1.0));
        // Each probe's light toward `n` from its tile: one filtered read, one color kept.
        let mut sum = Vec3::ZERO;
        let mut total = 0.0f32;
        for corner in 0..8 {
            let off = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let cell: [usize; 3] = std::array::from_fn(|k| base[k] + off[k]);
            let index = cell[0] + l.counts[0] * (cell[1] + l.counts[1] * cell[2]);
            let tiles = &self.tiles[index];
            let [r, g, b, counts] = tiles.light_toward(n);
            if counts <= 0.5 {
                continue;
            }
            let at = l.position(cell);
            let trilinear = (0..3).map(|k| if off[k] == 1 { t[k] } else { 1.0 - t[k] }).product::<f32>().max(0.001);
            let to = at - biased;
            let dist = to.length().max(1e-6);
            let toward = to * (1.0 / dist);
            // In front of the surface counts most; behind it, a little (wrap shading).
            let wrap = (toward.dot(geo) + 1.0) * 0.5;
            let mut w = wrap * wrap + 0.2;
            // Can the probe see the point? Chebyshev's bound on its distances that way.
            let [mean, mean2] = tiles.distance(-toward);
            if dist > mean {
                let variance = (mean * mean - mean2).abs();
                let d = dist - mean;
                let chebyshev = variance / (variance + d * d);
                w *= (chebyshev * chebyshev * chebyshev).max(0.05);
            }
            w = w.max(1e-6);
            // Crush the faint ones, so a probe that barely sees the point adds next to nothing.
            if w < 0.2 {
                w *= w * w * 25.0;
            }
            w *= trilinear;
            sum += Vec3::new(r, g, b) * w;
            total += w;
        }
        if total <= 0.0 {
            return None;
        }
        Some(((sum * (1.0 / total)).max(Vec3::ZERO), keep))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn octahedral_directions_come_back() {
        for i in 0..200 {
            let a = i as f32 * 0.7;
            let d = Vec3::new(a.sin() * (a * 0.3).cos(), (a * 1.3).cos(), a.cos() * (a * 0.5).sin()).normalize();
            let (u, v) = oct_encode(d);
            assert!((oct_decode(u, v) - d).length() < 1e-4, "{d:?}");
        }
        for i in 0..OCT * OCT {
            let d = texel_direction(i);
            let (u, v) = oct_encode(d);
            let back = ((u * 0.5 + 0.5) * OCT as f32) as usize + ((v * 0.5 + 0.5) * OCT as f32) as usize * OCT;
            assert_eq!(back, i);
        }
    }

    #[test]
    fn a_layout_puts_a_probe_in_the_middle_of_each_cell_and_caps_the_count() {
        let b = Bounce { size: Vec3::new(4.0, 2.0, 4.0), spacing: 1.0, ..Bounce::default() };
        let l = Layout::of(&b, None).unwrap();
        assert_eq!(l.counts, [4, 2, 4]);
        assert_eq!(l.position([0, 0, 0]), Vec3::new(-1.5, -0.5, -1.5));
        assert_eq!(l.cell(l.count() - 1), [3, 1, 3]);
        let huge = Bounce { size: Vec3::splat(1000.0), spacing: 0.5, ..Bounce::default() };
        assert!(Layout::of(&huge, None).unwrap().count() <= MAX_PROBES);
        assert!(Layout::of(&Bounce::default(), None).is_none(), "nothing to put it round");
    }

    /// Every probe holding the same light (a constant `e`, open on every side) reads back as `e`.
    fn even(l: Layout, e: f32) -> Volume {
        let mut probe = [0.0; FLOATS];
        probe[..3].copy_from_slice(&[e; 3]);
        probe[27] = 1.0;
        Volume::new(l, vec![probe; l.count()], vec![[[100.0, 10_000.0]; OCT * OCT]; l.count()])
    }

    #[test]
    fn even_light_reads_back_inside_and_fades_out_past_the_box() {
        let b = Bounce { size: Vec3::splat(4.0), ..Bounce::default() };
        let v = even(Layout::of(&b, None).unwrap(), 0.5);
        let up = Vec3::UP;
        let (e, keep) = v.sample(Vec3::new(0.3, 0.2, -0.4), up, up, up).unwrap();
        assert!((e - Vec3::splat(0.5)).length() < 1e-5 && keep == 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let (_, half) = v.sample(Vec3::new(2.5, 0.0, 0.0), x, x, x).unwrap();
        assert!(half > 0.0 && half < 1.0, "{half}");
        assert!(v.sample(Vec3::new(9.0, 0.0, 0.0), up, up, up).is_none());
    }

    #[test]
    fn a_probe_behind_a_wall_hardly_counts() {
        // Two probes along x; the far one's map says a wall stands 0.2 m from it toward the point.
        let b = Bounce { size: Vec3::new(2.0, 1.0, 1.0), spacing: 1.0, bias: 0.0, ..Bounce::default() };
        let l = Layout::of(&b, None).unwrap();
        assert_eq!(l.counts, [2, 2, 2]);
        let mut v = even(l, 1.0);
        for i in 0..l.count() {
            if l.cell(i)[0] == 1 {
                let mut dark = v.light[i];
                dark[..3].copy_from_slice(&[0.0; 3]);
                v.set(i, dark, [[0.2, 0.04]; OCT * OCT]);
            }
        }
        let (e, _) = v.sample(Vec3::new(0.0, 0.0, 0.0), Vec3::UP, Vec3::UP, Vec3::UP).unwrap();
        assert!(e.x > 0.95, "the dark probe behind the wall leaked in: {e:?}");
    }
}
