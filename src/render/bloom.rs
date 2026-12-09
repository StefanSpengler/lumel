//! Bloom: bright light spreads into a soft glow around it, as it does in an
//! eye or a lens. Jimenez's pyramid (Next Generation Post Processing in Call
//! of Duty: Advanced Warfare, SIGGRAPH 2014), with no threshold: every pixel
//! glows a little, so it conserves light and needs no cut-off to tune.
//!
//! 1. Down: the light (halves, pre-exposed) to half size, again and again
//!    ([`level_count`] levels, the smallest about 8 to 16 pixels high), each
//!    with the 13-tap filter: 13 averages of 2x2 pixels around the new
//!    pixel's centre, weighted 1/8 the middle, 1/32 each corner, 1/16 each
//!    edge and 1/8 each of the 4 inner ones. Worked out as half a [1 2 1]
//!    tent over the 2x2 averages on the new grid (`d`) plus half the box
//!    over those half a pixel off it (`e`); a 2x2 average adds each column's
//!    two pixels first. The same sums in the same order as `ps_bloom_down`.
//! 2. Up: from the smallest level, each level becomes
//!    `up * radius + itself * (1 - radius)`, `up` being the level below read
//!    with the tent of bilinear reads (per axis 1, 5, 7, 3 sixteenths:
//!    [`UP`]; down each column first, then across), as the card's blend does
//!    it. The weights add up to 1, so each level keeps the light it had; a
//!    higher radius gives the wide levels more.
//! 3. The first level is blurred, [1 2 1] each way ([`blur`]), and the tone
//!    pass reads that at full size with 2x2 taps, a quarter and three
//!    quarters per axis ([`NEAR`]): the same tent (1 5 7 3 sixteenths) for
//!    4 reads instead of 16, edges repeated before the blur. It mixes it
//!    in: `light * (1 - bloom) + glow * bloom` (`tone`). The glow
//!    holds as much light as the picture (to the edges, where reads stop at
//!    the last pixel), so the mix moves light around and adds none.
//!
//! Fixed taps and weights, no randomness and nothing from earlier frames;
//! levels are float32 here and RGBA16F on the card, a difference far below a
//! level of the picture at any bloom. Bloom 0 skips all of it. Levels are
//! kept a channel at a time, so the sums run four pixels at once (`lanes`),
//! and each band of rows streams down its source once with the last few
//! rows of sums in small buffers that stay in cache.

use super::half;
use super::lanes::{Vec3x4, F4};
use super::parallel::{self, rows_per_band};
use crate::math::Vec3;

/// At most this many levels below the picture.
pub const MAX_LEVELS: usize = 8;

/// Levels below a `width` x `height` view: halving until the smaller side
/// is about 8 to 16 pixels, 1 to [`MAX_LEVELS`] (7 at 1080p, 6 at 720p).
pub fn level_count(width: usize, height: usize) -> usize {
    let small = width.min(height).max(1);
    let log2 = (usize::BITS - 1 - small.leading_zeros()) as usize;
    log2.saturating_sub(3).clamp(1, MAX_LEVELS)
}

/// The size of the level below one of `width` x `height` (odd sizes round up).
pub fn half_size(width: usize, height: usize) -> (usize, usize) {
    (width.div_ceil(2), height.div_ceil(2))
}

/// Upsampling: fine pixel `2j + o` reads coarse pixels `j - 2 + o` to
/// `j + 1 + o` with `UP[o]` (sixteenths, exact in float).
pub const UP: [[f32; 4]; 2] =
    [[1.0 / 16.0, 5.0 / 16.0, 7.0 / 16.0, 3.0 / 16.0], [3.0 / 16.0, 7.0 / 16.0, 5.0 / 16.0, 1.0 / 16.0]];

/// Three channels of something.
type Rgb<T> = [T; 3];

#[derive(Default)]
struct Level {
    width: usize,
    height: usize,
    /// Red, green and blue, row by row.
    px: Rgb<Vec<f32>>,
}

/// One view's pyramid, kept between frames so its buffers are reused.
#[derive(Default)]
pub struct Bloom {
    levels: Vec<Level>,
    /// The first level after step 2, blurred for step 3 ([`blur`]).
    blurred: Level,
}

