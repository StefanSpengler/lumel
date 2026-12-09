//! The scene as bounce light's rays see it: each mesh's triangles in a
//! tree of their own (`tree`), built once per mesh shape and kept while
//! its revision holds, and every object with a full shadow placed over
//! them by its model matrix in a small tree of object boxes, built again
//! only when an object moved, came or went. A ray is turned into each
//! object's own space instead of moving triangles, so a thousand copies of
//! a mesh cost one tree. Each object carries what a hit needs: its average
//! diffuse color (an image's smallest level) and its glow. Objects that
//! cast no shadow, or a see-through one's lighter shadow, neither block nor
//! send bounce light: the same objects the card's ray-traced shadows and
//! probes see (`gpu12::accel::casts_traced_shadow`).

use super::tree::{Ray, Tree};
use crate::math::{Mat3, Mat4, Vec3};
use crate::scene::{Pattern, Scene};
use std::sync::Arc;

/// One mesh's triangles (corner and two edges each) in its tree's order.
pub struct MeshTree {
    tree: Tree,
    tris: Vec<[Vec3; 3]>,
}

impl MeshTree {
    pub fn new(positions: &[Vec3], triangles: &[[u32; 3]]) -> MeshTree {
        let corners: Vec<[Vec3; 3]> = triangles.iter().map(|t| t.map(|i| positions[i as usize])).collect();
        let boxes: Vec<(Vec3, Vec3)> = corners.iter().map(|[a, b, c]| (a.min(*b).min(*c), a.max(*b).max(*c))).collect();
        let tree = Tree::new(&boxes);
        let tris = tree.order.iter().map(|&i| corners[i as usize]).map(|[a, b, c]| [a, b - a, c - a]).collect();
        // Leaves now index `tris` directly.
        let tree = Tree { order: (0..tree.order.len() as u32).collect(), ..tree };
        MeshTree { tree, tris }
    }

    /// The nearest triangle hit within `reach`: its distance (in the ray's
    /// own units), its index and whether the ray met its front.
    fn nearest(&self, ray: &Ray, reach: f32) -> Option<(f32, u32, bool)> {
        let mut best: Option<(f32, u32, bool)> = None;
        self.tree.walk(ray, reach, |i, reach| {
            if let Some((t, front)) = meets(ray, &self.tris[i as usize], reach) {
                // A two-sided surface is two triangles in one place: its front wins the tie.
                let better = match best {
                    None => true,
                    Some((b, _, bf)) => t < b * (1.0 - 1e-5) || (t <= b * (1.0 + 1e-5) && front && !bf),
                };
                if better {
                    best = Some((t, i, front));
                    return Some(t * (1.0 + 1e-5));
                }
            }
            Some(reach)
        });
        best
    }

    fn blocked(&self, ray: &Ray, reach: f32) -> bool {
        let mut hit = false;
        self.tree.walk(ray, reach, |i, reach| match meets(ray, &self.tris[i as usize], reach) {
            Some(_) => {
                hit = true;
                None
            }
            None => Some(reach),
        });
        hit
    }

    /// Triangle `i`'s normal by its winding (not unit), in the mesh's space.
    fn normal(&self, i: u32) -> Vec3 {
        let [_, e1, e2] = self.tris[i as usize];
        e1.cross(e2)
    }
}

/// How near a hit may be, metres: a ray starting on a surface (a probe on
/// a wall's face) doesn't meet it, whichever way rounding goes, here and
/// on the card (`bounce_rays.hlsl`'s `TMin`).
pub const NEAREST: f32 = 1e-4;

/// Möller-Trumbore, both faces: the distance of a hit in `(NEAREST, reach]`,
/// and whether it is the front (counter-clockwise seen from the ray).
#[inline(always)]
fn meets(ray: &Ray, [a, e1, e2]: &[Vec3; 3], reach: f32) -> Option<(f32, bool)> {
    let p = ray.d.cross(*e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = ray.o - *a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(*e1);
    let v = ray.d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > NEAREST && t <= reach).then_some((t, det > 0.0))
}

/// An opaque object placed in the world.
struct Placed {
    mesh: Arc<MeshTree>,
    /// World to the object's space: `local = to_local * (world - at)`.
    to_local: Mat3,
    at: Vec3,
    /// The object's space to the world for normals (inverse transpose).
    normals: Mat3,
    /// A mirroring matrix turns its windings round.
    mirrored: bool,
    /// What a hit on it shows: diffuse color, glow.
    albedo: Vec3,
    glow: Vec3,
}

/// Whether `o` blocks and sends bounce light: a full shadow (as the card's traced shadows count).
pub fn takes_part(o: &crate::scene::Object) -> bool {
    o.shadow_cells() == crate::scene::SHADOW_CELLS
}

