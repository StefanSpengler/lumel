//! Models that move (a glTF file with skins or clips): the scene keeps the
//! carrier's rig and each part's [`Skin`] ([`Scene::add_rigged_model`]).
//! Every moving object draws its own pose, so it gets its own copy of the
//! carrier and part meshes ([`Scene::copy_model`]); the game writes each
//! step's skinned vertices into them ([`Scene::pose_mesh`]). Objects that
//! never play a clip share the file's meshes, drawn in the rest pose.
//!
//! Each mesh has a pair of revisions: its shape (new when it is added) and
//! its vertices (new when it is added or posed), unique across scenes. A
//! renderer that keeps meshes (the card, `gpu::meshes`) uploads a mesh again
//! only when its shape revision changed and writes only the vertices when
//! only those did. Posing also gives the scene a new `meshes_id`, so
//! anything kept by it (spot shadow tiles) is drawn again.

use super::{next_meshes_id, Material, MeshId, Scene};
use crate::gltf::{Rig, Skin};
use crate::mesh::{Mesh, Vertex};
use std::sync::Arc;

/// A moving model: its rig and its parts' skins, in the carrier's part order.
#[derive(Clone, Debug)]
pub struct Rigged {
    pub rig: Arc<Rig>,
    pub skins: Arc<[Skin]>,
}

impl Scene {
    /// [`Scene::add_model`] for a model that moves: each part with its skin
    /// (empty parts are left out, with their skins).
    pub fn add_rigged_model(&mut self, parts: Vec<(Mesh, Material, Skin)>, rig: Arc<Rig>) -> MeshId {
        let kept: Vec<(Mesh, Material, Skin)> = parts.into_iter().filter(|(m, _, _)| !m.triangles.is_empty()).collect();
        let skins: Arc<[Skin]> = kept.iter().map(|(_, _, s)| s.clone()).collect();
        let carrier = self.add_model(kept.into_iter().map(|(m, l, _)| (m, l)).collect());
        self.rigs.push((carrier, Rigged { rig, skins }));
        carrier
    }

    /// The rig of model carrier `mesh`, if it moves.
    pub fn rig_of(&self, mesh: MeshId) -> Option<&Rigged> {
        self.rigs.iter().find(|(m, _)| *m == mesh).map(|(_, r)| r)
    }

    /// A new carrier with copies of `carrier`'s part meshes (same looks and
    /// rig): what one moving object poses on its own.
    pub fn copy_model(&mut self, carrier: MeshId) -> MeshId {
        let rigged = self.rig_of(carrier).cloned();
        let parts: Vec<(Mesh, Material)> = self
            .parts_of(carrier)
            .iter()
            .map(|&id| match &self.roles[id.index()] {
                super::model::Role::Part(look) => (self.meshes[id.index()].clone(), look.clone()),
                _ => unreachable!("a carrier lists only parts"),
            })
            .collect();
        let copy = self.add_model(parts);
        // The carrier's box is the original's: the same corners.
        self.meshes[copy.index()] = self.meshes[carrier.index()].clone();
        self.mesh_bounds[copy.index()] = self.mesh_bounds[carrier.index()];
        self.mesh_radius[copy.index()] = self.mesh_radius[carrier.index()];
        if let Some(r) = rigged {
            self.rigs.push((copy, r));
        }
        copy
    }

    /// Lets `pose` move mesh `id`'s vertices (never their count), then
    /// works out its box and reach again and gives it a new vertex revision.
    pub fn pose_mesh(&mut self, id: MeshId, pose: impl FnOnce(&mut [Vertex])) {
        let i = id.index();
        pose(&mut self.meshes[i].vertices);
        self.mesh_bounds[i] = self.meshes[i].bounds();
        self.mesh_radius[i] = self.meshes[i].vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max);
        self.meshes_id = next_meshes_id();
        self.revisions[i][1] = self.meshes_id;
    }

    /// Mesh `id`'s (shape, vertices) revisions (see the module notes).
    pub fn mesh_revision(&self, id: MeshId) -> [u64; 2] {
        self.revisions[id.index()]
    }

    /// Every mesh's revisions, in [`Scene::meshes`] order.
    pub fn revisions(&self) -> &[[u64; 2]] {
        &self.revisions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Mat4, Vec3};
    use crate::scene::Object;

    #[test]
    fn a_copy_poses_on_its_own_and_only_its_vertex_revision_moves() {
        let mut scene = Scene::default();
        let rig = Arc::new(Rig { nodes: vec![], order: vec![], palette: vec![], clips: vec![] });
        let cube = Mesh::cube(1.0);
        let skin = Skin { bind: cube.vertices.clone(), ..Skin::default() };
        let model = scene.add_rigged_model(vec![(cube, Material::matte(Vec3::ONE), skin)], rig.clone());
        let copy = scene.copy_model(model);
        assert!(scene.rig_of(copy).is_some_and(|r| Arc::ptr_eq(&r.rig, &rig)));
        let object = scene.add(Object::new(copy, Material::matte(Vec3::ONE)));
        assert_eq!(scene.object_bounds(object, 0.0).unwrap().size(), Vec3::ONE);
        let (part, original) = (scene.parts_of(copy)[0], scene.parts_of(model)[0]);
        let (before, id) = (scene.mesh_revision(part), scene.meshes_id());
        scene
            .pose_mesh(part, |v| v.iter_mut().for_each(|v| v.pos = Mat4::translation(Vec3::UP).transform_point(v.pos)));
        let after = scene.mesh_revision(part);
        assert_eq!(after[0], before[0], "same shape");
        assert_ne!((after[1], scene.meshes_id()), (before[1], id), "new vertices");
        assert_eq!(scene.mesh(part).bounds().unwrap().min.y, 0.5);
        assert_eq!(scene.mesh(original).bounds().unwrap().min.y, -0.5, "the file's meshes stay at rest");
    }
}
