//! What each pass draws this frame. Culling picks the objects that can show
//! up in the scene pass and in each sun zone's shadow pass
//! (`cascades::Zones::casts`, the CPU's own test and sphere); those are grouped by mesh
//! (one instanced draw per mesh and pass; in the scene pass a mesh shown
//! both plain and with images is two, as those take other shaders) and their
//! [`Instance`] data goes into one buffer, written with one map per frame.
//!
//! In a lit view, see-through objects stay out of the groups: each is a
//! single draw ([`SeeDraw`]) in the order `render::translucent::order` gives;
//! so is each shadow caster with a lighter shadow ([`CellsDraw`]). Their
//! instances go after every group's.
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
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::casters;
use crate::render::still_plan::{Cache, Kind};
use crate::render::translucent::Translucent;
use crate::scene::{Layers, Object, Pattern, Scene, SHADOW_CELLS};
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

/// One see-through object's draw (`render::translucent`): its one instance,
/// its opacity, and whether its mesh is closed (then its inside first).
#[derive(Clone, Copy, Debug)]
pub struct SeeDraw {
    pub object: u32,
    pub batch: Batch,
    pub opacity: f32,
    pub closed: bool,
}

/// One shadow caster with a lighter shadow: its one instance and the
/// pattern cells it covers (1 to 8).
#[derive(Clone, Copy, Debug)]
pub struct CellsDraw {
    pub object: u32,
    pub batch: Batch,
    pub cells: u8,
}

/// Which group an object is drawn in: two per mesh, plain then textured.
/// The shadow pass doesn't tell them apart.
fn group(mesh: usize, textured: bool) -> usize {
    mesh * 2 + textured as usize
}

