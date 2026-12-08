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
