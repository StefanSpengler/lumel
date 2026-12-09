//! Which shadow casters hold still, so their depth can be kept between
//! frames (`still_plan`). Both renderers keep a [`Still`] and update it
//! with each frame's scene before drawing the sun's zones.
//!
//! The renderer works this out itself from what it is given, so nothing
//! outside can forget to say that something moved: per object it keeps
//! everything that decides the depth a caster writes (its model matrix to
//! the bit, its mesh, how much shadow it casts) and the scene's list of
//! meshes. An object unchanged for [`STILL_AFTER`] updates in a row is
//! still. When an object joins or leaves the still ones (it stops, it
//! starts moving or changes, it is removed, another takes its place),
//! the sphere around it then goes into [`Still::changed`], and every zone
//! draws its kept depth there again. Another list of meshes (another
//! scene) starts everything over ([`Still::reset`]).

use crate::math::{Mat4, Vec3};
use crate::scene::Scene;

/// Updates an object must stay unchanged in before its depth is kept.
pub const STILL_AFTER: u32 = 8;

/// What decides the depth an object writes, to the bit.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    model: [[u32; 4]; 4],
    mesh: usize,
    cells: u8,
    /// Its cutout threshold's bits (0: none).
    cutout: u32,
}

#[derive(Clone, Copy)]
struct Track {
    look: Look,
    /// Holds every point the object's triangles can reach.
    sphere: (Vec3, f32),
    /// Updates in a row it has looked the same.
    age: u32,
}

#[derive(Clone, Default)]
pub struct Still {
    meshes: Option<u64>,
    tracks: Vec<Track>,
    /// Spheres around casters that joined or left the still ones in the last update.
    pub changed: Vec<(Vec3, f32)>,
    /// The last update saw another list of meshes: nothing kept is any use.
    pub reset: bool,
    /// Casters still as of the last update.
    count: usize,
}

impl Still {
    /// Looks at `scene` with each object placed by `models` (in `scene.objects` order).
    pub fn update(&mut self, scene: &Scene, models: &[Mat4]) {
        self.changed.clear();
        self.reset = self.meshes != Some(scene.meshes_id());
        if self.reset {
            self.meshes = Some(scene.meshes_id());
            self.tracks.clear();
        }
        let count = scene.objects.len();
        // Room for every object to change at once (each track names its
        // sphere once at most), made once (frames allocate nothing).
        self.changed.reserve(self.tracks.len().max(count));
        for gone in self.tracks.drain(count.min(self.tracks.len())..) {
            if gone.age >= STILL_AFTER && gone.look.cells > 0 {
                self.changed.push(gone.sphere);
            }
        }
        for (i, (o, model)) in scene.objects.iter().zip(models).enumerate() {
            let look = Look {
                model: model.m.map(|r| r.map(f32::to_bits)),
                mesh: o.mesh.index(),
                cells: o.shadow_cells(),
                cutout: o.material.cutout().map_or(0, f32::to_bits),
            };
            match self.tracks.get_mut(i) {
                Some(t) if t.look == look => {
                    t.age = t.age.saturating_add(1);
                    if t.age == STILL_AFTER && look.cells > 0 {
                        self.changed.push(t.sphere);
                    }
                }
                Some(t) => {
                    if t.age >= STILL_AFTER && t.look.cells > 0 {
                        self.changed.push(t.sphere);
                    }
                    *t = Track { look, sphere: bound(model, scene.mesh_radius(o.mesh)), age: 0 };
                }
                None => self.tracks.push(Track { look, sphere: bound(model, scene.mesh_radius(o.mesh)), age: 0 }),
            }
        }
        self.count = self.tracks.iter().filter(|t| t.age >= STILL_AFTER && t.look.cells > 0).count();
    }

    /// Whether any caster is still (as of the last update): a layer would hold nothing otherwise.
    pub fn any(&self) -> bool {
        self.count > 0
    }

    /// Whether object `i` is still (as of the last update).
    pub fn is_still(&self, i: usize) -> bool {
        self.tracks.get(i).is_some_and(|t| t.age >= STILL_AFTER)
    }

    /// The sphere around object `i`'s triangles.
    pub fn sphere(&self, i: usize) -> (Vec3, f32) {
        self.tracks[i].sphere
    }
}

/// A sphere around every point within `radius` of the origin moved by
/// `model`: its centre where the origin lands, its radius `radius` times the
/// most `model` stretches anything (the longest column when they are at
/// right angles, else all three together).
fn bound(model: &Mat4, radius: f32) -> (Vec3, f32) {
    let m = &model.m;
    let col = |j: usize| Vec3::new(m[0][j], m[1][j], m[2][j]);
    let (a, b, c) = (col(0), col(1), col(2));
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let square = |x: Vec3, y: Vec3, lx: f32, ly: f32| x.dot(y).abs() <= 1e-4 * lx * ly;
    let stretch = if square(a, b, la, lb) && square(a, c, la, lc) && square(b, c, lb, lc) {
        la.max(lb).max(lc)
    } else {
        (la * la + lb * lb + lc * lc).sqrt()
    };
    (Vec3::new(m[0][3], m[1][3], m[2][3]), radius * stretch * (1.0 + 1e-4) + 1e-4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    fn scene() -> (Scene, Vec<Mat4>) {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        for k in 0..4 {
            scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(k as f32 * 3.0, 0.5, 0.0));
        }
        let models = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
        (scene, models)
    }

    #[test]
    fn an_object_is_still_after_its_updates_and_each_change_names_its_sphere() {
        let (mut scene, mut models) = scene();
        let mut still = Still::default();
        for k in 0..STILL_AFTER {
            still.update(&scene, &models);
            assert!(!still.is_still(0) && (k == 0) == still.reset);
            assert!(still.changed.is_empty());
        }
        still.update(&scene, &models);
        assert!(still.is_still(3) && still.changed.len() == 4, "all four joined");
        // One moves: its old sphere; one is removed: its sphere; one stops casting: its sphere.
        models[1] = Mat4::translation(Vec3::new(0.0, 0.001, 0.0)) * models[1];
        scene.objects[2].shadow_opacity = 0.0;
        scene.objects.pop();
        models.pop();
        still.update(&scene, &models);
        assert_eq!(still.changed.len(), 3);
        assert!(still.changed.iter().any(|s| s.0.x == 3.0) && still.changed.iter().any(|s| s.0.x == 9.0));
        assert!(still.is_still(0) && !still.is_still(1) && !still.is_still(2));
        // Another list of meshes starts over.
        scene.add_mesh(Mesh::cube(2.0));
        still.update(&scene, &models);
        assert!(still.reset && !still.is_still(0));
    }

    #[test]
    fn the_sphere_holds_the_mesh_however_it_is_turned_stretched_or_sheared() {
        let mesh = Mesh::cube(2.0);
        let r = mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max);
        let shear =
            Mat4 { m: [[1.0, 0.9, 0.0, 4.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.3, 2.0, -1.0], [0.0, 0.0, 0.0, 1.0]] };
        let turned = Mat4::translation(Vec3::new(1.0, 2.0, 3.0)) * Mat4::scale(Vec3::new(3.0, 0.5, 1.0));
        for model in [shear, turned] {
            let (c, radius) = bound(&model, r);
            for v in &mesh.vertices {
                assert!((model.transform_point(v.pos) - c).length() <= radius, "{model:?}");
            }
        }
    }
}