/// What a ray met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    /// Unit, facing back along the ray on a front hit.
    pub normal: Vec3,
    pub front: bool,
    pub albedo: Vec3,
    pub glow: Vec3,
}

/// The scene for rays, kept between frames.
#[derive(Default)]
pub struct World {
    /// Per mesh: its tree and the revision it was built from.
    meshes: Vec<Option<([u64; 2], Arc<MeshTree>)>>,
    placed: Vec<Placed>,
    top: Option<Tree>,
    /// What the placement was made from (each object's matrix and look), to skip rebuilding it.
    key: Vec<u32>,
    /// How many times meshes' trees were built (tests hold the keeping to it).
    pub builds: usize,
}

/// The average diffuse color of `o`'s material: its color times its image's smallest level, without metal.
pub fn albedo(scene: &Scene, o: &crate::scene::Object) -> Vec3 {
    let m = &o.material;
    let base = match m.pattern {
        Pattern::Checker(c) => (m.color + c.color) * 0.5,
        Pattern::Texture(t) => {
            let mean = scene.textures.get(t.index as usize).and_then(|tex| tex.mips.last()).map(|mip| {
                let table = crate::render::sample::srgb_to_linear();
                let mut sum = Vec3::ZERO;
                for c in &mip.texels {
                    sum += Vec3::new(table[c[0] as usize], table[c[1] as usize], table[c[2] as usize]);
                }
                sum * (1.0 / mip.texels.len().max(1) as f32)
            });
            m.color * mean.unwrap_or(Vec3::splat(0.5))
        }
        Pattern::Plain => m.color,
        Pattern::Missing => Vec3::splat(0.5),
    };
    base * (1.0 - m.finish().metallic)
}

/// The inverse of an affine matrix's upper 3x3 (the transpose of its normal matrix).
fn inverse3(normals: &Mat3) -> Mat3 {
    let n = &normals.m;
    Mat3 { m: std::array::from_fn(|r| std::array::from_fn(|c| n[c][r])) }
}

impl World {
    /// Brings the placement up to `scene` at `time`: trees for new or
    /// changed meshes, the objects' tree again only when something moved.
    pub fn update(&mut self, scene: &Scene, time: f32, threads: usize) {
        let revisions = scene.revisions();
        self.meshes.resize_with(scene.meshes().len(), || None);
        self.meshes.truncate(scene.meshes().len());
        let models: Vec<Option<Mat4>> = scene
            .objects
            .iter()
            .map(|o| {
                let mesh = &scene.meshes()[o.mesh.index()];
                (takes_part(o) && !mesh.triangles.is_empty()).then(|| o.model_matrix(time))
            })
            .collect();
        let mut key = Vec::with_capacity(models.len() * 17);
        for (o, m) in scene.objects.iter().zip(&models) {
            key.push(o.mesh.index() as u32);
            if let Some(m) = m {
                key.extend(m.m[..3].iter().flatten().map(|v| v.to_bits()));
                let r = revisions[o.mesh.index()];
                key.extend([r[0] as u32, r[1] as u32]);
                let (a, g) = (albedo(scene, o), o.material.finish().glow());
                key.extend([a.x, a.y, a.z, g.x, g.y, g.z].map(f32::to_bits));
            }
        }
        if key == self.key && self.top.is_some() {
            return;
        }
        self.key = key;
        // The meshes whose trees are missing or out of date, each once, built side by side.
        let mut stale: Vec<usize> = scene
            .objects
            .iter()
            .zip(&models)
            .filter(|(_, m)| m.is_some())
            .map(|(o, _)| o.mesh.index())
            .filter(|&i| !matches!(&self.meshes[i], Some((r, _)) if *r == revisions[i]))
            .collect();
        stale.sort_unstable();
        stale.dedup();
        let built = crate::render::parallel::run_each(stale.clone(), threads, |i| {
            let source = &scene.meshes()[i];
            let positions: Vec<Vec3> = source.vertices.iter().map(|v| v.pos).collect();
            Arc::new(MeshTree::new(&positions, &source.triangles))
        });
        self.builds += built.len();
        for (i, tree) in stale.into_iter().zip(built) {
            self.meshes[i] = Some((revisions[i], tree));
        }
        self.placed.clear();
        let mut boxes = Vec::new();
        for (index, (o, m)) in scene.objects.iter().zip(&models).enumerate() {
            let Some(m) = m else { continue };
            let i = o.mesh.index();
            let Some((_, mesh)) = &self.meshes[i] else { continue };
            let mesh = mesh.clone();
            let Some(b) = scene.placed_bounds(index, m) else { continue };
            let normals = m.normal_matrix();
            let a = &m.m;
            let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
                - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
                + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
            if det.abs() < 1e-12 {
                continue; // squashed flat: nothing for a ray to meet
            }
            boxes.push((b.min, b.max));
            self.placed.push(Placed {
                mesh,
                to_local: inverse3(&normals),
                at: Vec3::new(a[0][3], a[1][3], a[2][3]),
                normals,
                mirrored: det < 0.0,
                albedo: albedo(scene, o),
                glow: o.material.finish().glow(),
            });
        }
        self.top = Some(Tree::new(&boxes));
    }

