//! Models with parts (a glTF file's materials): one object, many looks.
//! [`Scene::add_model`] stores an invisible *carrier* mesh (the eight corners
//! of the box around every part, no triangles) and one mesh per part, each
//! with its own look. An object uses the carrier's id, so it has one box, one
//! place and one material like any object; [`Scene::add`] puts a drawn copy
//! of each part right after it, and [`Scene::follow_parts`] copies the
//! carrier's place, turn, size, spin, slide, shadow, layers, opacity,
//! shadow opacity and order onto them
//! again after something moves it. The renderers need nothing new: a part
//! is a plain object, and the carrier draws no triangles.
//!
//! The object's material dresses every part ([`dressed`]): its color
//! multiplies each part's color (white, the default for a model, shows the
//! file's colors), and a pattern or any part of the finish (metallic,
//! roughness, emissive, a map...) that is not the default replaces each
//! part's own.

use super::{Material, MeshId, Object, Pattern, Scene, DEFAULT_FINISH};
use crate::math::{Aabb, Vec3};
use crate::mesh::{Mesh, Vertex};

/// What a mesh is to the scene.
#[derive(Clone, Debug, Default)]
pub(super) enum Role {
    #[default]
    Plain,
    /// A model's invisible mesh: its parts' meshes, in order.
    Carrier(Box<[MeshId]>),
    /// One part of a model, and how it looks.
    Part(Material),
}

/// A part's material on an object whose own material is `tint` (see the module notes).
pub fn dressed(look: &Material, tint: &Material) -> Material {
    let c = tint.color;
    let mut out = look.clone();
    out.color = Vec3::new(look.color.x * c.x, look.color.y * c.y, look.color.z * c.z);
    if tint.pattern != Pattern::Plain {
        out.pattern = tint.pattern;
    }
    let Some(t) = tint.finish.as_deref() else { return out };
    // Each part of the object's finish that is not the default replaces the part's own.
    let (d, mut f) = (DEFAULT_FINISH, *look.finish());
    let pick = |own: &mut f32, tint: f32, default: f32| {
        if tint != default {
            *own = tint;
        }
    };
    pick(&mut f.metallic, t.metallic, d.metallic);
    pick(&mut f.roughness, t.roughness, d.roughness);
    pick(&mut f.reflectance, t.reflectance, d.reflectance);
    pick(&mut f.emissive_brightness, t.emissive_brightness, d.emissive_brightness);
    pick(&mut f.normal_scale, t.normal_scale, d.normal_scale);
    pick(&mut f.occlusion_strength, t.occlusion_strength, d.occlusion_strength);
    pick(&mut f.cutout, t.cutout, d.cutout);
    if t.emissive != d.emissive {
        f.emissive = t.emissive;
    }
    let m = t.maps;
    (f.maps.normal, f.maps.occlusion) = (m.normal.or(f.maps.normal), m.occlusion.or(f.maps.occlusion));
    (f.maps.metal_rough, f.maps.emissive) = (m.metal_rough.or(f.maps.metal_rough), m.emissive.or(f.maps.emissive));
    if f != *look.finish() {
        out.finish = Some(std::sync::Arc::new(f));
    }
    out
}

impl Scene {
    /// Stores a model made of `parts` (each mesh with its look) and returns
    /// its carrier's id, for [`Object::new`]. Empty parts are left out.
    pub fn add_model(&mut self, parts: Vec<(Mesh, Material)>) -> MeshId {
        let parts: Vec<(Mesh, Material)> = parts.into_iter().filter(|(m, _)| !m.triangles.is_empty()).collect();
        let bounds = Aabb::around(parts.iter().flat_map(|(m, _)| m.vertices.iter().map(|v| v.pos)));
        let corners = bounds.map_or(Vec::new(), |b| b.corners().to_vec());
        let carrier = Mesh {
            vertices: corners.into_iter().map(|pos| Vertex { pos, normal: Vec3::UP }).collect(),
            ..Mesh::default()
        };
        let carrier = self.add_mesh(carrier);
        let ids: Vec<MeshId> = parts
            .into_iter()
            .map(|(mesh, look)| {
                let id = self.add_mesh(mesh);
                self.roles[id.index()] = Role::Part(look);
                id
            })
            .collect();
        self.roles[carrier.index()] = Role::Carrier(ids.into());
        self.has_models = true;
        carrier
    }

    /// The part meshes of a model's carrier (none for any other mesh).
    pub fn parts_of(&self, mesh: MeshId) -> &[MeshId] {
        match &self.roles[mesh.index()] {
            Role::Carrier(parts) => parts,
            _ => &[],
        }
    }

    /// Whether object `index` is a drawn part of the model object before it.
    pub fn is_part(&self, index: usize) -> bool {
        matches!(self.roles[self.objects[index].mesh.index()], Role::Part(_))
    }