impl Bloom {
    /// Builds the glow of `hdr` (`width` x `height` pixels of halves) with
    /// `radius`: steps 1 and 2 of the module doc.
    pub fn build(&mut self, hdr: &[u64], (width, height): (usize, usize), radius: f32, threads: usize) {
        assert_eq!(hdr.len(), width * height, "bloom: the light has the wrong size");
        let n = level_count(width, height);
        self.levels.resize_with(n, Level::default);
        // A thread per 32768 pixels at most: the small levels cost less than
        // waking threads (the same pixels for any count).
        let threads_for = |pixels: usize| threads.min(pixels.div_ceil(1 << 15)).max(1);
        let (mut w, mut h) = (width, height);
        for k in 0..n {
            let (done, rest) = self.levels.split_at_mut(k);
            let level = &mut rest[0];
            (level.width, level.height) = half_size(w, h);
            for c in &mut level.px {
                c.resize(level.width * level.height, 0.0);
            }
            let source = match done.last() {
                None => Source::Halves(hdr),
                Some(fine) => Source::Floats(&fine.px),
            };
            let t = threads_for(level.width * level.height);
            down(source, (w, h), level, t);
            (w, h) = (level.width, level.height);
        }
        for k in (0..n - 1).rev() {
            let (fine, coarse) = self.levels.split_at_mut(k + 1);
            let t = threads_for(fine[k].width * fine[k].height);
            up(&coarse[0], &mut fine[k], radius, t);
        }
        blur(&self.levels[0], &mut self.blurred, threads_for(self.levels[0].width * self.levels[0].height));
    }

    /// Readies `row` with row `y` of the glow at full size: step 3's read
    /// of the blurred first level; then [`GlowRow::quad`] gives it four pixels at a time.
    pub fn row(&self, y: usize, row: &mut GlowRow) {
        row.columns(&self.blurred, y);
    }

    /// Step 3's read at one full-size pixel `(x, y)`: [`GlowRow::quad`]'s
    /// sums in its order (each column down, then across), for the lens
    /// (`lens`), which reads the glow where it reads the light.
    pub fn at(&self, x: usize, y: usize) -> Vec3 {
        let l = &self.blurred;
        let (first_x, wx) = taps(x);
        let (first_y, wy) = taps(y);
        let row = |t: isize| (first_y + t).clamp(0, l.height as isize - 1) as usize * l.width;
        let col = |t: isize| (first_x + t).clamp(0, l.width as isize - 1) as usize;
        let [r, g, b] = l.px.each_ref().map(|px| {
            let column = |i: isize| px[row(0) + col(i)] * wy[0] + px[row(1) + col(i)] * wy[1];
            column(0) * wx[0] + column(1) * wx[1]
        });
        Vec3::new(r, g, b)
    }

    /// The first level: its size and pixel `(x, y)` (for tests).
    pub fn first(&self) -> (usize, usize, impl Fn(usize, usize) -> Vec3 + '_) {
        let l = &self.levels[0];
        (l.width, l.height, move |x, y| {
            let i = y * l.width + x;
            Vec3::new(l.px[0][i], l.px[1][i], l.px[2][i])
        })
    }
}

/// One fine row's vertical taps of the blurred first level, per channel,
/// with the edge column repeated once on the left and three times on the
/// right, so the horizontal taps need no clamping.
#[derive(Default)]
pub struct GlowRow {
    columns: Rgb<Vec<f32>>,
}

impl GlowRow {
    /// The vertical taps of `blurred` for fine row `y`.
    fn columns(&mut self, blurred: &Level, y: usize) {
        let (cw, ch) = (blurred.width, blurred.height);
        let (first, w) = taps(y);
        let at = |t: isize| (first + t).clamp(0, ch as isize - 1) as usize * cw;
        let (top, bottom) = (at(0), at(1));
        let (near, far) = (F4::splat(w[0]), F4::splat(w[1]));
        for (out, px) in self.columns.iter_mut().zip(&blurred.px) {
            out.resize(1 + cw + 3, 0.0);
            let (a, b) = (&px[top..top + cw], &px[bottom..bottom + cw]);
            let dst = &mut out[1..1 + cw];
            let quads = cw / 4 * 4;
            for i in (0..quads).step_by(4) {
                let load = |s: &[f32]| F4::load(s[i..i + 4].try_into().expect("four"));
                dst[i..i + 4].copy_from_slice(&(load(a) * near + load(b) * far).to_array());
            }
            for i in quads..cw {
                dst[i] = a[i] * w[0] + b[i] * w[1];
            }
            let (l, r) = (out[1], out[cw]);
            out[0] = l;
            out[1 + cw..].fill(r);
        }
    }

