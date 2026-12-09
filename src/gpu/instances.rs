//! What each pass draws this frame. Culling picks the objects that can show
//! up in the scene pass and in each sun zone's shadow pass
//! (`cascades::Zones::casts`, the CPU's own test and sphere); those are grouped by mesh
//! (one instanced draw per mesh and pass; in the scene pass a mesh shown
//! plain, with images and as a cutout is three, as those take other
//! shaders; the cutouts' groups come after all the rest, [`group_order`]) and
//! their numbers go into one instance stream, written with one map per
//! frame: each object's row (placement and material) stays on the card
//! (`objects.rs`) and the vertex shaders read it by that number.
//!
//! In a lit view, see-through objects stay out of the groups: each is a
//! single draw ([`SeeDraw`]) in the order `render::translucent::order` gives;
//! so is each shadow caster with a lighter shadow ([`CellsDraw`]). Their
//! instances go after every group's.
//!
//! Groups are drawn in the order the scene first uses their mesh, so the
//! floor, added last, is drawn last; within a group, objects keep the
//! scene's order. That is [`Scene::draw_order`], which the CPU follows too,
//! so on equal depths the same object shows on both. Every list is sized by
//! the scene and kept between frames, so once a scene has been drawn a frame
//! allocates nothing, wherever the camera goes.

use super::constants::Slot;
use super::cull::{object_radius, Frustum};
use super::culling::{self, Culling};
use super::meshes::Meshes;
use super::objects::Objects;
use crate::math::Vec3;
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::casters;
use crate::render::translucent::Translucent;
use crate::scene::{Layers, Scene, SHADOW_CELLS};
use crate::sys::d3d11::*;

/// Bytes per instance in the instance stream: the object's number.
pub const INSTANCE_STRIDE: u32 = 4;

/// One instanced draw: `count` objects with mesh `mesh`, from instance `start`.
#[derive(Clone, Copy, Debug)]
pub struct Batch {
    pub mesh: usize,
    pub start: u32,
    pub count: u32,
    /// They show images (or the missing checker): the scene pass draws them
    /// with the textured shaders. Always false in the shadow pass.
    pub textured: bool,
    /// Cutouts (`Material::cutout`; textured too): every pass draws them
    /// with its alpha-testing shaders, the shadow passes included.
    pub cutout: bool,
    /// Culled on the card (`culling.rs`): its draw arguments' byte offset,
    /// its instances in the card's lists (`start` and `count` unused).
    pub indirect: Option<u32>,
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

/// Group kinds: three per mesh. The shadow passes tell only cutouts apart.
pub const PLAIN: usize = 0;
pub const TEXTURED: usize = 1;
pub const CUTOUT: usize = 2;
/// Groups per mesh.
pub const KINDS: usize = 3;

/// Which group an object is drawn in: [`KINDS`] per mesh.
pub fn group(mesh: usize, kind: usize) -> usize {
    mesh * KINDS + kind
}

/// The kind of group a material draws in: a cutout, one with images, or plain.
pub fn kind_of(material: &crate::scene::Material) -> usize {
    match (material.cutout().is_some(), material.is_textured()) {
        (true, _) => CUTOUT,
        (false, true) => TEXTURED,
        (false, false) => PLAIN,
    }
}

/// The kind of group a material casts its shadow in: a cutout or plain.
pub fn shadow_kind(material: &crate::scene::Material) -> usize {
    if material.cutout().is_some() {
        CUTOUT
    } else {
        PLAIN
    }
}

/// The groups in drawing order, as (mesh, kind), for meshes in `order`:
/// each mesh's plain and textured, then every mesh's cutouts, so the
/// alpha-tested draws (which cost the card its early depth test) come after
/// everything that covers. `Scene::draw_order` is the same order.
pub fn group_order(order: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    order.iter().flat_map(|&m| [(m, PLAIN), (m, TEXTURED)]).chain(order.iter().map(|&m| (m, CUTOUT)))
}

/// What culling and grouping need to know of a mesh on whichever card holds it.
#[derive(Clone, Copy, Debug)]
pub struct MeshShape {
    pub index_count: u32,
    /// The farthest vertex from the mesh's origin (`cull::object_radius`).
    pub radius: f32,
    /// Images on it go by its UVs.
    pub uvs: bool,
}

/// A card's meshes, as [`Instances`] sees them (the Direct3D 11 and 12 renderers both have one).
pub trait MeshInfo {
    /// How many meshes (the scene's count).
    fn count(&self) -> usize;
    /// Mesh `i`'s shape; `None` for an empty mesh.
    fn shape(&self, i: usize) -> Option<MeshShape>;
}

impl MeshInfo for Meshes {
    fn count(&self) -> usize {
        self.meshes.len()
    }

