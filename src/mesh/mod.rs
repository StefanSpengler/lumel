//! Triangle meshes: a list of vertices and a list of triangles (three vertex
//! indices each).
//!
//! Invariant: front faces wind counter-clockwise when seen from outside, so
//! triangle (a, b, c) faces along `(b - a).cross(c - a)`, and vertex normals
//! point outward. The renderer culls back faces, so a shape with the wrong
//! winding turns invisible. [`Mesh::inward_triangles`] finds such triangles.
//!
//! Built-in shapes live in `shapes.rs`, the .obj loader in `obj.rs` (it keeps
//! `vt` if every corner has one); both add constructors to [`Mesh`]. A mesh
//! has one UV per vertex or none; `bounds`, `fit` and `inward_triangles` are
//! here.
//!
//! A shape is invisible when its winding is reversed
//! ([`Mesh::inward_triangles`] lists the bad triangles; `doctor` reports it),
//! or when it is behind the camera or beyond `camera.far` (`inspect` shows 0
//! `visible_pixels`).
//!
//! # How to add a shape
//!
//! 1. Add `pub fn name(...) -> Mesh` to `impl Mesh` in `shapes.rs`, centred
//!    on the origin, winding and normals as above.
//! 2. Add it to the tests at the bottom of `shapes.rs`:
//!    `built_in_shapes_face_outward`, `triangle_counts`,
//!    `every_index_points_at_a_vertex`.
//! 3. To use it in scene files: a `Shape` variant (`scene_file/mod.rs`), its
//!    words in `shape` (`scene_file/values.rs`) and `shape_text`
//!    (`scene_file/write.rs`), its mesh in `mesh` (`scene_file/build.rs`), a line in
//!    the format doc at the top of `scene_file/mod.rs` and in `scene_file/help.rs`.
//! 4. To show it, add an object to `scenes/demo.scene` above the floor (its top
//!    comment says where the open floor is), or to a scene of your own.
//! 5. Verify, then `shot out.png --frame name` and look. Adding an object to
//!    the demo changes the reference pictures: look at the new ones, then
//!    accept them.

mod obj;
mod shapes;

use crate::math::{Aabb, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u32; 3]>,
    /// Texture coordinates, one per vertex (`[u, v]`, `v` down the image),
    /// or empty: a mesh without them gets textures projected from its sides.
    pub uvs: Vec<[f32; 2]>,
}

impl Mesh {
    /// True if every vertex has texture coordinates.
    pub fn has_uvs(&self) -> bool {
        !self.uvs.is_empty() && self.uvs.len() == self.vertices.len()
    }

    /// The box around all vertices, or `None` for an empty mesh.
    pub fn bounds(&self) -> Option<Aabb> {
        Aabb::around(self.vertices.iter().map(|v| v.pos))
    }

    /// Centres the mesh on the origin and scales it so its largest side is `size`.
    pub fn fit(mut self, size: f32) -> Mesh {
        let Some(bounds) = self.bounds() else { return self };
        let extent = bounds.size();
        let largest = extent.x.max(extent.y).max(extent.z);
        let scale = if largest > 0.0 { size / largest } else { 1.0 };
        let centre = bounds.center();
        for v in &mut self.vertices {
            v.pos = (v.pos - centre) * scale;
        }
        self
    }