    /// Fine pixels `4q` to `4q + 3` of the row: the horizontal taps (lanes
    /// past the row's end hold something, never read out).
    #[inline(always)]
    pub fn quad(&self, q: usize) -> Vec3x4 {
        // Pixel 4q + k reads blurred 2q - 1 + (k + 1) / 2 and the next; padded index = blurred + 1.
        let [r, g, b] = self.columns.each_ref().map(|c| {
            let s = &c[2 * q..2 * q + 4];
            let a = F4::new([s[0], s[1], s[1], s[2]]);
            let b = F4::new([s[1], s[2], s[2], s[3]]);
            let w = |k: usize| F4::new([NEAR[0][k], NEAR[1][k], NEAR[0][k], NEAR[1][k]]);
            a * w(0) + b * w(1)
        });
        Vec3x4 { x: r, y: g, z: b }
    }
}

/// Step 3's taps: fine pixel `2j + o` reads blurred pixels `j - 1 + o` and
/// `j + o` with `NEAR[o]` (the tent's 1 5 7 3 sixteenths, once blurred).
const NEAR: [[f32; 2]; 2] = [[0.25, 0.75], [0.75, 0.25]];

/// The first blurred pixel fine pixel `p` reads (before clamping), and its weights.
#[inline(always)]
fn taps(p: usize) -> (isize, &'static [f32; 2]) {
    ((p >> 1) as isize - 1 + (p & 1) as isize, &NEAR[p & 1])
}

/// The first level blurred for step 3: [1 2 1] across each row of three,
/// then down the three rows, in sixteenths, edges repeated (`cs_bloom_last`).
fn blur(level: &Level, out: &mut Level, threads: usize) {
    let (w, h) = (level.width, level.height);
    (out.width, out.height) = (w, h);
    let two = F4::splat(2.0);
    let rows = rows_per_band(h, threads);
    for (o, px) in out.px.iter_mut().zip(&level.px) {
        o.resize(w * h, 0.0);
        // Each row's sums, padded with its edge repeated, so the taps need no clamping.
        let across = |y: usize, sums: &mut Vec<f32>| {
            let row = &px[y * w..(y + 1) * w];
            sums.clear();
            sums.extend((0..w).map(|x| (row[x.saturating_sub(1)] + row[(x + 1).min(w - 1)]) + row[x] * 2.0));
        };
        parallel::run_each(o.chunks_mut(w * rows).enumerate().collect(), threads, |(band, o)| {
            let mut sums = [Vec::new(), Vec::new(), Vec::new()];
            for (i, o) in o.chunks_exact_mut(w).enumerate() {
                let y = band * rows + i;
                for (k, s) in sums.iter_mut().enumerate() {
                    across((y + k).saturating_sub(1).min(h - 1), s);
                }
                let quads = w / 4 * 4;
                for x in (0..quads).step_by(4) {
                    let load = |s: &[f32]| F4::load(s[x..x + 4].try_into().expect("four"));
                    let v = ((load(&sums[0]) + load(&sums[2])) + load(&sums[1]) * two) * F4::splat(1.0 / 16.0);
                    o[x..x + 4].copy_from_slice(&v.to_array());
                }
                for x in quads..w {
                    o[x] = ((sums[0][x] + sums[2][x]) + sums[1][x] * 2.0) * (1.0 / 16.0);
                }
            }
        });
    }
}

/// One fine row's vertical taps of a coarse level for an up pass, per
/// channel, with two columns of the edge repeated on the left and four on
/// the right, so the horizontal taps need no clamping.
#[derive(Default)]
struct TentRow {
    columns: Rgb<Vec<f32>>,
}

const LEFT: usize = 2;
const RIGHT: usize = 4;