    fn shape(&self, i: usize) -> Option<MeshShape> {
        let m = self.meshes.get(i)?.as_ref()?;
        Some(MeshShape { index_count: m.index_count, radius: m.radius, uvs: m.has_uvs() })
    }
}

/// How a frame's groups are culled ([`Instances::plan`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// On the CPU: this many numbers to write ([`Instances::write`]).
    Cpu(usize),
    /// On the card (`culling.rs`): the CPU writes only the single draws' numbers.
    Card,
}

/// What [`Instances::prepare`] culls against.
#[derive(Clone, Copy)]
pub struct Views<'a> {
    pub camera: &'a Frustum,
    /// The sun's zones (each its own shadow pass), or `None` without sun shadows.
    pub sun: Option<&'a Zones>,
    /// The zones drawn again this frame: a kept zone (`render::zone_keep`)
    /// draws nothing, so no caster is listed for it.
    pub redraw: [bool; MAX_CASCADES],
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
    /// The scene pass writes the per-pixel outputs (`gbuffer.rs`), whose
    /// motion stream needs [`Instances::scene_objects`]: culled on the CPU.
    pub outputs: bool,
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
        self.per_group.resize(meshes * KINDS, 0);
        self.cursor.resize(meshes * KINDS, 0);
    }

    fn add(&mut self, object: usize, group: usize) {
        self.objects.push(object as u32);
        self.per_group[group] += 1;
    }
}

#[derive(Default)]
pub struct Instances {
    scene_picked: Picked,
    /// Per sun zone.
    shadow_picked: [Picked; MAX_CASCADES],
    spot_picked: Picked,
    /// The scene pass's objects that cast no shadow (contact shadows step over them).
    unshadowed_picked: Picked,
    /// Meshes in the order the scene first uses them, and which are in it.
    order: Vec<usize>,
    seen: Vec<bool>,
    /// Every object's row, on the card.
    pub objects: Objects,
    buffer: Option<(Buffer, usize)>,
    /// This frame's draws for each pass.
    pub scene: Vec<Batch>,
    /// Per sun zone.
    pub shadow: [Vec<Batch>; MAX_CASCADES],
    /// What the spot shadow tiles draw (each tile all of them).
    pub spot: Vec<Batch>,
    /// The draws of just the scene pass's `shadow off` objects; empty when the card culls
    /// (then [`Instances::unshadowed`] gives the whole scene's).
    unshadowed: Vec<Batch>,
    /// The frame was planned on the CPU, so `unshadowed` is the list.
    unshadowed_listed: bool,
    /// The see-through objects in view, in drawing order.
    pub see: Vec<SeeDraw>,
    /// The casters with a lighter shadow, in each sun zone's map and in the spot tiles.
    pub shadow_cells: [Vec<CellsDraw>; MAX_CASCADES],
    pub spot_cells: Vec<CellsDraw>,
    /// Triangles in the whole scene, drawn or not.
    pub triangles: usize,
    /// The object each scene pass instance draws, by instance (they come
    /// first in the buffer): what the motion stream follows (`gbuffer.rs`).
    pub scene_objects: Vec<u32>,
    /// Culling on the card, for big worlds (`culling.rs`, [`Instances::plan_on_card`]).
    pub culling: Culling,
    /// The card's groups still match every object's look (a frame culled on
    /// the CPU keeps them unless a look changed).
    grouped: bool,
}

