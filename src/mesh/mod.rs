//! Triangle meshes: a list of vertices and a list of triangles (three vertex
//! indices each).
//!
//! Invariant: front faces wind counter-clockwise when seen from outside, so
//! triangle (a, b, c) faces along `(b - a).cross(c - a)`, and vertex normals
//! point outward. The renderer culls back faces, so a shape with the wrong
//! winding turns invisible. [`Mesh::inward_triangles`] finds such triangles.
//!
//! Built-in shapes live in `shapes.rs`, the .obj loader in `obj.rs`; both add
//! constructors to [`Mesh`].

mod obj;
mod shapes;

use crate::math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    /// Smallest and largest corner of the box around all vertices.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = self.vertices.first()?.pos;
        Some(self.vertices.iter().fold((first, first), |(lo, hi), v| (lo.min(v.pos), hi.max(v.pos))))
    }

    /// Centres the mesh on the origin and scales it so its largest side is `size`.
    pub fn fit(mut self, size: f32) -> Mesh {
        let Some((lo, hi)) = self.bounds() else { return self };
        let extent = hi - lo;
        let largest = extent.x.max(extent.y).max(extent.z);
        let scale = if largest > 0.0 { size / largest } else { 1.0 };
        let centre = (lo + hi) * 0.5;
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
        let (lo, hi) = mesh.bounds().unwrap();
        assert!((lo + Vec3::ONE).length() < 1e-5 && (hi - Vec3::ONE).length() < 1e-5);
    }

    #[test]
    fn empty_mesh_has_no_bounds() {
        assert!(Mesh::default().bounds().is_none());
        assert!(Mesh::default().fit(1.0).vertices.is_empty());
    }
}
