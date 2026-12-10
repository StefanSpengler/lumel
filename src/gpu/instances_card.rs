//! A frame whose groups are culled on the card (`culling.rs`). The CPU
//! lists only the objects drawn one by one (see-through ones in view,
//! casters with a lighter shadow in each zone they reach) and streams their
//! numbers; every group is a draw whose numbers the card writes.
//! [`Instances::plan_on_card`] is the CPU's part, the same for any card.

use super::{Batch, CellsDraw, Instances, MeshInfo, SeeDraw, Views};
use crate::gpu::cull::object_radius;
use crate::render::cascades::MAX_CASCADES;
use crate::render::casters;
use crate::scene::Scene;

impl Instances {
    /// Lists the groups again if a look changed, the single draws, and
    /// each group's draw in each pass (its arguments in the card's lists).
    /// Every object's row is up to date (`Objects::update`).
    pub(super) fn plan_on_card(&mut self, scene: &Scene, meshes: &impl MeshInfo, time: f32, views: &Views) {
        if self.objects.reshaped || !self.grouped {
            self.culling.group(scene, meshes, &self.objects);
        }
        self.grouped = true;
        self.triangles = self.culling.triangles;
        self.scene_objects.clear();
        self.unshadowed_listed = false;
        self.see.clear();
        self.shadow_cells.iter_mut().for_each(Vec::clear);
        self.spot_cells.clear();
        let single = |mesh: usize| Batch { mesh, start: 0, count: 1, textured: false, cutout: false, indirect: None };
        // Casters drawn alone (see-through or with a lighter shadow), in each zone they reach.
        if let Some(zones) = views.sun {
            for &i in &self.culling.singles {
                let object = &scene.objects[i as usize];
                let cells = object.shadow_cells();
                let Some(mesh) = meshes.shape(object.mesh.index()).filter(|_| cells > 0) else { continue };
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
            let Some(mesh) = meshes.shape(m) else { continue };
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
            cutout: group.cutout,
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
                    cutout: group.cutout,
                    indirect: Some(culling.args_offset(1 + z, g)),
                };
                self.shadow[z].extend(drawn().map(batch));
            }
        }
        self.spot.clear();
    }

    /// The single draws' numbers (see-through objects, then the lighter
    /// shadows) into `out`, at least [`Instances::singles`] long.
    pub fn write_singles_into(&mut self, out: &mut [u32]) {
        let see = self.see.iter_mut().map(|d| (d.object, &mut d.batch));
        let cells =
            self.shadow_cells.iter_mut().flatten().chain(&mut self.spot_cells).map(|d| (d.object, &mut d.batch));
        for (next, (i, batch)) in see.chain(cells).enumerate() {
            out[next] = i;
            batch.start = next as u32;
        }
    }
}