impl Instances {
    /// The draws that cover every `shadow off` object of the scene pass:
    /// just those when the CPU culled the frame, else all of the pass's
    /// (the picture they draw says which pixels show one, `gpu/ao.rs`).
    pub fn unshadowed(&self) -> &[Batch] {
        match self.unshadowed_listed {
            true => &self.unshadowed,
            false => &self.scene,
        }
    }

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
        let plan = self.plan(scene, meshes, images, time, &views);
        // Every object's row on the card first: the numbers below point at them.
        self.objects.upload(device, ctx, time)?;
        match plan {
            Plan::Card => {
                self.write_singles(device, ctx)?;
                let rows = self.objects.view().expect("made by upload");
                self.culling.run(device, ctx, rows, views.against())
            }
            Plan::Cpu(total) => self.write_buffer(device, ctx, scene, total),
        }
    }

    /// The CPU's half of [`Instances::prepare`], for any card: brings every
    /// object's row up to date (`objects.rs`, nothing sent), culls and
    /// groups on the CPU or, in a big world, lists what the card's culling
    /// leaves to the CPU ([`Plan`]). The card then sends the changed rows
    /// and writes the numbers ([`Instances::write`]) or culls.
    pub fn plan(&mut self, scene: &Scene, meshes: &impl MeshInfo, images: &[Slot], time: f32, views: &Views) -> Plan {
        self.objects.update(scene, meshes, images, time);
        let on_card = views.lit && views.cull && !views.outputs && views.spots.is_empty();
        if on_card && scene.objects.len() >= culling::FROM {
            self.plan_on_card(scene, meshes, time, views);
            return Plan::Card;
        }
        self.pick(scene, meshes, time, views);
        let total = self.scene_picked.objects.len()
            + self.shadow_picked.iter().map(|p| p.objects.len()).sum::<usize>()
            + self.spot_picked.objects.len()
            + self.unshadowed_picked.objects.len()
            + self.singles();
        let mut next = 0;
        self.unshadowed_listed = true;
        let passes = [
            (&mut self.scene_picked, &mut self.scene),
            (&mut self.spot_picked, &mut self.spot),
            (&mut self.unshadowed_picked, &mut self.unshadowed),
        ];
        for (picked, batches) in passes.into_iter().chain(self.shadow_picked.iter_mut().zip(&mut self.shadow)) {
            batches.clear();
            for (mesh, kind) in group_order(&self.order) {
                let g = group(mesh, kind);
                let count = picked.per_group[g];
                picked.cursor[g] = next;
                if count > 0 {
                    let (textured, cutout) = (kind != PLAIN, kind == CUTOUT);
                    batches.push(Batch { mesh, start: next, count, textured, cutout, indirect: None });
                    next += count;
                }
            }
        }
        self.grouped &= !self.objects.reshaped;
        Plan::Cpu(total)
    }

    /// The draws made one by one: see-through objects and lighter shadows, after every group.
    pub fn singles(&self) -> usize {
        self.see.len() + self.shadow_cells.iter().map(Vec::len).sum::<usize>() + self.spot_cells.len()
    }

    /// Streams a CPU-culled frame's `total` numbers into the instance buffer.
    fn write_buffer(&mut self, device: &Device, ctx: &Context, scene: &Scene, total: usize) -> Result<(), String> {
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
        let (buffer, capacity) = self.buffer.as_ref().map(|(b, c)| (b.0.clone(), *c)).expect("made above");
        let mapped = ctx.map(&buffer, MAP_WRITE_DISCARD)?;
        // SAFETY: the mapped buffer holds `capacity` numbers and stays mapped until `unmap` below.
        let out = unsafe { std::slice::from_raw_parts_mut(mapped.data.cast::<u32>(), capacity) };
        self.write(scene, out);
        ctx.unmap(&buffer);
        Ok(())
    }

    /// Writes the numbers [`Instances::plan`] counted for a CPU-culled frame
    /// into `out` (at least that many): each group's, then the single draws'.
    pub fn write(&mut self, scene: &Scene, out: &mut [u32]) {
        // Room for every object once, so a frame that sees more allocates nothing.
        self.scene_objects.reserve(scene.objects.len().saturating_sub(self.scene_objects.len()));
        self.scene_objects.resize(self.scene_picked.objects.len(), 0);
        let mut next = (self.scene_picked.objects.len()
            + self.shadow_picked.iter().map(|p| p.objects.len()).sum::<usize>()
            + self.spot_picked.objects.len()
            + self.unshadowed_picked.objects.len()) as u32;
        let passes = [(&mut self.scene_picked, true), (&mut self.spot_picked, false)];
        let zones = self.shadow_picked.iter_mut().map(|p| (p, false));
        for (picked, pass_tells_apart) in passes.into_iter().chain(zones) {
            for &i in &picked.objects {
                let object = &scene.objects[i as usize];
                let kind = match pass_tells_apart {
                    true => kind_of(&object.material),
                    false => shadow_kind(&object.material),
                };
                let next = &mut picked.cursor[group(object.mesh.index(), kind)];
                if pass_tells_apart {
                    self.scene_objects[*next as usize] = i;
                }
                out[*next as usize] = i;
                *next += 1;
            }
        }
        for &i in &self.unshadowed_picked.objects {
            let object = &scene.objects[i as usize];
            let next = &mut self.unshadowed_picked.cursor[group(object.mesh.index(), kind_of(&object.material))];
            out[*next as usize] = i;
            *next += 1;
        }
        // The single draws after every group: see-through objects, then the lighter shadows.
        let singles = self.see.iter_mut().map(|d| (d.object, &mut d.batch));
        let cells =
            self.shadow_cells.iter_mut().flatten().chain(&mut self.spot_cells).map(|d| (d.object, &mut d.batch));
        for (i, batch) in singles.chain(cells) {
            out[next as usize] = i;
            batch.start = next;
            next += 1;
        }
    }

    /// Lists the objects each pass can see, and the meshes in scene order.
    fn pick(&mut self, scene: &Scene, meshes: &impl MeshInfo, time: f32, views: &Views) {
        let (objects, mesh_count) = (scene.objects.len(), meshes.count());
        self.scene_picked.reset(objects, mesh_count);
        self.shadow_picked.iter_mut().for_each(|p| p.reset(objects, mesh_count));
        self.spot_picked.reset(objects, mesh_count);
        self.unshadowed_picked.reset(objects, mesh_count);
        self.seen.clear();
        self.seen.resize(mesh_count, false);
        self.order.clear();
        self.triangles = 0;
        self.see.clear();
        self.shadow_cells.iter_mut().for_each(Vec::clear);
        self.spot_cells.clear();
        let single = |mesh: usize| Batch { mesh, start: 0, count: 1, textured: false, cutout: false, indirect: None };
        for (i, object) in scene.objects.iter().enumerate() {
            let m = object.mesh.index();
            let Some(mesh) = meshes.shape(m) else { continue };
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
                self.scene_picked.add(i, group(m, kind_of(&object.material)));
                if object.shadow_cells() == 0 {
                    self.unshadowed_picked.add(i, group(m, kind_of(&object.material)));
                }
            }
            let cells = object.shadow_cells();
            let shadow_group = group(m, shadow_kind(&object.material));
            let (object_index, batch) = (i as u32, single(m));
            let any_zone = views.redraw.iter().any(|&r| r);
            if let Some(zones) = views.sun.filter(|_| cells > 0 && any_zone) {
                // The CPU's sphere and test, so both draw the same casters into each zone.
                let (center, reach) = casters::sphere(scene, i, time).unwrap_or((position, radius));
                // Culling off still leaves out casters below a zone's smallest size: that changes pixels.
                let keep = |z: usize| match views.cull {
                    true => zones.casts(z, center, reach),
                    false => zones.big_enough(z, reach),
                };
                for z in (0..zones.count).filter(|&z| views.redraw[z] && keep(z)) {
                    match cells {
                        SHADOW_CELLS => self.shadow_picked[z].add(i, shadow_group),
                        _ => self.shadow_cells[z].push(CellsDraw { object: object_index, batch, cells }),
                    }
                }
            }
            let near_spot = |&(at, range): &(Vec3, f32)| (position - at).length() <= radius + range;
            if cells > 0 && !views.spots.is_empty() && (!views.cull || views.spots.iter().any(near_spot)) {
                match cells {
                    SHADOW_CELLS => self.spot_picked.add(i, shadow_group),
                    _ => self.spot_cells.push(CellsDraw { object: object_index, batch, cells }),
                }
            }
        }
        // See-through objects in their drawing order (`order` left out hidden layers already).
        for t in views.see {
            let object = &scene.objects[t.index];
            let m = object.mesh.index();
            let Some(mesh) = meshes.shape(m) else { continue };
            let radius = object_radius(mesh.radius, object.scale);
            if !views.cull || views.camera.touches(object.position_at(time), radius) {
                let batch = Batch { textured: object.material.is_textured(), ..single(m) };
                let closed = scene.mesh_closed(object.mesh);
                self.see.push(SeeDraw { object: t.index as u32, batch, opacity: object.opacity, closed });
            }
        }
    }
}

#[path = "instances_card.rs"]
mod card;
