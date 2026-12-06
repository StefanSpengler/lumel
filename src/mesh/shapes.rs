//! Built-in shapes, all centred on the origin, as constructors on `Mesh`.
//! Every shape is listed in the tests at the bottom; add new ones there too.

use super::{Mesh, Vertex};
use crate::math::Vec3;
use std::f32::consts::{PI, TAU};

impl Mesh {
    /// A cube with flat faces and side length `size`.
    pub fn cube(size: f32) -> Mesh {
        let h = size * 0.5;
        // (face normal, u, v) with u x v = normal, so the corners run counter-clockwise.
        let faces = [
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
        ];
        let mut mesh = Mesh::default();
        for (n, u, v) in faces {
            let base = mesh.vertices.len() as u32;
            for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                mesh.vertices.push(Vertex { pos: (n + u * su + v * sv) * h, normal: n });
            }
            mesh.triangles.push([base, base + 1, base + 2]);
            mesh.triangles.push([base, base + 2, base + 3]);
        }
        mesh
    }

    /// A flat square floor on y = 0, facing up, split into `cells` x `cells` squares.
    pub fn grid(half_size: f32, cells: usize) -> Mesh {
        let cells = cells.max(1);
        let step = half_size * 2.0 / cells as f32;
        let mut mesh = Mesh::default();
        for j in 0..=cells {
            for i in 0..=cells {
                let pos = Vec3::new(-half_size + i as f32 * step, 0.0, -half_size + j as f32 * step);
                mesh.vertices.push(Vertex { pos, normal: Vec3::UP });
            }
        }
        let row = cells as u32 + 1;
        for j in 0..cells as u32 {
            for i in 0..cells as u32 {
                let a = j * row + i; // (x_i, z_j); b is +x, c is +z, d is both
                let (b, c, d) = (a + 1, a + row, a + row + 1);
                mesh.triangles.push([a, c, d]);
                mesh.triangles.push([a, d, b]);
            }
        }
        mesh
    }

    /// A smooth sphere made of `rings` bands (pole to pole) and `segments` slices.
    pub fn uv_sphere(radius: f32, rings: usize, segments: usize) -> Mesh {
        let (rings, segments) = (rings.max(2) as u32, segments.max(3) as u32);
        let mut mesh = Mesh::default();
        for i in 0..=rings {
            let theta = PI * i as f32 / rings as f32;
            for j in 0..=segments {
                let phi = TAU * j as f32 / segments as f32;
                let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
                mesh.vertices.push(Vertex { pos: n * radius, normal: n });
            }
        }
        let row = segments + 1;
        for i in 0..rings {
            for j in 0..segments {
                let a = i * row + j; // a+1 is the next slice, b the next ring down
                let b = a + row;
                if i != 0 {
                    mesh.triangles.push([a, a + 1, b]);
                }
                if i != rings - 1 {
                    mesh.triangles.push([a + 1, b + 1, b]);
                }
            }
        }
        mesh
    }

    /// A doughnut lying flat: `major` is the ring radius, `minor` the tube radius.
    pub fn torus(major: f32, minor: f32, rings: usize, sides: usize) -> Mesh {
        let (rings, sides) = (rings.max(3) as u32, sides.max(3) as u32);
        let mut mesh = Mesh::default();
        for i in 0..=rings {
            let u = TAU * i as f32 / rings as f32;
            for j in 0..=sides {
                let v = TAU * j as f32 / sides as f32;
                let normal = Vec3::new(v.cos() * u.cos(), v.sin(), v.cos() * u.sin());
                let r = major + minor * v.cos();
                mesh.vertices.push(Vertex { pos: Vec3::new(r * u.cos(), minor * v.sin(), r * u.sin()), normal });
            }
        }
        let row = sides + 1;
        for i in 0..rings {
            for j in 0..sides {
                let a = i * row + j; // a+1 goes around the tube, a+row around the ring
                let (av, au) = (a + 1, a + row);
                mesh.triangles.push([a, av, au]);
                mesh.triangles.push([av, au + 1, au]);
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_shapes_face_outward() {
        for mesh in [Mesh::cube(2.0), Mesh::grid(5.0, 4), Mesh::uv_sphere(1.0, 8, 12), Mesh::torus(1.0, 0.3, 12, 8)] {
            assert!(mesh.inward_triangles().is_empty());
        }
    }

    #[test]
    fn triangle_counts() {
        assert_eq!(Mesh::cube(1.0).triangles.len(), 12);
        assert_eq!(Mesh::grid(1.0, 3).triangles.len(), 18);
        // The pole bands have one triangle per slice instead of two.
        assert_eq!(Mesh::uv_sphere(1.0, 4, 6).triangles.len(), 6 * (4 * 2 - 2));
        assert_eq!(Mesh::torus(1.0, 0.3, 5, 4).triangles.len(), 5 * 4 * 2);
    }

    #[test]
    fn every_index_points_at_a_vertex() {
        for mesh in [Mesh::cube(1.0), Mesh::grid(1.0, 3), Mesh::uv_sphere(1.0, 5, 7), Mesh::torus(1.0, 0.2, 6, 5)] {
            let n = mesh.vertices.len() as u32;
            assert!(mesh.triangles.iter().flatten().all(|&i| i < n));
        }
    }
}