    /// Whether the mesh closes around a volume: once corners that lie within
    /// a hundred-thousandth of its size are taken as one (a sphere's seam), every
    /// edge belongs to exactly two triangles that run along it in opposite
    /// directions. Triangles with two corners in one place are left out (a
    /// sphere's poles). A box, ball or ring is closed; a grid is not. A
    /// see-through object draws its back faces too only when its mesh is
    /// closed (`render::translucent`).
    pub fn is_closed(&self) -> bool {
        if self.triangles.is_empty() {
            return false;
        }
        let weld = self.welded();
        let mut edges: Vec<(u32, u32, i8)> = Vec::with_capacity(self.triangles.len() * 3);
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| weld[i as usize]);
            if a == b || b == c || a == c {
                continue;
            }
            for (from, to) in [(a, b), (b, c), (c, a)] {
                edges.push(if from < to { (from, to, 1) } else { (to, from, -1) });
            }
        }
        edges.sort_unstable();
        let mut runs = edges.chunk_by(|x, y| (x.0, x.1) == (y.0, y.1));
        !edges.is_empty() && runs.all(|run| run.len() == 2 && run[0].2 + run[1].2 == 0)
    }

    /// For each vertex, the first vertex at (nearly) the same place: within
    /// 1e-5 of the mesh's largest side on every axis.
    fn welded(&self) -> Vec<u32> {
        let extent = self.bounds().map_or(0.0, |b| b.size().x.max(b.size().y).max(b.size().z));
        let near = extent * 1e-5;
        let mut by_x: Vec<u32> = (0..self.vertices.len() as u32).collect();
        by_x.sort_unstable_by(|&a, &b| {
            let (p, q) = (self.vertices[a as usize].pos, self.vertices[b as usize].pos);
            p.x.total_cmp(&q.x).then(a.cmp(&b))
        });
        let mut weld: Vec<u32> = (0..self.vertices.len() as u32).collect();
        for (k, &a) in by_x.iter().enumerate() {
            let p = self.vertices[a as usize].pos;
            for &b in by_x[k + 1..].iter() {
                let q = self.vertices[b as usize].pos;
                if q.x - p.x > near {
                    break;
                }
                if (q.y - p.y).abs() <= near && (q.z - p.z).abs() <= near && weld[b as usize] == b {
                    weld[b as usize] = weld[a as usize];
                }
            }
        }
        weld
    }

    /// Indices of triangles whose winding disagrees with their vertex normals,
    /// so they face inward and get culled. Empty for a correct mesh.
    /// Degenerate triangles (zero area, e.g. at a sphere's pole) are skipped.
    pub fn inward_triangles(&self) -> Vec<usize> {
        let faces_inward = |t: &[u32; 3]| {
            let v = t.map(|i| self.vertices[i as usize]);
            let facing = (v[1].pos - v[0].pos).cross(v[2].pos - v[0].pos);
            facing.length() >= 1e-7 && facing.dot(v[0].normal + v[1].normal + v[2].normal) <= 0.0
        };
        self.triangles.iter().enumerate().filter(|(_, t)| faces_inward(t)).map(|(i, _)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flipped_triangle_is_reported_as_inward() {
        let mut mesh = Mesh::cube(1.0);
        assert!(mesh.inward_triangles().is_empty());
        mesh.triangles[3].swap(1, 2);
        assert_eq!(mesh.inward_triangles(), [3]);
    }

    #[test]
    fn boxes_balls_and_rings_are_closed_and_grids_and_holes_are_not() {
        assert!(Mesh::cube(1.0).is_closed());
        assert!(Mesh::uv_sphere(1.0, 32, 64).is_closed(), "the seam and the poles weld");
        assert!(Mesh::uv_sphere(3.0, 5, 7).is_closed());
        assert!(Mesh::torus(1.0, 0.35, 64, 32).is_closed());
        assert!(!Mesh::grid(5.0, 4).is_closed(), "a floor has edges");
        assert!(!Mesh::default().is_closed());
        let mut holed = Mesh::cube(1.0);
        holed.triangles.pop();
        assert!(!holed.is_closed(), "a missing triangle opens it");
        let mut flipped = Mesh::cube(1.0);
        flipped.triangles[0].swap(1, 2);
        assert!(!flipped.is_closed(), "a flipped triangle runs its edges the same way as its neighbours");
    }

    #[test]
    fn fit_centres_and_scales() {
        let mesh = Mesh::cube(10.0).fit(2.0);
        let b = mesh.bounds().unwrap();
        assert!((b.min + Vec3::ONE).length() < 1e-5 && (b.max - Vec3::ONE).length() < 1e-5);
    }

    #[test]
    fn empty_mesh_has_no_bounds() {
        assert!(Mesh::default().bounds().is_none());
        assert!(Mesh::default().fit(1.0).vertices.is_empty());
    }
}