impl TentRow {
    /// The vertical taps of `coarse` for fine row `y`.
    fn columns(&mut self, coarse: &Level, y: usize) {
        let (cw, ch) = (coarse.width, coarse.height);
        let (first, w) = tent_taps(y);
        let at = |t: isize| (first + t).clamp(0, ch as isize - 1) as usize * cw;
        let rows = [at(0), at(1), at(2), at(3)];
        for (out, px) in self.columns.iter_mut().zip(&coarse.px) {
            out.resize(LEFT + cw + RIGHT, 0.0);
            let src = rows.map(|r| &px[r..r + cw]);
            let dst = &mut out[LEFT..LEFT + cw];
            let quads = cw / 4 * 4;
            for i in (0..quads).step_by(4) {
                let load = |s: &[f32]| F4::load(s[i..i + 4].try_into().expect("four"));
                let v = tap4(w, load(src[0]), load(src[1]), load(src[2]), load(src[3]));
                dst[i..i + 4].copy_from_slice(&v.to_array());
            }
            for i in quads..cw {
                let one = |s: &[f32]| F4::splat(s[i]);
                dst[i] = tap4(w, one(src[0]), one(src[1]), one(src[2]), one(src[3])).to_array()[0];
            }
            let (l, r) = (out[LEFT], out[LEFT + cw - 1]);
            out[..LEFT].fill(l);
            out[LEFT + cw..].fill(r);
        }
    }
}

/// The horizontal taps of one channel's padded columns for fine pixels `4q..4q + 4`.
#[inline(always)]
fn horizontal(c: &[f32], q: usize) -> F4 {
    // Pixel 4q + k reads coarse 2q - 2 + (k + 1) / 2 ... ; padded index = coarse + LEFT.
    let s = &c[2 * q..2 * q + 6];
    let a = F4::new([s[0], s[1], s[1], s[2]]);
    let b = F4::new([s[1], s[2], s[2], s[3]]);
    let cc = F4::new([s[2], s[3], s[3], s[4]]);
    let d = F4::new([s[3], s[4], s[4], s[5]]);
    let w = |k: usize| F4::new([UP[0][k], UP[1][k], UP[0][k], UP[1][k]]);
    (a * w(0) + b * w(1)) + (cc * w(2) + d * w(3))
}

/// `UP`-style taps over four values, in the card's order.
#[inline(always)]
fn tap4(w: &[f32; 4], a: F4, b: F4, c: F4, d: F4) -> F4 {
    (a * F4::splat(w[0]) + b * F4::splat(w[1])) + (c * F4::splat(w[2]) + d * F4::splat(w[3]))
}

/// The first coarse pixel fine pixel `p` reads in an up pass (before clamping), and its weights.
#[inline(always)]
fn tent_taps(p: usize) -> (isize, &'static [f32; 4]) {
    ((p >> 1) as isize - 2 + (p & 1) as isize, &UP[p & 1])
}

/// What a step down reads: the light as halves, or a level.
#[derive(Clone, Copy)]
enum Source<'a> {
    Halves(&'a [u64]),
    Floats(&'a Rgb<Vec<f32>>),
}

impl Source<'_> {
    /// Row `y` (clamped into 0..height) of a `width`-wide image into `out`.
    fn row(self, y: isize, (width, height): (usize, usize), out: &mut Rgb<Vec<f32>>) {
        let y = y.clamp(0, height as isize - 1) as usize;
        for c in out.iter_mut() {
            c.resize(width, 0.0);
        }
        let span = y * width..(y + 1) * width;
        match self {
            Source::Halves(h) => {
                let [r, g, b] = out;
                // A NaN or infinite pixel (a shading bug) glows not at all:
                // spread, it would blank a square the size of the smallest level.
                let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
                for (((&p, r), g), b) in h[span].iter().zip(r.iter_mut()).zip(g.iter_mut()).zip(b.iter_mut()) {
                    [*r, *g, *b] = half::unpack(p).map(finite);
                }
            }
            Source::Floats(f) => {
                for (o, f) in out.iter_mut().zip(f) {
                    o.copy_from_slice(&f[span.clone()]);
                }
            }
        }
    }
}

/// Four-lane `out[i] = f(i)` over `n` items (the tail one lane at a time, the same bits).
#[inline(always)]
fn each4(out: &mut [f32], f: impl Fn(usize) -> F4) {
    let quads = out.len() / 4 * 4;
    for i in (0..quads).step_by(4) {
        out[i..i + 4].copy_from_slice(&f(i).to_array());
    }
    for (i, o) in out.iter_mut().enumerate().skip(quads) {
        *o = f(i).to_array()[0];
    }
}

