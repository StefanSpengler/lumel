//! The grid on the ground while editing: thin flat strips a metre apart on
//! y = 0, added to the drawn world only (never to the scene file), so both
//! renderers draw it, objects hide it, and Play starts without it. Every
//! fifth line is a little wider, so distances read at a glance.

use lumel::math::Vec3;
use lumel::mesh::{Mesh, Vertex};
use lumel::scene::{Material, Object, Scene};

/// Metres from the centre to the grid's edge, and between its lines.
const HALF: f32 = 30.0;
const STEP: f32 = 1.0;
/// Strip widths (metres): a plain line, and every fifth.
const THIN: f32 = 0.025;
const THICK: f32 = 0.05;
/// Just above the ground, so a floor at 0 doesn't cover it.
const LIFT: f32 = 0.004;

/// The grid's name in the drawn world (a scene file's names never start or end with a space).
pub const NAME: &str = " studio grid ";

/// The grid's strips as one mesh.
pub fn mesh() -> Mesh {
    let mut mesh = Mesh::default();
    let lines = (HALF / STEP) as i32;
    for i in -lines..=lines {
        let at = i as f32 * STEP;
        let w = if i % 5 == 0 { THICK } else { THIN } / 2.0;
        strip(&mut mesh, [at - w, -HALF], [at + w, HALF]);
        strip(&mut mesh, [-HALF, at - w], [HALF, at + w]);
    }
    mesh
}

/// A flat rectangle facing up, from corner (x0, z0) to (x1, z1).
fn strip(mesh: &mut Mesh, [x0, z0]: [f32; 2], [x1, z1]: [f32; 2]) {
    let base = mesh.vertices.len() as u32;
    for (x, z) in [(x0, z0), (x1, z0), (x1, z1), (x0, z1)] {
        mesh.vertices.push(Vertex { pos: Vec3::new(x, LIFT, z), normal: Vec3::UP });
    }
    mesh.triangles.push([base, base + 3, base + 2]);
    mesh.triangles.push([base, base + 2, base + 1]);
}

/// Adds the grid to `scene`: near black and half see-through, so it darkens
/// whatever floor is under it (the lit floors scenes have), casting no shadow.
pub fn add(scene: &mut Scene) {
    let id = scene.add_mesh(mesh());
    let mut grid = Object::new(id, Material::matte(Vec3::new(0.05, 0.05, 0.05))).named(NAME).no_shadow();
    grid.opacity = 0.5;
    scene.add(grid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_faces_up_and_covers_its_square() {
        let m = mesh();
        let lines = 2 * (HALF / STEP) as usize + 1;
        assert_eq!(m.triangles.len(), lines * 2 * 2);
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.vertices[i as usize].pos);
            assert!((b - a).cross(c - a).y > 0.0, "every strip faces up");
        }
        let far = m.vertices.iter().map(|v| v.pos.x.abs().max(v.pos.z.abs())).fold(0.0, f32::max);
        assert!((far - HALF - THICK / 2.0).abs() < 1e-4, "{far}");
    }
}