    /// The nearest surface along the unit `dir` from `origin` within `reach`.
    pub fn nearest(&self, origin: Vec3, dir: Vec3, reach: f32) -> Option<Hit> {
        let top = self.top.as_ref()?;
        let ray = Ray::new(origin, dir);
        let mut best: Option<(f32, usize, u32, bool)> = None;
        top.walk(&ray, reach, |i, reach| {
            let p = &self.placed[i as usize];
            let local = Ray::new(p.to_local.mul_vec(origin - p.at), p.to_local.mul_vec(dir));
            if let Some((t, tri, front)) = p.mesh.nearest(&local, reach) {
                let better = match best {
                    None => true,
                    Some((b, _, _, bf)) => {
                        t < b * (1.0 - 1e-5) || (t <= b * (1.0 + 1e-5) && (front != p.mirrored) && !bf)
                    }
                };
                if better {
                    best = Some((t, i as usize, tri, front != p.mirrored));
                    return Some((t * (1.0 + 1e-5)).min(reach));
                }
            }
            Some(reach)
        });
        let (t, i, tri, front) = best?;
        let p = &self.placed[i];
        let n = p.normals.mul_vec(p.mesh.normal(tri)) * if p.mirrored { -1.0 } else { 1.0 };
        let n = n.normalize();
        Some(Hit { t, normal: if front { n } else { -n }, front, albedo: p.albedo, glow: p.glow })
    }

    /// Whether anything lies along the unit `dir` from `origin` within `reach`.
    pub fn blocked(&self, origin: Vec3, dir: Vec3, reach: f32) -> bool {
        let Some(top) = self.top.as_ref() else { return false };
        let ray = Ray::new(origin, dir);
        let mut hit = false;
        top.walk(&ray, reach, |i, reach| {
            let p = &self.placed[i as usize];
            let local = Ray::new(p.to_local.mul_vec(origin - p.at), p.to_local.mul_vec(dir));
            if p.mesh.blocked(&local, reach) {
                hit = true;
                return None;
            }
            Some(reach)
        });
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    fn scene_with_box(at: Vec3, scale: f32) -> Scene {
        let mut scene = Scene::default();
        let mesh = scene.add_mesh(Mesh::cube(1.0));
        let material = Material::matte(Vec3::new(0.5, 0.25, 1.0));
        scene.add(Object::new(mesh, material).at(at.x, at.y, at.z).scaled(scale, scale, scale));
        scene
    }

    #[test]
    fn a_ray_meets_a_placed_box_at_its_face_and_sees_its_front() {
        let scene = scene_with_box(Vec3::new(0.0, 0.0, -5.0), 2.0);
        let mut world = World::default();
        world.update(&scene, 0.0, 2);
        let hit = world.nearest(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 100.0).expect("the box is ahead");
        // A unit cube scaled by 2 reaches 1 from its center: its near face is at z -4.
        assert!((hit.t - 4.0).abs() < 1e-4, "{hit:?}");
        assert!(hit.front);
        assert!((hit.normal - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-4);
        assert_eq!(hit.albedo, Vec3::new(0.5, 0.25, 1.0));
        assert!(world.nearest(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 100.0).is_none());
        assert!(world.blocked(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 100.0));
        assert!(!world.blocked(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 3.0), "beyond its reach");
        // From inside, the ray meets a back face.
        let inside = world.nearest(Vec3::new(0.0, 0.0, -5.0), Vec3::UP, 100.0).unwrap();
        assert!(!inside.front && (inside.t - 1.0).abs() < 1e-4);
    }

    #[test]
    fn meshes_are_kept_while_nothing_changes_and_moves_rebuild_only_the_placement() {
        let mut scene = scene_with_box(Vec3::ZERO, 1.0);
        let mut world = World::default();
        world.update(&scene, 0.0, 2);
        world.update(&scene, 0.0, 2);
        assert_eq!(world.builds, 1);
        scene.objects[0].position = Vec3::new(3.0, 0.0, 0.0);
        world.update(&scene, 0.0, 2);
        assert_eq!(world.builds, 1, "the mesh's tree is kept");
        assert!(world.nearest(Vec3::new(3.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0), 100.0).is_some());
    }
}
