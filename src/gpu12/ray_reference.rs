//! The ray traced sun shadow on the CPU, step for step as
//! `ray_shadows.hlsl` does it: each pixel's point from the depth the card
//! left, moved toward the eye by the same share, one ray toward the sun,
//! any triangle hit means shadow. The scene's triangles are placed in the
//! world once and found through a tree of object boxes (`collision::Bvh`),
//! so a test can check the card's mask pixel by pixel. Not used to draw.
//! A cutout's hit counts only where its image's alpha (at its full size)
//! keeps it, as the card's non-opaque instances do (`cut_keeps`).

use super::ray_shadows::RayConstants;
use crate::collision::Bvh;
use crate::math::{Aabb, Vec3};
use crate::render::surface::{cuts, Cut};
use crate::scene::Scene;

/// The scene's triangles in the world at one time, and a tree over each object's box.
pub struct TracedScene<'a> {
    triangles: Vec<[Vec3; 3]>,
    /// Each object's triangles: a range of `triangles`, by object index.
    ranges: Vec<std::ops::Range<usize>>,
    bvh: Bvh,
    /// Each object's cutout (empty when the scene has none), and per triangle of
    /// `triangles` its corners' image place (UV, or object-frame position times size)
    /// and object-frame normal (set only for a cutout's).
    cuts: Vec<Option<Cut<'a>>>,
    corners: Vec<[(Vec3, Vec3); 3]>,
}

impl<'a> TracedScene<'a> {
    /// Every object of `scene` with triangles, placed at `time` (as the top-level structure has them).
    pub fn new(scene: &'a Scene, time: f32) -> TracedScene<'a> {
        let (mut triangles, mut ranges, mut boxes) = (Vec::new(), Vec::new(), Vec::new());
        let cuts = cuts(scene);
        let mut corners = Vec::new();
        for (index, o) in scene.objects.iter().enumerate() {
            let start = triangles.len();
            if !super::accel::casts_traced_shadow(o) {
                ranges.push(start..start);
                continue;
            }
            let mesh = &scene.meshes()[o.mesh.index()];
            let m = o.model_matrix(time).m;
            let place = |p: Vec3| {
                let row = |r: [f32; 4]| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3];
                Vec3::new(row(m[0]), row(m[1]), row(m[2]))
            };
            let mut bounds: Option<Aabb> = None;
            for t in &mesh.triangles {
                let tri = t.map(|i| place(mesh.vertices[i as usize].pos));
                for p in tri {
                    bounds = Some(match bounds {
                        Some(b) => Aabb { min: b.min.min(p), max: b.max.max(p) },
                        None => Aabb { min: p, max: p },
                    });
                }
                triangles.push(tri);
            }
            if let Some(cut) = cuts.get(index).copied().flatten() {
                // As `render::geometry` gives the CPU's shadow maps: the same numbers the card reads.
                let s = o.scale;
                let size = Vec3::new(s.x.abs(), s.y.abs(), s.z.abs());
                let across = Vec3::new(size.y * size.z, size.x * size.z, size.x * size.y);
                corners.resize(start, [(Vec3::ZERO, Vec3::ZERO); 3]);
                corners.extend(mesh.triangles.iter().map(|t| {
                    t.map(|i| {
                        let v = &mesh.vertices[i as usize];
                        let at = match cut.uv {
                            true => Vec3::new(mesh.uvs[i as usize][0], mesh.uvs[i as usize][1], 0.0),
                            false => v.pos * size,
                        };
                        (at, v.normal * across)
                    })
                }));
            }
            ranges.push(start..triangles.len());
            if let Some(b) = bounds {
                boxes.push((index as u32, b));
            }
        }
        TracedScene { triangles, ranges, bvh: Bvh::new(boxes), cuts, corners }
    }

    /// True when the ray from `origin` along `dir` hits a triangle within `reach`.
    pub fn blocked(&self, origin: Vec3, dir: Vec3, reach: f32) -> bool {
        // Shared by both closures: once a hit is found, no box is opened any more.
        let hit = std::cell::Cell::new(false);
        let reaches = |b: &Aabb| !hit.get() && ray_meets_box(origin, dir, reach, b);
        self.bvh.visit(&reaches, &mut |object| {
            let range = self.ranges[object as usize].clone();
            let cut = self.cuts.get(object as usize).copied().flatten();
            let kept = |k: usize| {
                let Some((u, v)) = ray_meets_triangle(origin, dir, reach, &self.triangles[k]) else { return false };
                let Some(cut) = cut else { return true };
                let c = &self.corners[k];
                let w = [1.0 - u - v, u, v];
                cut.keeps_at(
                    c[0].0 * w[0] + c[1].0 * w[1] + c[2].0 * w[2],
                    c[0].1 * w[0] + c[1].1 * w[1] + c[2].1 * w[2],
                )
            };
            if !hit.get() && range.into_iter().any(kept) {
                hit.set(true);
            }
        });
        hit.get()
    }

