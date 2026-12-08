//! What each pass draws this frame. Culling picks the objects that can show
//! up in the scene pass and in the shadow pass; those are grouped by mesh
//! (one instanced draw per mesh and pass; in the scene pass a mesh shown
//! both plain and with images is two, as those take other shaders) and their
//! [`Instance`] data goes into one buffer, written with one map per frame.
//!
//! Groups are drawn in the order the scene first uses their mesh, so the
//! floor, added last, is drawn last; within a group, objects keep the
//! scene's order. That is [`Scene::draw_order`], which the CPU follows too,
//! so on equal depths the same object shows on both. Every list is sized by the scene and kept between frames,
//! and an object's placement is kept until it moves (or, if it spins, until
//! the time changes), so once a scene has been drawn a frame allocates
//! nothing, wherever the camera goes.

use super::constants::{placement, Instance, Slot};
use super::cull::{object_radius, Frustum};
use super::meshes::Meshes;
use crate::math::Vec3;
use crate::scene::{Layers, Object, Pattern, Scene};
use crate::sys::d3d11::*;

/// Bytes per instance in the instance buffer.
pub const INSTANCE_STRIDE: u32 = std::mem::size_of::<Instance>() as u32;

/// One instanced draw: `count` objects with mesh `mesh`, from instance `start`.
#[derive(Clone, Copy, Debug)]
pub struct Batch {
    pub mesh: usize,
    pub start: u32,
    pub count: u32,
    /// They show images (or the missing checker): the scene pass draws them
    /// with the textured shaders. Always false in the shadow pass.
    pub textured: bool,
}

/// Which group an object is drawn in: two per mesh, plain then textured.
/// The shadow pass doesn't tell them apart.
fn group(mesh: usize, textured: bool) -> usize {
    mesh * 2 + textured as usize
}

/// What [`Instances::prepare`] culls against.
pub struct Views<'a> {
    pub camera: &'a Frustum,
    /// The sun's shadow box, or `None` without shadows.
    pub sun: Option<&'a Frustum>,
    /// Off draws everything (the same picture, slower).
    pub cull: bool,
    /// Layers the camera doesn't show: their objects stay out of the scene
    /// pass (they still cast shadows).
    pub hide: Layers,
    /// Each shadowed spot's place and range: casters touching one go into
    /// the spot tiles' pass.
    pub spots: &'a [(Vec3, f32)],
}

/// The objects one pass draws: their indices in scene order, and how many are in each [`group`].
#[derive(Default)]
struct Picked {
    objects: Vec<u32>,
    per_group: Vec<u32>,
    /// Where each group's next instance goes while writing.
    cursor: Vec<u32>,
}

impl Picked {
    fn reset(&mut self, objects: usize, meshes: usize) {
        self.objects.clear();
        self.objects.reserve(objects);
        self.per_group.clear();
        self.per_group.resize(meshes * 2, 0);
        self.cursor.resize(meshes * 2, 0);
    }

    fn add(&mut self, object: usize, group: usize) {
        self.objects.push(object as u32);
        self.per_group[group] += 1;
    }
}

/// An object's placement as last worked out, and what it was worked out from.
#[derive(Clone, Copy)]
struct Placed {
    position: Vec3,
    rotation: Vec3,
    scale: Vec3,
    spin: Vec3,
    /// A physics body's quaternion at `time` (zeros for anything else).
    turn: [f32; 4],
    time: f32,
    rows: [[f32; 4]; 6],
}

/// Matches no object (NaN equals nothing), so the first use works it out.
const NOT_PLACED: Placed = Placed {
    position: Vec3::splat(f32::NAN),
    rotation: Vec3::ZERO,
    scale: Vec3::ZERO,
    spin: Vec3::ZERO,
    turn: [0.0; 4],
    time: 0.0,
    rows: [[0.0; 4]; 6],
};

#[derive(Default)]
pub struct Instances {
    scene_picked: Picked,
    shadow_picked: Picked,
    spot_picked: Picked,
    /// Meshes in the order the scene first uses them, and which are in it.
    order: Vec<usize>,
    seen: Vec<bool>,
    /// Per object.
    placed: Vec<Placed>,
    buffer: Option<(Buffer, usize)>,
    /// This frame's draws for each pass.
    pub scene: Vec<Batch>,
    pub shadow: Vec<Batch>,
    /// What the spot shadow tiles draw (each tile all of them).
    pub spot: Vec<Batch>,
    /// Triangles in the whole scene, drawn or not.
    pub triangles: usize,
}

