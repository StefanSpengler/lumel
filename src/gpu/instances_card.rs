//! [`Instances::prepare_on_card`]: a frame whose groups are culled on the
//! card (`culling.rs`). The CPU lists only the objects drawn one by one
//! (see-through ones in view, casters with a lighter shadow in each zone
//! they reach) and streams their numbers; every group is a draw whose
//! numbers the card writes.

use super::{Batch, CellsDraw, Instances, SeeDraw, Views, INSTANCE_STRIDE};
use crate::gpu::constants::Slot;
use crate::gpu::cull::object_radius;
use crate::gpu::culling::Against;
use crate::gpu::meshes::Meshes;
use crate::render::cascades::MAX_CASCADES;
use crate::render::casters;
use crate::scene::Scene;
use crate::sys::d3d11::*;

impl Instances {
    /// Brings every object's row up to date, lists the single draws and
    /// culls the groups on the card for this pane.
    pub(super) fn prepare_on_card(
        &mut self,
        device: &Device,
        ctx: &Context,
        (scene, meshes, images): (&Scene, &Meshes, &[Slot]),
        time: f32,
        views: Views,
    ) -> Result<(), String> {
        self.objects.sync(device, ctx, (scene, meshes, images), time)?;
        if self.objects.reshaped || !self.grouped {
            self.culling.group(scene, meshes, &self.objects);
        }
        self.grouped = true;
        self.triangles = self.culling.triangles;
        self.scene_objects.clear();
        self.see.clear();
        self.shadow_cells.iter_mut().for_each(Vec::clear);
        self.spot_cells.clear();
        let single = |mesh: usize| Batch { mesh, start: 0, count: 1, textured: false, indirect: None };
        // Casters drawn alone (see-through or with a lighter shadow), in each zone they reach.
        if let Some(zones) = views.sun {
            for &i in &self.culling.singles {
                let object = &scene.objects[i as usize];
                let cells = object.shadow_cells();
                let Some(mesh) = meshes.meshes[object.mesh.index()].as_ref().filter(|_| cells > 0) else { continue };
                let (position, radius) = (object.position_at(time), object_radius(mesh.radius, object.scale));
                let (center, reach) = casters::sphere(scene, i as usize, time).unwrap_or((position, radius));
                for z in (0..zones.count).filter(|&z| views.redraw[z] && zones.casts(z, center, reach)) {
                    self.shadow_cells[z].push(CellsDraw { object: i, batch: single(object.mesh.index()), cells });
                }
            }
        }
        // See-through objects in their drawing order.
        for t in views.see {
            let object = &scene.objects[t.index];
            let m = object.mesh.index();
            let Some(mesh) = &meshes.meshes[m] else { continue };
            if views.camera.touches(object.position_at(time), object_radius(mesh.radius, object.scale)) {
                let batch = Batch { textured: object.material.is_textured(), ..single(m) };
                let closed = scene.mesh_closed(object.mesh);
                self.see.push(SeeDraw { object: t.index as u32, batch, opacity: object.opacity, closed });
            }
        }
        // The groups: their draws read the card's lists.
        let culling = &self.culling;
        let drawn = || culling.groups.iter().enumerate().filter(|(_, g)| g.size > 0);
        self.scene.clear();
        self.scene.extend(drawn().map(|(g, group)| Batch {
            mesh: group.mesh,
            start: 0,
            count: 0,
            textured: group.textured,
            indirect: Some(culling.args_offset(0, g)),
        }));
        for z in 0..MAX_CASCADES {
            self.shadow[z].clear();
            if views.sun.is_some_and(|zones| z < zones.count) && views.redraw[z] {
                let batch = |(g, group): (usize, &crate::gpu::culling::Group)| Batch {
                    mesh: group.mesh,
                    start: 0,
                    count: 0,
                    textured: false,
                    indirect: Some(culling.args_offset(1 + z, g)),
                };
                self.shadow[z].extend(drawn().map(batch));
            }
        }
        self.spot.clear();
        self.write_singles(device, ctx)?;
        let rows = self.objects.view().expect("made by sync");
        let against =
            Against { planes: views.camera.planes(), zones: views.sun, redraw: views.redraw, hide: views.hide };
        self.culling.run(device, ctx, rows, against)
    }

    /// Streams the numbers of the single draws (see-through objects, then
    /// the lighter shadows) into the CPU's instance buffer.
    fn write_singles(&mut self, device: &Device, ctx: &Context) -> Result<(), String> {
        let total = self.see.len() + self.shadow_cells.iter().map(Vec::len).sum::<usize>() + self.spot_cells.len();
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
        // SAFETY: the mapped buffer holds `capacity` numbers and stays mapped until `unmap` below.
        let out = unsafe { std::slice::from_raw_parts_mut(mapped.data.cast::<u32>(), *capacity) };
        let see = self.see.iter_mut().map(|d| (d.object, &mut d.batch));
        let cells =
            self.shadow_cells.iter_mut().flatten().chain(&mut self.spot_cells).map(|d| (d.object, &mut d.batch));
        for (next, (i, batch)) in see.chain(cells).enumerate() {
            out[next] = i;
            batch.start = next as u32;
        }
        ctx.unmap(&buffer.0);
        Ok(())
    }
}
