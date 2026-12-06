//! What to draw. A [`Scene`] owns meshes, the objects that place those meshes
//! in the world with a material, and the [`Environment`] (sun, sky, fog).
//! Nothing here knows how drawing works; that is the `render` module's job.

mod environment;
mod material;

pub use environment::Environment;
pub use material::{Checker, Material};

use crate::math::{Mat4, Vec3};
use crate::mesh::Mesh;

/// Handle to a mesh stored in a [`Scene`]. Only [`Scene::add_mesh`] makes one,
/// so a mesh handle can't be mixed up with an object index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshId(usize);

/// One mesh placed in the world. Build it with the chained setters:
/// `Object::new(mesh, material).at(0.0, 1.0, 0.0).spinning(0.0, 1.0, 0.0)`.
#[derive(Clone, Debug)]
pub struct Object {
    pub mesh: MeshId,
    pub position: Vec3,
    /// Euler angles in radians, applied Z, then X, then Y.
    pub rotation: Vec3,
    pub scale: Vec3,
    /// Extra rotation per second (radians), for simple animation.
    pub spin: Vec3,
    pub material: Material,
    pub casts_shadow: bool,
}

impl Object {
    pub fn new(mesh: MeshId, material: Material) -> Self {
        Self {
            mesh,
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
            spin: Vec3::ZERO,
            material,
            casts_shadow: true,
        }
    }

    pub fn at(mut self, x: f32, y: f32, z: f32) -> Self {
        self.position = Vec3::new(x, y, z);
        self
    }

    pub fn scaled(mut self, x: f32, y: f32, z: f32) -> Self {
        self.scale = Vec3::new(x, y, z);
        self
    }

    pub fn rotated(mut self, x: f32, y: f32, z: f32) -> Self {
        self.rotation = Vec3::new(x, y, z);
        self
    }

    pub fn spinning(mut self, x: f32, y: f32, z: f32) -> Self {
        self.spin = Vec3::new(x, y, z);
        self
    }

    pub fn no_shadow(mut self) -> Self {
        self.casts_shadow = false;
        self
    }

    /// Object-to-world matrix at animation time `time` (seconds).
    pub fn model_matrix(&self, time: f32) -> Mat4 {
        let r = self.rotation + self.spin * time;
        Mat4::translation(self.position)
            * Mat4::rotation_y(r.y)
            * Mat4::rotation_x(r.x)
            * Mat4::rotation_z(r.z)
            * Mat4::scale(self.scale)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    meshes: Vec<Mesh>,
    /// Drawn in this order. Put big objects that cover a lot (the floor) last,
    /// so pixels hidden behind nearer objects are not shaded first.
    pub objects: Vec<Object>,
    pub env: Environment,
}

impl Scene {
    /// Stores a mesh; use the returned handle in [`Object::new`].
    pub fn add_mesh(&mut self, mesh: Mesh) -> MeshId {
        self.meshes.push(mesh);
        MeshId(self.meshes.len() - 1)
    }

    pub fn mesh(&self, id: MeshId) -> &Mesh {
        &self.meshes[id.0]
    }

    /// Adds an object and returns its index in `objects`. Panics if its mesh
    /// handle points past this scene's meshes (a handle from a bigger scene).
    /// A handle from another scene that happens to be in range is not caught.
    pub fn add(&mut self, object: Object) -> usize {
        assert!(object.mesh.0 < self.meshes.len(), "object uses an unknown mesh (a handle from another scene?)");
        self.objects.push(object);
        self.objects.len() - 1
    }

    pub fn triangle_count(&self) -> usize {
        self.objects.iter().map(|o| self.mesh(o.mesh).triangles.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_matrix_places_and_spins() {
        let mut scene = Scene::default();
        let mesh = scene.add_mesh(Mesh::cube(1.0));
        let obj = Object::new(mesh, Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0).spinning(0.0, 1.0, 0.0);
        assert_eq!(obj.model_matrix(0.0).transform_point(Vec3::ZERO), Vec3::new(1.0, 2.0, 3.0));
        let turned = obj.model_matrix(std::f32::consts::FRAC_PI_2).transform_point(Vec3::new(1.0, 0.0, 0.0));
        assert!((turned - Vec3::new(1.0, 2.0, 2.0)).length() < 1e-5, "{turned:?}");
    }

    #[test]
    fn counts_triangles_of_every_object() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(2.0, 0.0, 0.0));
        assert_eq!(scene.triangle_count(), 24);
    }

    #[test]
    #[should_panic(expected = "unknown mesh")]
    fn a_mesh_handle_past_the_scenes_meshes_is_rejected() {
        let mut big = Scene::default();
        big.add_mesh(Mesh::cube(1.0));
        let second = big.add_mesh(Mesh::cube(1.0));
        let mut small = Scene::default();
        small.add_mesh(Mesh::cube(1.0));
        small.add(Object::new(second, Material::matte(Vec3::ONE)));
    }
}
