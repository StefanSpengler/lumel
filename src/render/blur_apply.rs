//! The processor's motion blur passes (the steps are in `blur.rs`): the
//! velocity of every pixel, the tiles, the gather. The buffers are kept
//! between frames and shared by every camera.

use super::blur::{gather, longer, near_tile, still, velocity, Plan, TILE};
use super::gbuffer::{pack_motion, unpack_motion};
use super::half::{self, to_f32, to_half};
use super::parallel;
use super::target::row_chunks;

/// The passes' buffers.
#[derive(Default)]
pub struct Buffers {
    /// The objects' motion per pixel (two halves; the velocity pass fills it when something moved).
    pub objects: Vec<u32>,
    vel: Vec<u64>,
    wide: Vec<u32>,
    tiles: Vec<u32>,
    near: Vec<u32>,
    out: Vec<u64>,
}

/// Tiles across and down a `(w, h)` picture.
pub fn tile_count((w, h): (usize, usize)) -> (usize, usize) {
    (w.div_ceil(TILE), h.div_ceil(TILE))
}

fn pack3(v: [f32; 3]) -> u64 {
    (0..3).fold(0, |p, i| p | (to_half(v[i]) as u64) << (16 * i))
}

fn unpack3(p: u64) -> [f32; 3] {
    std::array::from_fn(|i| to_f32((p >> (16 * i)) as u16))
}

impl Buffers {
    /// A picture of `size` with nothing moved: the objects' motion all zero.
    pub fn clear_objects(&mut self, (w, h): (usize, usize)) {
        self.objects.clear();
        self.objects.resize(w * h, 0);
    }
}

/// Steps 1 to 3 on a `size` picture's `light` (halves, pre-exposed) with its
/// `depth` and `buf.objects`.
pub fn apply(
    light: &mut [u64],
    depth: &[f32],
    size @ (w, h): (usize, usize),
    plan: &Plan,
    buf: &mut Buffers,
    threads: usize,
) {
    let (tw, th) = tile_count(size);
    if buf.objects.len() != w * h {
        buf.clear_objects(size);
    }
    buf.vel.resize(w * h, 0);
    buf.out.resize(w * h, 0);
    buf.wide.resize(tw * h, 0);
    buf.tiles.resize(tw * th, 0);
    buf.near.resize(tw * th, 0);
    let rows = parallel::rows_per_band(h, threads);
    // 1. Velocity.
    {
        let objects = &buf.objects;
        parallel::run_each(row_chunks(&mut buf.vel, w, rows).collect(), threads, |(y0, chunk)| {
            for (i, out) in chunk.iter_mut().enumerate() {
                let (x, y) = (i % w, y0 + i / w);
                let obj = unpack_motion(objects[y * w + x]);
                *out = pack3(velocity(plan, (x, y), size, depth[y * w + x], obj));
            }
        });
    }
    // 2. Tiles: across, down, then the neighbours' largest.
    let vel = &buf.vel;
    let vector = |t: u32| unpack_motion(t);
    for (k, out) in buf.wide.iter_mut().enumerate() {
        let (tx, y) = (k % tw, k / tw);
        let mut best = [0.0f32; 2];
        for x in tx * TILE..((tx + 1) * TILE).min(w) {
            let v = unpack3(vel[y * w + x]);
            if longer([v[0], v[1]], best) {
                best = [v[0], v[1]];
            }
        }
        *out = pack_motion(best);
    }
    let wide = &buf.wide;
    for (k, out) in buf.tiles.iter_mut().enumerate() {
        let (tx, ty) = (k % tw, k / tw);
        let mut best = [0.0f32; 2];
        for y in ty * TILE..((ty + 1) * TILE).min(h) {
            let v = vector(wide[y * tw + tx]);
            if longer(v, best) {
                best = v;
            }
        }
        *out = pack_motion(best);
    }
    let tiles = &buf.tiles;
    let reach = plan.reach as isize;
    for (k, out) in buf.near.iter_mut().enumerate() {
        let (tx, ty) = ((k % tw) as isize, (k / tw) as isize);
        let mut best = [0.0f32; 2];
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (x, y) = (tx + dx, ty + dy);
                if x < 0 || y < 0 || x >= tw as isize || y >= th as isize {
                    continue;
                }
                let v = vector(tiles[y as usize * tw + x as usize]);
                if longer(v, best) {
                    best = v;
                }
            }
        }
        *out = pack_motion(best);
    }
    // 3. Gather.
    {
        let (src, near, vel) = (&*light, &buf.near, &buf.vel);
        let lit = |x: usize, y: usize| half::unpack(src[y * w + x]);
        let vs = |x: usize, y: usize| unpack3(vel[y * w + x]);
        parallel::run_each(row_chunks(&mut buf.out, w, rows).collect(), threads, |(y0, chunk)| {
            for (i, out) in chunk.iter_mut().enumerate() {
                let (x, y) = (i % w, y0 + i / w);
                let (jx, jy) = near_tile((x, y), size);
                let n = vector(near[jy * tw + jx]);
                // A tile with no smear keeps its light as it is, bit for bit.
                *out = if still(n) { src[y * w + x] } else { pack3(gather(plan, (x, y), size, n, lit, vs)) };
            }
        });
    }
    light.copy_from_slice(&buf.out);
}