/// `F4` of `s[i..i + 4]`; past the end, lane 0 only matters (the tail of [`each4`]).
#[inline(always)]
fn at4(s: &[f32], i: usize) -> F4 {
    match s.get(i..i + 4) {
        Some(q) => F4::load(q.try_into().expect("four")),
        None => F4::splat(s[i]),
    }
}

/// The per-band rows of one step down, per channel.
#[derive(Default)]
struct DownRows {
    /// Two fine rows, and their columns' sums.
    a: Rgb<Vec<f32>>,
    b: Rgb<Vec<f32>>,
    sum: Vec<f32>,
    pairs: Vec<f32>,
    /// The tent across of three rows of `d`, and the pair sums across of two rows of `e`.
    tent: [Rgb<Vec<f32>>; 3],
    edge: [Rgb<Vec<f32>>; 2],
}

impl DownRows {
    /// The 2x2 averages of fine rows `top` and `bottom`, the pair of
    /// columns each takes in `cols`, into `pairs` (`sum` holds the column sums).
    fn pairs(sum: &mut Vec<f32>, pairs: &mut Vec<f32>, (top, bottom): (&[f32], &[f32]), cols: &[(usize, usize)]) {
        sum.resize(top.len(), 0.0);
        each4(sum, |i| at4(top, i) + at4(bottom, i));
        pairs.clear();
        pairs.extend(cols.iter().map(|&(x0, x1)| (sum[x0] + sum[x1]) * 0.25));
    }

    /// Row `out` of the tent across a row of `d` (`(d[x] + d[x + 2]) + d[x + 1] * 2`).
    fn tent_row(d: &[f32], out: &mut Vec<f32>, cw: usize) {
        out.resize(cw, 0.0);
        each4(out, |x| (at4(d, x) + at4(d, x + 2)) + at4(d, x + 1) * F4::splat(2.0));
    }

    /// Row `out` of the pair sums across a row of `e` (`e[x] + e[x + 1]`).
    fn edge_row(e: &[f32], out: &mut Vec<f32>, cw: usize) {
        out.resize(cw, 0.0);
        each4(out, |x| at4(e, x) + at4(e, x + 1));
    }
}