    /// The object a drawn part belongs to (its carrier), or `index` itself.
    pub fn owner(&self, index: usize) -> usize {
        let mut i = index;
        while i > 0 && self.is_part(i) {
            i -= 1;
        }
        if i == index || self.parts_of(self.objects[i].mesh).is_empty() {
            index
        } else {
            i
        }
    }

    /// After object `index` was pushed: a drawn copy of each of its parts.
    pub(super) fn push_parts(&mut self, index: usize) {
        let parts = self.parts_for(&self.objects[index]);
        self.objects.extend(parts);
    }

    /// The drawn parts of `carrier` (none for an object that isn't a model):
    /// what [`Scene::add`] puts right after it.
    pub fn parts_for(&self, carrier: &Object) -> Vec<Object> {
        self.parts_of(carrier.mesh)
            .iter()
            .map(|&id| {
                let Role::Part(look) = &self.roles[id.index()] else { unreachable!("a carrier lists only parts") };
                Object { mesh: id, material: dressed(look, &carrier.material), ..carrier.clone() }
            })
            .collect()
    }

    /// Puts the drawn parts of object `index` where it is now and dresses
    /// them in its material (nothing for an object that isn't a model).
    pub fn follow_parts(&mut self, index: usize) {
        let Some(carrier) = self.objects.get(index) else { return };
        let Role::Carrier(parts) = &self.roles[carrier.mesh.index()] else { return };
        if index + parts.len() >= self.objects.len() {
            return;
        }
        let (head, tail) = self.objects.split_at_mut(index + 1);
        let carrier = &head[index];
        for (part, &id) in tail.iter_mut().zip(parts) {
            let Role::Part(look) = &self.roles[id.index()] else { continue };
            if part.mesh != id {
                return; // not this object's parts (the list was changed by hand)
            }
            (part.position, part.rotation, part.scale, part.spin) =
                (carrier.position, carrier.rotation, carrier.scale, carrier.spin);
            part.slide.clone_from(&carrier.slide);
            (part.casts_shadow, part.layers) = (carrier.casts_shadow, carrier.layers);
            (part.opacity, part.shadow_opacity, part.order) = (carrier.opacity, carrier.shadow_opacity, carrier.order);
            part.material = dressed(look, &carrier.material);
            if part.name != carrier.name {
                part.name.clone_from(&carrier.name);
            }
        }
    }

    /// [`Scene::follow_parts`] for every model object (nothing without models).
    pub fn follow_all_parts(&mut self) {
        if !self.has_models {
            return;
        }
        for i in 0..self.objects.len() {
            if !self.parts_of(self.objects[i].mesh).is_empty() {
                self.follow_parts(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> (Scene, MeshId) {
        let mut scene = Scene::default();
        let red = Material::matte(Vec3::new(1.0, 0.0, 0.0));
        let blue = Material::shiny(Vec3::new(0.0, 0.0, 1.0), 2.0, 50.0);
        let parts = vec![(Mesh::cube(1.0), red.clone()), (Mesh::cube(1.0).fit(3.0), blue), (Mesh::default(), red)];
        let id = scene.add_model(parts);
        (scene, id)
    }

    #[test]
    fn a_model_object_draws_its_parts_after_it_and_they_follow_it() {
        let (mut scene, id) = model();
        assert_eq!(scene.parts_of(id).len(), 2, "the empty part is left out");
        assert!(scene.mesh(id).triangles.is_empty(), "the carrier draws nothing");
        let cube = scene.add_mesh(Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).named("cube"));
        let m = scene.add(Object::new(id, Material::matte(Vec3::new(0.5, 1.0, 1.0))).named("ship").at(1.0, 2.0, 3.0));
        assert_eq!((m, scene.objects.len()), (1, 4));
        let b = scene.object_bounds(m, 0.0).unwrap();
        assert!((b.size() - Vec3::splat(3.0)).length() < 1e-5, "the carrier's box holds every part");
        assert!(scene.is_part(2) && scene.is_part(3) && !scene.is_part(1));
        assert_eq!((scene.owner(3), scene.owner(1), scene.owner(0)), (1, 1, 0));
        assert_eq!(scene.objects[2].material.color, Vec3::new(0.5, 0.0, 0.0), "the tint multiplies");
        let blue_roughness = scene.objects[3].material.finish().roughness;
        assert!(blue_roughness < 0.5, "the part's own finish stays: {blue_roughness}");
        scene.objects[m].position = Vec3::new(9.0, 0.0, 0.0);
        scene.objects[m].material.finish_mut().metallic = 1.0;
        scene.follow_all_parts();
        assert_eq!(scene.objects[3].position, Vec3::new(9.0, 0.0, 0.0));
        let f = scene.objects[3].material.finish();
        assert_eq!((f.metallic, f.roughness, &*scene.objects[3].name), (1.0, blue_roughness, "ship"));
        assert_eq!(scene.objects[2].material.finish().metallic, 1.0, "the object's metallic dresses every part");
    }
}