/// What [`Instances::prepare`] culls against.
pub struct Views<'a> {
    pub camera: &'a Frustum,
    /// The sun's zones (each its own shadow pass), or `None` without sun shadows.
    pub sun: Option<&'a Zones>,
    /// Off draws everything (the same picture, slower).
    pub cull: bool,
    /// Layers the camera doesn't show: their objects stay out of the scene
    /// pass (they still cast shadows).
    pub hide: Layers,
    /// Each shadowed spot's place and range: casters touching one go into
    /// the spot tiles' pass.
    pub spots: &'a [(Vec3, f32)],
    /// The see-through objects in drawing order (`translucent::order`): in
    /// a lit view they are drawn one by one after the sky, not with the
    /// rest; empty in a debug view, which draws them as any.
    pub see: &'a [Translucent],
    /// A lit view: see-through objects (even ones not drawn) stay out of the scene groups.
    pub lit: bool,
    /// The shadow cache (`render::still_plan`) and which zones draw from a
    /// layer: their still casters go in the zone's second list (zone + 4),
    /// only those the frame draws into the layer.
    pub still: Option<(&'a Cache, [bool; MAX_CASCADES])>,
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
    /// Per sun zone, then per zone its still casters for its layer ([`Views::still`]).
    shadow_picked: [Picked; 2 * MAX_CASCADES],
    spot_picked: Picked,
    /// Meshes in the order the scene first uses them, and which are in it.
    order: Vec<usize>,
    seen: Vec<bool>,
    /// Per object.
    placed: Vec<Placed>,
    buffer: Option<(Buffer, usize)>,
    /// This frame's draws for each pass.
    pub scene: Vec<Batch>,
    /// Per sun zone, then per zone its still casters for its layer.
    pub shadow: [Vec<Batch>; 2 * MAX_CASCADES],
    /// What the spot shadow tiles draw (each tile all of them).
    pub spot: Vec<Batch>,
    /// The see-through objects in view, in drawing order.
    pub see: Vec<SeeDraw>,
    /// The casters with a lighter shadow, in each sun zone's map and in the spot tiles.
    pub shadow_cells: [Vec<CellsDraw>; 2 * MAX_CASCADES],
    pub spot_cells: Vec<CellsDraw>,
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
        let singles = self.see.len() + self.shadow_cells.iter().map(Vec::len).sum::<usize>() + self.spot_cells.len();
        let total = self.scene_picked.objects.len()
            + self.shadow_picked.iter().map(|p| p.objects.len()).sum::<usize>()
            + self.spot_picked.objects.len()
            + singles;
        let mut next = 0;
        let passes = [(&mut self.scene_picked, &mut self.scene), (&mut self.spot_picked, &mut self.spot)];
        for (picked, batches) in passes.into_iter().chain(self.shadow_picked.iter_mut().zip(&mut self.shadow)) {
            batches.clear();
            // Room for every group, made once (a zone's still casters first come frames later).
            batches.reserve(self.order.len() * 2);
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
        let passes = [(&mut self.scene_picked, true), (&mut self.spot_picked, false)];
        let zones = self.shadow_picked.iter_mut().map(|p| (p, false));
        for (picked, pass_tells_apart) in passes.into_iter().chain(zones) {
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
        // The single draws after every group: see-through objects, then the lighter shadows.
        let singles = self.see.iter_mut().map(|d| (d.object, &mut d.batch));
        let cells =
            self.shadow_cells.iter_mut().flatten().chain(&mut self.spot_cells).map(|d| (d.object, &mut d.batch));
        for (i, batch) in singles.chain(cells) {
            let (i, object) = (i as usize, &scene.objects[i as usize]);
            let image = match object.material.pattern {
                Pattern::Texture(t) if batch.textured => images.get(t.index as usize).copied().flatten(),
                _ => None,
            };
            let uv = meshes.meshes[batch.mesh].as_ref().is_some_and(|m| m.has_uvs());
            out[next as usize] = Instance::new(object, i, place(&mut self.placed[i], object, time), image, uv);
            batch.start = next;
            next += 1;
        }
        ctx.unmap(&buffer.0);
        Ok(())
    }

    /// Lists the objects each pass can see, and the meshes in scene order.
    fn pick(&mut self, scene: &Scene, meshes: &Meshes, time: f32, views: Views) {
        let (objects, mesh_count) = (scene.objects.len(), meshes.meshes.len());
        self.scene_picked.reset(objects, mesh_count);
        self.shadow_picked.iter_mut().for_each(|p| p.reset(objects, mesh_count));
        self.spot_picked.reset(objects, mesh_count);
        self.seen.clear();
        self.seen.resize(mesh_count, false);
        self.order.clear();
        self.placed.resize(objects, NOT_PLACED);
        self.triangles = 0;
        self.see.clear();
        self.shadow_cells.iter_mut().for_each(Vec::clear);
        self.spot_cells.clear();
        let single = |mesh: usize| Batch { mesh, start: 0, count: 1, textured: false };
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
            let drawn_alone = views.lit && object.translucent();
            if !drawn_alone
                && object.layers & views.hide == 0
                && (!views.cull || views.camera.touches(position, radius))
            {
                self.scene_picked.add(i, group(m, object.material.is_textured()));
            }
            let cells = object.shadow_cells();
            let (object_index, batch) = (i as u32, single(m));
            if let Some(zones) = views.sun.filter(|_| cells > 0) {
                // The CPU's sphere and test, so both draw the same casters into each zone.
                let (center, reach) = casters::sphere(scene, i, time).unwrap_or((position, radius));
                // Culling off still leaves out casters below a zone's smallest size: that changes pixels.
                let keep = |z: usize| match views.cull {
                    true => zones.casts(z, center, reach),
                    false => zones.big_enough(z, reach),
                };
                // A zone with a layer: still casters into the layer where it is drawn again, the rest as moving.
                let list = |z: usize| match views.still.filter(|s| s.1[z]).map(|s| s.0.kind(z, i, zones)) {
                    None | Some(Kind::Moving) => keep(z).then_some(z),
                    Some(Kind::Kept(true)) => zones.big_enough(z, reach).then_some(z + MAX_CASCADES),
                    Some(Kind::Kept(false)) => None,
                };
                for z in (0..zones.count).filter_map(list) {
                    match cells {
                        SHADOW_CELLS => self.shadow_picked[z].add(i, group(m, false)),
                        _ => self.shadow_cells[z].push(CellsDraw { object: object_index, batch, cells }),
                    }
                }
            }
            let near_spot = |&(at, range): &(Vec3, f32)| (position - at).length() <= radius + range;
            if cells > 0 && !views.spots.is_empty() && (!views.cull || views.spots.iter().any(near_spot)) {
                match cells {
                    SHADOW_CELLS => self.spot_picked.add(i, group(m, false)),
                    _ => self.spot_cells.push(CellsDraw { object: object_index, batch, cells }),
                }
            }
        }
        // See-through objects in their drawing order (`order` left out hidden layers already).
        for t in views.see {
            let object = &scene.objects[t.index];
            let m = object.mesh.index();
            let Some(mesh) = &meshes.meshes[m] else { continue };
            let radius = object_radius(mesh.radius, object.scale);
            if !views.cull || views.camera.touches(object.position_at(time), radius) {
                let batch = Batch { textured: object.material.is_textured(), ..single(m) };
                let closed = scene.mesh_closed(object.mesh);
                self.see.push(SeeDraw { object: t.index as u32, batch, opacity: object.opacity, closed });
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