/// Step 1 for one level: `fine` (`fw` x `fh`) into `level`.
fn down(fine: Source, (fw, fh): (usize, usize), level: &mut Level, threads: usize) {
    let (cw, ch) = (level.width, level.height);
    let col = |x: isize| x.clamp(0, fw as isize - 1) as usize;
    // d[c]: coarse column c - 1, fine columns 2c - 2 and 2c - 1; e[c]: the
    // corner at fine column 2c, fine columns 2c - 1 and 2c.
    let d_cols: Vec<(usize, usize)> = (0..cw + 2).map(|c| (col(2 * c as isize - 2), col(2 * c as isize - 1))).collect();
    let e_cols: Vec<(usize, usize)> = (0..cw + 1).map(|c| (col(2 * c as isize - 1), col(2 * c as isize))).collect();
    // Two bands a thread, not the usual four: every band reads four fine rows
    // more to start, and these rows all cost the same.
    let rows = ch.div_ceil(threads.max(1) * 2).max(1);
    let [r, g, b] = &mut level.px;
    let bands: Vec<_> = r.chunks_mut(cw * rows).zip(g.chunks_mut(cw * rows)).zip(b.chunks_mut(cw * rows)).collect();
    parallel::run_each(bands.into_iter().enumerate().collect(), threads, |(band, ((r, g), b))| {
        let y0 = band * rows;
        let out = [r, g, b];
        let mut s = DownRows::default();
        let DownRows { a, b: bb, sum, pairs, tent, edge } = &mut s;
        let row = |y: isize, buf: &mut Rgb<Vec<f32>>| fine.row(y, (fw, fh), buf);
        // A new row of `d` from fine rows `a` and `b` into a tent slot; of `e` into an edge slot.
        let mut put_d = |a: &Rgb<Vec<f32>>, b: &Rgb<Vec<f32>>, tent: &mut Rgb<Vec<f32>>| {
            for c in 0..3 {
                DownRows::pairs(sum, pairs, (&a[c], &b[c]), &d_cols);
                DownRows::tent_row(pairs, &mut tent[c], cw);
            }
        };
        let mut sum2 = Vec::new();
        let mut pairs2 = Vec::new();
        let mut put_e = |a: &Rgb<Vec<f32>>, b: &Rgb<Vec<f32>>, edge: &mut Rgb<Vec<f32>>| {
            for c in 0..3 {
                DownRows::pairs(&mut sum2, &mut pairs2, (&a[c], &b[c]), &e_cols);
                DownRows::edge_row(&pairs2, &mut edge[c], cw);
            }
        };
        // Coarse row j reads fine rows 2j - 2 to 2j + 3: d for coarse rows
        // j - 1, j, j + 1 and e for the corners above and below it.
        let j = y0 as isize;
        let mut c: Rgb<Vec<f32>> = Default::default();
        row(2 * j - 2, a);
        row(2 * j - 1, bb);
        put_d(a, bb, &mut tent[0]);
        row(2 * j, &mut c);
        put_e(bb, &c, &mut edge[0]);
        row(2 * j + 1, a);
        put_d(&c, a, &mut tent[1]);
        row(2 * j + 2, bb);
        put_e(a, bb, &mut edge[1]);
        row(2 * j + 3, &mut c);
        put_d(bb, &c, &mut tent[2]);
        // `c` holds fine row 2j + 3, the last one read.
        let rows_here = out[0].len() / cw;
        for i in 0..rows_here {
            if i > 0 {
                // One row down: fine rows 2j + 2 and 2j + 3 of the new j come in.
                let j = (y0 + i) as isize;
                tent.rotate_left(1);
                edge.rotate_left(1);
                row(2 * j + 2, a);
                put_e(&c, a, &mut edge[1]);
                row(2 * j + 3, &mut c);
                put_d(a, &c, &mut tent[2]);
            }
            for ch in 0..3 {
                let (t0, t1, t2) = (&tent[0][ch], &tent[1][ch], &tent[2][ch]);
                let (e0, e1) = (&edge[0][ch], &edge[1][ch]);
                each4(&mut out[ch][i * cw..(i + 1) * cw], |x| {
                    let tent = ((at4(t0, x) + at4(t2, x)) + at4(t1, x) * F4::splat(2.0)) * F4::splat(1.0 / 16.0);
                    let edge = (at4(e0, x) + at4(e1, x)) * F4::splat(0.125);
                    tent * F4::splat(0.5) + edge
                });
            }
        }
    });
}

