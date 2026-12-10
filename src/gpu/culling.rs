//! Culling on the card, for big worlds (at least [`FROM`] objects) in a lit
//! view. The CPU's culling (`instances.rs`) tests every object's sphere
//! against the camera and each sun zone every frame: in a world of 50,000
//! objects most of a frame's CPU time. Here the card does the same tests
//! (`cs_cull_mark`: `cull.rs`'s `Frustum::touches`, `render::casters`'
//! `Zones::casts`, on the sphere each object's row carries, `objects.rs`)
//! and packs each pass's survivors by a prefix sum, in the CPU's group order
//! (mesh by first use, plain then textured, every mesh's cutouts last, scene order within: the same
//! winner on equal depths), so each group is one `DrawIndexedInstancedIndirect`
//! whose numbers the card wrote (`cs_cull_args`). The CPU only lists the
//! groups again when an object's mesh, layers or look changes ([`Culling::group`]).
//!
//! The draws made one by one stay on the CPU: see-through objects, and the
//! shadows of see-through or lighter casters ([`Culling::singles`]). Debug views, the
//! per-pixel outputs (whose motion stream follows the instances on the CPU),
//! shadowed spots, culling off and small worlds keep the CPU's culling.
//!
//! Occlusion (`occlusion.rs`) adds a pass, the early list, and runs the
//! passes a second time for the scene alone. Here: the groups, the
//! constants and the counts' places; the renderers run the passes
//! (`gpu12::culling`, `gpuvk::culling`).

use super::instances::{group, group_order, MeshInfo, CUTOUT, KINDS, PLAIN};
use super::objects::Objects;
use super::occlusion::{Pane, Stage};
use crate::render::cascades::{Zones, MAX_CASCADES};

/// Worlds with at least this many objects cull on the card.
pub const FROM: usize = 1024;
/// The scene pass, one per sun zone, then occlusion's early list.
pub const PASSES: usize = 2 + MAX_CASCADES;
/// The early list's pass: the scene's objects the pane showed last frame (`occlusion.rs`).
pub const EARLY: usize = 1 + MAX_CASCADES;
/// Objects per `cs_cull_mark` group (`CULL_GROUP`).
pub const BLOCK: usize = 256;
/// Bytes of one group's draw arguments.
pub const ARGS_BYTES: u32 = 20;
pub const SORTED_SLOT: u32 = 99;
pub const CONSTANTS_SLOT: u32 = 11;

/// The `Cull` constants in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CullConstants {
    planes: [[f32; 4]; 6],
    sun_rows: [[f32; 4]; 3],
    sun_toward: [f32; 4],
    zone_box: [[f32; 4]; MAX_CASCADES],
    zone_depth: [[f32; 4]; MAX_CASCADES],
    zone_slice: [[f32; 4]; 6 * MAX_CASCADES],
    zone_reach: [[f32; 4]; MAX_CASCADES],
    count: u32,
    blocks: u32,
    groups: u32,
    mode: u32,
    zones: u32,
    pad: [u32; 3],
    /// Occlusion's: the pane's view-projection, area and pyramid (`occlusion.rs`).
    occl_view_proj: [f32; 16],
    occl_area: [f32; 4],
    occl_size: [u32; 4],
}

/// One group: a mesh, plain, textured or a cutout (`instances::kind_of`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    pub mesh: usize,
    pub textured: bool,
    pub cutout: bool,
    /// How many objects are in it (in view or not); empty groups aren't drawn.
    pub size: u32,
}

/// What a pane culls against on the card.
pub struct Against<'a> {
    pub planes: &'a [[f32; 4]; 6],
    pub zones: Option<&'a Zones>,
    pub redraw: [bool; MAX_CASCADES],
    pub hide: crate::scene::Layers,
}

#[derive(Default)]
pub struct Culling {
    /// Objects in group order, and each group's (start, end, index count, 0).
    pub sorted: Vec<u32>,
    pub table: Vec<[u32; 4]>,
    pub groups: Vec<Group>,
    /// The objects whose shadow is drawn alone (see-through or lighter).
    pub singles: Vec<u32>,
    /// Triangles in the whole scene, drawn or not.
    pub triangles: usize,
    /// The groups changed since they were uploaded.
    pub stale: bool,
}