    /// The mask the card should write over a pane: 255 lit, 0 in shadow, row by row,
    /// from the pane's depth (`depth`, `width` texels a row, the full target).
    pub fn mask(&self, c: &RayConstants, depth: &[f32], width: usize) -> Vec<u8> {
        let (w, h) = (c.size[0] as usize, c.size[1] as usize);
        let (ox, oy) = (c.origin[0] as usize, c.origin[1] as usize);
        let m = &c.clip_to_world;
        let eye = Vec3::new(c.eye[0], c.eye[1], c.eye[2]);
        let to_sun = Vec3::new(c.to_sun[0], c.to_sun[1], c.to_sun[2]);
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let d = depth[(oy + y) * width + ox + x];
                if d >= 1.0 {
                    out.push(255);
                    continue;
                }
                let ndc = [(x as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
                let v = [ndc[0], ndc[1], d * 2.0 - 1.0, 1.0];
                let row = |r: usize| (0..4).map(|k| m[r * 4 + k] * v[k]).sum::<f32>();
                let ww = row(3);
                let p = Vec3::new(row(0) / ww, row(1) / ww, row(2) / ww);
                let origin = p + (eye - p) * c.lift;
                out.push(if self.blocked(origin, to_sun, c.reach) { 0 } else { 255 });
            }
        }
        out
    }
}

/// The slab test: the ray meets the box somewhere in `0..=reach`.
fn ray_meets_box(o: Vec3, d: Vec3, reach: f32, b: &Aabb) -> bool {
    let (mut near, mut far) = (0.0f32, reach);
    for (o, d, lo, hi) in [(o.x, d.x, b.min.x, b.max.x), (o.y, d.y, b.min.y, b.max.y), (o.z, d.z, b.min.z, b.max.z)] {
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return false;
            }
            continue;
        }
        let (a, c) = ((lo - o) / d, (hi - o) / d);
        near = near.max(a.min(c));
        far = far.min(a.max(c));
        if near > far {
            return false;
        }
    }
    true
}

/// Möller-Trumbore, both faces: a hit at a distance in `0..=reach`, as the
/// weights of the second and third corners there.
fn ray_meets_triangle(o: Vec3, d: Vec3, reach: f32, t: &[Vec3; 3]) -> Option<(f32, f32)> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let along = e2.dot(q) * inv;
    (0.0..=reach).contains(&along).then_some((u, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_meets_what_is_in_its_way_and_nothing_else() {
        let t = [Vec3::new(-1.0, 1.0, -1.0), Vec3::new(1.0, 1.0, -1.0), Vec3::new(0.0, 1.0, 1.0)];
        let up = Vec3::new(0.0, 1.0, 0.0);
        // The point (0, 1, 0) is a quarter of the way to each of the first two corners, half to the third.
        let (u, v) = ray_meets_triangle(Vec3::new(0.0, 0.0, 0.0), up, 10.0, &t).unwrap();
        assert!((u - 0.25).abs() < 1e-6 && (v - 0.5).abs() < 1e-6, "{u}, {v}");
        assert!(ray_meets_triangle(Vec3::new(0.0, 0.0, 0.0), up, 0.5, &t).is_none(), "beyond its reach");
        assert!(ray_meets_triangle(Vec3::new(5.0, 0.0, 0.0), up, 10.0, &t).is_none(), "beside it");
        assert!(ray_meets_triangle(Vec3::new(0.0, 2.0, 0.0), up, 10.0, &t).is_none(), "behind the start");
        let b = Aabb { min: Vec3::new(-1.0, 1.0, -1.0), max: Vec3::new(1.0, 2.0, 1.0) };
        assert!(ray_meets_box(Vec3::new(0.0, 0.0, 0.0), up, 10.0, &b));
        assert!(!ray_meets_box(Vec3::new(3.0, 0.0, 0.0), up, 10.0, &b));
    }
}