/// Step 2 for one level: `fine` becomes `up * radius + fine * (1 - radius)`.
fn up(coarse: &Level, fine: &mut Level, radius: f32, threads: usize) {
    let fw = fine.width;
    let (r, keep) = (F4::splat(radius), F4::splat(1.0 - radius));
    let rows = rows_per_band(fine.height, threads);
    let [pr, pg, pb] = &mut fine.px;
    let bands: Vec<_> = pr.chunks_mut(fw * rows).zip(pg.chunks_mut(fw * rows)).zip(pb.chunks_mut(fw * rows)).collect();
    parallel::run_each(bands.into_iter().enumerate().collect(), threads, |(band, ((pr, pg), pb))| {
        let mut glow = TentRow::default();
        let mut out = [pr, pg, pb];
        for i in 0..out[0].len() / fw {
            glow.columns(coarse, band * rows + i);
            for (c, out) in out.iter_mut().enumerate() {
                let row = &mut out[i * fw..(i + 1) * fw];
                let quads = fw.div_ceil(4);
                for q in 0..quads {
                    let g = horizontal(&glow.columns[c], q);
                    let n = (fw - 4 * q).min(4);
                    let mut o = [0.0; 4];
                    o[..n].copy_from_slice(&row[4 * q..4 * q + n]);
                    let mixed = (g * r + F4::new(o) * keep).to_array();
                    row[4 * q..4 * q + n].copy_from_slice(&mixed[..n]);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halves(px: &[Vec3]) -> Vec<u64> {
        px.iter().map(|&c| half::pack4(Vec3x4::splat(c))[0]).collect()
    }

    fn glow(b: &Bloom, (w, h): (usize, usize)) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(w * h);
        let mut row = GlowRow::default();
        for y in 0..h {
            b.row(y, &mut row);
            out.extend((0..w).map(|x| row.quad(x / 4).lane(x % 4)));
        }
        out
    }

    #[test]
    fn the_blurred_read_is_the_tent_away_from_the_edges() {
        let (w, h) = (61, 37);
        let px: Vec<Vec3> = (0..w * h).map(|i| Vec3::new(((i * 7) % 17) as f32, 0.2, 0.0)).collect();
        let mut b = Bloom::default();
        b.build(&halves(&px), (w, h), 0.7, 2);
        let got = glow(&b, (w, h));
        let mut tent = TentRow::default();
        for y in 4..h - 4 {
            tent.columns(&b.levels[0], y);
            for x in 4..w - 4 {
                let want = horizontal(&tent.columns[0], x / 4).to_array()[x % 4];
                let g = got[y * w + x].x;
                assert!((g - want).abs() <= 1e-5 * want.abs().max(1.0), "({x}, {y}): {g} vs the tent's {want}");
            }
        }
    }

    #[test]
    fn one_pixel_reads_what_the_row_reads() {
        let (w, h) = (37, 21);
        let px: Vec<Vec3> = (0..w * h).map(|i| Vec3::new((i % 13) as f32, (i % 7) as f32 * 0.1, 0.3)).collect();
        let mut b = Bloom::default();
        b.build(&halves(&px), (w, h), 0.6, 2);
        let rows = glow(&b, (w, h));
        for y in 0..h {
            for x in 0..w {
                assert!(b.at(x, y) == rows[y * w + x], "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_nan_or_infinite_pixel_glows_not_at_all() {
        let (w, h) = (256, 144);
        let px = vec![Vec3::splat(0.5); w * h];
        let mut clean = Bloom::default();
        clean.build(&halves(&px), (w, h), 0.75, 2);
        let want = glow(&clean, (w, h));
        // Half NaN and half infinity, as bits (packing rounds them away).
        for bad in [0x7e00u64, 0x7c00] {
            let mut stored = halves(&px);
            stored[70 * w + 100] = bad | bad << 16 | bad << 32;
            let mut b = Bloom::default();
            b.build(&stored, (w, h), 0.75, 2);
            let got = glow(&b, (w, h));
            assert!(got.iter().all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite()), "{bad:x}");
            // Read as black: a faint dip around it, nothing more.
            let moved = (0..w * h).filter(|&i| (got[i] - want[i]).length() > 1e-3).count();
            assert!(moved < 400, "{bad:x}: {moved} pixels moved");
        }
    }

    fn total(px: &[Vec3]) -> f64 {
        px.iter().map(|c| c.x as f64 + c.y as f64 + c.z as f64).sum()
    }

    #[test]
    fn levels_follow_the_size() {
        assert_eq!(level_count(1920, 1080), 7);
        assert_eq!(level_count(1280, 720), 6);
        assert_eq!(level_count(320, 180), 4);
        assert_eq!(level_count(1, 1), 1);
        assert_eq!(level_count(100_000, 100_000), MAX_LEVELS);
        assert_eq!(half_size(1919, 1), (960, 1));
    }

    #[test]
    fn the_13_taps_are_jimenez_weights() {
        // One lit fine pixel spreads over the coarse pixels around it with the
        // 6x6 weights the 13 overlapping 2x2 averages add up to (in 128ths).
        let want = [[1, 1, 2, 2, 1, 1], [1, 5, 6, 6, 5, 1], [2, 6, 8, 8, 6, 2]];
        let (w, h) = (40, 40);
        for (fy, fx) in [(0usize, 0usize), (1, 2), (2, 1)] {
            // Coarse pixel (9, 9) reads fine pixels 16 to 21 each way.
            let mut px = vec![Vec3::ZERO; w * h];
            px[(16 + fy) * w + 16 + fx] = Vec3::ONE;
            let mut b = Bloom::default();
            b.build(&halves(&px), (w, h), 0.0, 3);
            let (_, _, first) = b.first();
            assert_eq!(first(9, 9).x * 128.0, want[fy][fx] as f32, "pixel offset ({fx}, {fy})");
        }
    }

    #[test]
    fn up_and_down_keep_flat_light_flat() {
        for (w, h) in [(37, 23), (5, 3), (64, 2)] {
            let flat = vec![Vec3::new(0.5, 2.0, 7.0); w * h];
            let mut b = Bloom::default();
            b.build(&halves(&flat), (w, h), 0.7, 4);
            for c in glow(&b, (w, h)) {
                assert!((c - flat[0]).length() < 1e-5, "{w}x{h}: {c:?}");
            }
        }
    }

    #[test]
    fn a_bright_light_keeps_its_energy_and_spreads() {
        // A lamp of 1000 in a dark 256x144 view: the glow holds the same light.
        let (w, h) = (256, 144);
        let mut px = vec![Vec3::splat(0.01); w * h];
        px[70 * w + 120] = Vec3::splat(1000.0);
        let mut b = Bloom::default();
        let mut last = -1.0;
        for radius in [0.0, 0.5, 0.85, 1.0] {
            b.build(&halves(&px), (w, h), radius, 4);
            let g = glow(&b, (w, h));
            let (before, after) = (total(&px), total(&g));
            assert!((after / before - 1.0).abs() < 0.01, "radius {radius}: {after} vs {before}");
            // The light 30 pixels away, above the dark around it: none with
            // radius 0 (only the first level), more with each step up.
            let far = g[70 * w + 150].x - 0.01;
            assert!(far > last, "radius {radius}: {far} after {last}");
            if radius == 0.0 {
                assert!(far.abs() < 1e-4, "radius 0 stays tight: {far}");
            } else {
                assert!(far > 1e-3, "radius {radius}: it reaches 30 pixels ({far})");
            }
            last = far;
        }
    }

    #[test]
    fn the_same_glow_for_any_thread_count() {
        let (w, h) = (61, 33);
        let px: Vec<Vec3> = (0..w * h).map(|i| Vec3::new((i % 13) as f32, (i % 7) as f32 * 0.1, 0.3)).collect();
        let mut one = Bloom::default();
        one.build(&halves(&px), (w, h), 0.6, 1);
        let want = glow(&one, (w, h));
        for threads in [2, 5, 16] {
            let mut b = Bloom::default();
            b.build(&halves(&px), (w, h), 0.6, threads);
            assert!(glow(&b, (w, h)) == want, "{threads} threads");
        }
    }

    /// The module doc's sums one pixel at a time, for comparing.
    fn reference_down(f: &dyn Fn(isize, isize) -> Vec3, (fw, fh): (usize, usize), (x, y): (isize, isize)) -> Vec3 {
        let at = |u: isize, v: isize| f(u.clamp(0, fw as isize - 1), v.clamp(0, fh as isize - 1));
        // A 2x2 average with its top left at fine (u, v): columns first.
        let avg = |u: isize, v: isize| ((at(u, v) + at(u, v + 1)) + (at(u + 1, v) + at(u + 1, v + 1))) * 0.25;
        let d = |a: isize, b: isize| avg(2 * (x + a), 2 * (y + b));
        let e = |a: isize, b: isize| avg(2 * (x + a) - 1, 2 * (y + b) - 1);
        let h = |b: isize| (d(-1, b) + d(1, b)) + d(0, b) * 2.0;
        let tent = ((h(-1) + h(1)) + h(0) * 2.0) * (1.0 / 16.0);
        let edge = ((e(0, 0) + e(1, 0)) + (e(0, 1) + e(1, 1))) * 0.125;
        tent * 0.5 + edge
    }

    #[test]
    fn the_first_level_is_the_sums_one_pixel_at_a_time() {
        for (w, h) in [(23, 17), (8, 1), (1, 9)] {
            let px: Vec<Vec3> = (0..w * h).map(|i| Vec3::new((i % 11) as f32, (i % 5) as f32 * 0.37, 1.0)).collect();
            let stored = halves(&px);
            let f = |x: isize, y: isize| {
                let [r, g, b] = half::unpack(stored[y as usize * w + x as usize]);
                Vec3::new(r, g, b)
            };
            let mut bloom = Bloom::default();
            bloom.build(&stored, (w, h), 0.0, 3);
            // Radius 0: the first level is just the step down (the level below adds nothing).
            let (cw, ch, first) = bloom.first();
            for y in 0..ch {
                for x in 0..cw {
                    let want = reference_down(&f, (w, h), (x as isize, y as isize));
                    assert!(first(x, y) == want, "{w}x{h} at ({x}, {y}): {:?} vs {want:?}", first(x, y));
                }
            }
        }
    }
}