impl Culling {
    /// Lists the groups again from each object's look (`objects`): meshes
    /// in the order the scene first uses them, plain then textured, objects
    /// in scene order; the rest are singles.
    pub fn group(&mut self, scene: &crate::scene::Scene, meshes: &impl MeshInfo, objects: &Objects) {
        let mut order = Vec::new();
        let mut seen = vec![false; meshes.count()];
        self.triangles = 0;
        for o in &scene.objects {
            let m = o.mesh.index();
            let Some(mesh) = meshes.shape(m) else { continue };
            self.triangles += mesh.index_count as usize / 3;
            if !seen[m] {
                seen[m] = true;
                order.push(m);
            }
        }
        // Each group's place in the list, by (mesh, kind), in the CPU's group order.
        let mut slot = vec![usize::MAX; meshes.count() * KINDS];
        self.groups.clear();
        for (m, kind) in group_order(&order) {
            slot[group(m, kind)] = self.groups.len();
            self.groups.push(Group { mesh: m, textured: kind != PLAIN, cutout: kind == CUTOUT, size: 0 });
        }
        self.singles.clear();
        for (i, o) in scene.objects.iter().enumerate() {
            if meshes.shape(o.mesh.index()).is_none() {
                continue;
            }
            if let Some((m, kind)) = objects.plain(i) {
                self.groups[slot[group(m, kind)]].size += 1;
            }
            if objects.alone(i) {
                self.singles.push(i as u32);
            }
        }
        let mut next = 0;
        let starts: Vec<u32> = self
            .groups
            .iter()
            .map(|g| {
                next += g.size;
                next - g.size
            })
            .collect();
        let mut cursor = starts.clone();
        self.sorted.clear();
        self.sorted.resize(next as usize, 0);
        for (i, o) in scene.objects.iter().enumerate() {
            if let (Some(_), Some((m, kind))) = (meshes.shape(o.mesh.index()), objects.plain(i)) {
                let g = slot[group(m, kind)];
                self.sorted[cursor[g] as usize] = i as u32;
                cursor[g] += 1;
            }
        }
        self.table.clear();
        for (g, group) in self.groups.iter().enumerate() {
            let index_count = meshes.shape(group.mesh).map_or(0, |m| m.index_count);
            self.table.push([starts[g], starts[g] + group.size, index_count, 0]);
        }
        self.stale = true;
    }

    /// Group `g`'s draw arguments' byte offset in pass `pass` (0 the scene, 1 + zone).
    pub fn args_offset(&self, pass: usize, g: usize) -> u32 {
        ((pass * self.groups.len() + g) as u32) * ARGS_BYTES
    }
}

/// The pane's constants for `cs_cull_*`: `n` objects in `blocks` blocks, `g` groups.
pub fn constants(a: &Against, n: usize, blocks: usize, g: usize) -> CullConstants {
    let mut c = CullConstants {
        planes: *a.planes,
        sun_rows: [[0.0; 4]; 3],
        sun_toward: [0.0; 4],
        zone_box: [[0.0; 4]; MAX_CASCADES],
        zone_depth: [[0.0; 4]; MAX_CASCADES],
        zone_slice: [[0.0; 4]; 6 * MAX_CASCADES],
        zone_reach: [[0.0; 4]; MAX_CASCADES],
        count: n as u32,
        blocks: blocks as u32,
        groups: g as u32,
        // Culling on (the card culls only then), a lit view, the hidden layers.
        mode: 1 | 2 | (a.hide as u32) << 16,
        zones: 0,
        pad: [0; 3],
        occl_view_proj: [0.0; 16],
        occl_area: [0.0; 4],
        occl_size: [0; 4],
    };
    if let Some(z) = a.zones {
        c.zones = z.count as u32;
        c.sun_rows = [z.sun_view.m[0], z.sun_view.m[1], z.sun_view.m[2]];
        c.sun_toward = [z.sun.x, z.sun.y, z.sun.z, 0.0];
        for (i, cascade) in z.cascades[..z.count].iter().enumerate() {
            let (planes, lowest, pad) = z.slices[i].parts();
            let everywhere = lowest == f32::NEG_INFINITY;
            c.zone_box[i] = [cascade.center[0], cascade.center[1], cascade.radius, cascade.min_caster];
            let g = &cascade.grid;
            c.zone_depth[i] = [g.bottom(), g.top, g.depth, a.redraw[i] as u8 as f32];
            c.zone_slice[i * 6..i * 6 + 6].copy_from_slice(planes);
            c.zone_reach[i] = [if everywhere { 0.0 } else { lowest }, pad, everywhere as u8 as f32, 0.0];
        }
    }
    c
}

/// Occlusion's stage in the constants (`occlusion.rs`: mode bit 4 early, 8 late, the
/// pane's view, area and pyramid); a probe waits for the frame's depth. The pane, if it joins.
pub fn with_occlusion(c: &mut CullConstants, pane: Option<Pane>) -> Option<Pane> {
    let p = pane.filter(|p| p.stage != Stage::Probe)?;
    c.mode |= if p.stage == Stage::Early { 4 } else { 8 };
    (c.occl_view_proj, c.occl_area, c.occl_size) = (p.view_proj, p.area, p.size);
    Some(p)
}

/// Byte offsets in the block sums of pass 0's and the early pass's totals
/// (what showed, what was hidden), for `n` grouped objects.
pub fn count_offsets(n: usize) -> [u32; 2] {
    let blocks = n.div_ceil(BLOCK).max(1);
    let at = |pass: usize| ((pass * (blocks + 1) + blocks) * 4) as u32;
    [at(0), at(EARLY)]
}

/// The bytes of whole numbers, for uploading.
pub fn words(w: &[u32]) -> &[u8] {
    // SAFETY: u32s are plain bytes.
    unsafe { std::slice::from_raw_parts(w.as_ptr().cast::<u8>(), std::mem::size_of_val(w)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_shaders_cbuffer() {
        // 6 + 3 + 1 + 4 + 4 + 24 + 4 float4s, then two uint4s, then occlusion's 4 + 1 + 1.
        assert_eq!(std::mem::size_of::<CullConstants>(), (46 + 2 + 6) * 16);
        assert_eq!(PASSES, 6, "CULL_PASSES in shaders.hlsl");
        assert_eq!(BLOCK, 256, "CULL_GROUP in shaders.hlsl");
    }
}