impl Instances {
    /// The buffer holding this frame's instances (`None` before anything was drawn).
    pub fn buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref().map(|(b, _)| b)
    }

    /// Culls `scene` at animation `time`, groups what is left and uploads its
    /// instances; `images` says where each scene image is on the card.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &Device,
        ctx: &Context,
        scene: &Scene,
        meshes: &Meshes,
        images: &[Slot],
        time: f32,
        views: Views,
    ) -> Result<(), String> {
        self.pick(scene, meshes, time, views);
        let total = self.scene_picked.objects.len() + self.shadow_picked.objects.len() + self.spot_picked.objects.len();
        let mut next = 0;
        for (picked, batches) in [
            (&mut self.scene_picked, &mut self.scene),
            (&mut self.shadow_picked, &mut self.shadow),
            (&mut self.spot_picked, &mut self.spot),
        ] {
            batches.clear();
            for &mesh in &self.order {
                for textured in [false, true] {
                    let g = group(mesh, textured);
                    let count = picked.per_group[g];
                    picked.cursor[g] = next;
                    if count > 0 {
                        batches.push(Batch { mesh, start: next, count, textured });
                        next += count;
                    }
                }
            }
        }
        if total == 0 {
            return Ok(());
        }
        if !matches!(&self.buffer, Some((_, capacity)) if *capacity >= total) {
            let capacity = total.next_power_of_two().max(1024);
            let desc = BufferDesc {
                byte_width: (capacity * INSTANCE_STRIDE as usize) as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.buffer = Some((device.buffer(&desc, None)?, capacity));
        }
        let (buffer, capacity) = self.buffer.as_ref().expect("made above");
        let mapped = ctx.map(&buffer.0, MAP_WRITE_DISCARD)?;
        // SAFETY: the mapped buffer holds `capacity` instances and stays mapped until `unmap` below.
        let out = unsafe { std::slice::from_raw_parts_mut(mapped.data.cast::<Instance>(), *capacity) };
        let passes = [(&mut self.scene_picked, true), (&mut self.shadow_picked, false), (&mut self.spot_picked, false)];
        for (picked, pass_tells_apart) in passes {
            for &i in &picked.objects {
                let (i, object) = (i as usize, &scene.objects[i as usize]);
                let mesh = object.mesh.index();
                let image = match object.material.pattern {
                    Pattern::Texture(t) => images.get(t.index as usize).copied().flatten(),
                    _ => None,
                };
                let uv = meshes.meshes[mesh].as_ref().is_some_and(|m| m.has_uvs());
                let next = &mut picked.cursor[group(mesh, pass_tells_apart && object.material.is_textured())];
                out[*next as usize] = Instance::new(object, i, place(&mut self.placed[i], object, time), image, uv);
                *next += 1;
            }
        }
        ctx.unmap(&buffer.0);
        Ok(())
    }

    /// Lists the objects each pass can see, and the meshes in scene order.
    fn pick(&mut self, scene: &Scene, meshes: &Meshes, time: f32, views: Views) {
        let (objects, mesh_count) = (scene.objects.len(), meshes.meshes.len());
        self.scene_picked.reset(objects, mesh_count);
        self.shadow_picked.reset(objects, mesh_count);
        self.spot_picked.reset(objects, mesh_count);
        self.seen.clear();
        self.seen.resize(mesh_count, false);
        self.order.clear();
        self.placed.resize(objects, NOT_PLACED);
        self.triangles = 0;
        for (i, object) in scene.objects.iter().enumerate() {
            let m = object.mesh.index();
            let Some(mesh) = &meshes.meshes[m] else { continue };
            self.triangles += mesh.index_count as usize / 3;
            if !self.seen[m] {
                self.seen[m] = true;
                self.order.push(m);
            }
            let radius = object_radius(mesh.radius, object.scale);
            let position = object.position_at(time);
            if object.layers & views.hide == 0 && (!views.cull || views.camera.touches(position, radius)) {
                self.scene_picked.add(i, group(m, object.material.is_textured()));
            }
            if let Some(sun) = views.sun.filter(|_| object.casts_shadow) {
                if !views.cull || sun.touches(position, radius) {
                    self.shadow_picked.add(i, group(m, false));
                }
            }
            let near_spot = |&(at, range): &(Vec3, f32)| (position - at).length() <= radius + range;
            if object.casts_shadow && !views.spots.is_empty() && (!views.cull || views.spots.iter().any(near_spot)) {
                self.spot_picked.add(i, group(m, false));
            }
        }
    }
}

/// The object's placement rows at `time`, kept from the last time they were
/// worked out if the object hasn't moved since (and, if it spins, for the
/// same `time`: a spinning object drawn in both passes is placed once).
/// The rows depend only on where it is at `time` (slid), its turn (a
/// slide's quaternion at `time`, for a physics body), size and spin.
fn place<'a>(placed: &'a mut Placed, o: &Object, time: f32) -> &'a [[f32; 4]; 6] {
    let position = o.position_at(time);
    let turn = o.slide.as_ref().and_then(|s| s.turn_quat(time)).unwrap_or([0.0; 4]);
    let same = placed.position == position
        && placed.rotation == o.rotation
        && placed.scale == o.scale
        && placed.spin == o.spin
        && placed.turn == turn
        && (o.spin == Vec3::ZERO || placed.time == time);
    if !same {
        let rows = placement(o, time);
        *placed = Placed { position, rotation: o.rotation, scale: o.scale, spin: o.spin, turn, time, rows };
    }
    &placed.rows
}
