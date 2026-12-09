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
//! passes a second time for the scene alone ([`Culling::occlusion`]).

use super::instances::{group, group_order, MeshInfo, CUTOUT, KINDS, PLAIN};
use super::objects::Objects;
use super::occlusion::{Occlusion, Pane, Stage};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::sys::d3d11::*;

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
const FIRST_UAV: u32 = 0;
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

/// The card's buffers, sized for `objects` objects and `groups` groups.
struct Buffers {
    objects: usize,
    groups: usize,
    sorted: (Buffer, ShaderView),
    table: (Buffer, ShaderView),
    /// Prefix, block sums, lists, arguments, bits: the five unordered views.
    views: [UnorderedView; 5],
    lists: Buffer,
    args: Buffer,
    /// Prefix, block sums (occlusion reads two totals: [`Culling::keep_counts`]), bits.
    rest: [Buffer; 3],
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
    buffers: Option<Buffers>,
    shaders: Option<[ComputeShader; 4]>,
    constants: Option<Buffer>,
    /// Occlusion culling's state; its pane, when set, joins the next [`Culling::run`].
    pub occlusion: Occlusion,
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

    /// The packed survivors (the instance stream of the culled draws) and
    /// their draw arguments; `None` before the first [`Culling::run`].
    pub fn lists(&self) -> Option<(&Buffer, &Buffer)> {
        self.buffers.as_ref().map(|b| (&b.lists, &b.args))
    }

    /// Group `g`'s draw arguments' byte offset in pass `pass` (0 the scene, 1 + zone).
    pub fn args_offset(&self, pass: usize, g: usize) -> u32 {
        ((pass * self.groups.len() + g) as u32) * ARGS_BYTES
    }

    /// Culls every grouped object on the card for one pane; `rows` is the
    /// objects' rows (`objects.rs`). The draws after it read the lists.
    pub fn run(&mut self, device: &Device, ctx: &Context, rows: &ShaderView, against: Against) -> Result<(), String> {
        let (n, g) = (self.sorted.len(), self.groups.len());
        if !matches!(&self.buffers, Some(b) if b.objects >= n.max(1) && b.groups >= g.max(1)) {
            self.buffers = None;
            self.buffers =
                Some(buffers(device, n.max(1).next_power_of_two().max(BLOCK), g.max(1).next_power_of_two())?);
            self.stale = true;
        }
        if self.shaders.is_none() {
            let cs = |e: &str| device.compute_shader(super::pipeline::bytecode(e));
            self.shaders =
                Some([cs("cs_cull_mark")?, cs("cs_cull_blocks")?, cs("cs_cull_write")?, cs("cs_cull_args")?]);
            self.constants = Some(super::pipeline::constant_buffer(device, std::mem::size_of::<CullConstants>())?);
        }
        let b = self.buffers.as_ref().expect("made above");
        if self.stale {
            ctx.write_buffer(&b.sorted.0, words(&self.sorted))?;
            ctx.write_buffer(&b.table.0, words(self.table.as_flattened()))?;
            // What each object showed last frame starts as nothing.
            ctx.clear_unordered(&b.views[4], 0);
            self.stale = false;
        }
        let blocks = n.div_ceil(BLOCK).max(1);
        let mut c = constants(&against, n, blocks, g);
        let occlusion = with_occlusion(&mut c, self.occlusion.plan.pane);
        let constants = self.constants.as_ref().expect("made above");
        ctx.write_buffer(constants, super::constants::bytes_of(&c))?;
        // The lists are the instance stream of the last pane's draws: not while written.
        ctx.unbind_vertex_buffer(super::pipeline::INSTANCE_SLOT);
        ctx.cs_constant_buffers(CONSTANTS_SLOT, &[constants]);
        ctx.cs_shader_views(super::objects::SLOT, &[Some(rows)]);
        ctx.cs_shader_views(SORTED_SLOT, &[Some(&b.sorted.1), Some(&b.table.1)]);
        ctx.cs_unordered_views(FIRST_UAV, &b.views.each_ref().map(Some));
        if let Some(pyramid) = self.occlusion.pyramid().filter(|_| occlusion.is_some()) {
            ctx.cs_shader_views(super::occlusion::PYRAMID_SLOT, &[Some(pyramid)]);
        }
        let [mark, sums, write, args] = self.shaders.as_ref().expect("made above");
        let groups_of = |items: usize, size: usize| items.div_ceil(size).max(1) as u32;
        for (shader, groups) in
            [(mark, blocks as u32), (sums, PASSES as u32), (write, blocks as u32), (args, groups_of(PASSES * g, 64))]
        {
            ctx.cs_shader(Some(shader));
            ctx.dispatch(groups, 1, 1);
        }
        ctx.cs_unordered_views(FIRST_UAV, &[None, None, None, None, None]);
        ctx.cs_shader_views(SORTED_SLOT, &[None, None]);
        if occlusion.is_some() {
            ctx.cs_shader_views(super::occlusion::PYRAMID_SLOT, &[None]);
        }
        ctx.cs_shader_views(super::objects::SLOT, &[None]);
        ctx.cs_shader(None);
        Ok(())
    }

    /// After occlusion's late run: its totals of pass 0 and of the early
    /// pass (what showed, what was hidden) kept as the pane's counts (`occlusion.rs`).
    pub fn keep_counts(&mut self, ctx: &Context) {
        let (Some(b), Some(pane)) = (&self.buffers, self.occlusion.plan.pane) else { return };
        self.occlusion.keep(ctx, &b.rest[1], count_offsets(self.sorted.len()), pane.index);
    }

    /// The scene pass's drawn objects (pass 0's survivors), read back from
    /// the card; for tests and measuring. Waits for the card.
    pub fn drawn(&self, device: &Device, ctx: &Context) -> Result<u32, String> {
        let Some(b) = &self.buffers else { return Ok(0) };
        let bytes = (self.groups.len() * ARGS_BYTES as usize).max(4);
        let desc = BufferDesc {
            byte_width: bytes as u32,
            usage: USAGE_STAGING,
            cpu_access_flags: CPU_ACCESS_READ,
            ..Default::default()
        };
        let staging = device.buffer(&desc, None)?;
        let area = TexelBox { left: 0, top: 0, front: 0, right: bytes as u32, bottom: 1, back: 1 };
        ctx.copy_area(&staging.0, &b.args.0, &area);
        let mapped = ctx.map(&staging.0, MAP_READ)?;
        // SAFETY: the staging buffer holds `bytes` bytes and stays mapped until `unmap` below.
        let args = unsafe { std::slice::from_raw_parts(mapped.data.cast::<u32>(), bytes / 4) };
        let drawn = args.chunks_exact(5).map(|a| a[1]).sum();
        ctx.unmap(&staging.0);
        Ok(drawn)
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

/// Every buffer the culling passes use, for `objects` objects and `groups` groups.
fn buffers(device: &Device, objects: usize, groups: usize) -> Result<Buffers, String> {
    let blocks = objects.div_ceil(BLOCK) + 1;
    let typed = |count: usize, bind: u32, misc: u32, usage: u32| -> Result<Buffer, String> {
        let dynamic = usage == USAGE_DYNAMIC;
        let desc = BufferDesc {
            byte_width: (count * 4) as u32,
            usage,
            bind_flags: bind,
            cpu_access_flags: if dynamic { CPU_ACCESS_WRITE } else { 0 },
            misc_flags: misc,
            ..Default::default()
        };
        device.buffer(&desc, None)
    };
    let srv = |b: &Buffer, format: u32, count: usize| {
        let d = ShaderViewDesc { format, view_dimension: SRV_DIMENSION_BUFFER, union: [0, count as u32, 0, 0] };
        device.shader_view(&b.0, Some(&d))
    };
    let uav = |b: &Buffer, count: usize| {
        let d = UnorderedViewDesc {
            format: FORMAT_R32_UINT,
            view_dimension: UAV_DIMENSION_BUFFER,
            union: [0, count as u32, 0],
        };
        device.unordered_view(&b.0, &d)
    };
    let sorted = typed(objects, BIND_SHADER_RESOURCE, 0, USAGE_DYNAMIC)?;
    let table = typed(groups * 4, BIND_SHADER_RESOURCE, 0, USAGE_DYNAMIC)?;
    let rw = BIND_UNORDERED_ACCESS;
    let prefix = typed(PASSES * objects, rw, 0, USAGE_DEFAULT)?;
    let sums = typed(PASSES * blocks, rw, 0, USAGE_DEFAULT)?;
    let lists = typed(PASSES * objects, rw | BIND_VERTEX_BUFFER, 0, USAGE_DEFAULT)?;
    let args = typed(PASSES * groups * 5, rw, MISC_DRAWINDIRECT_ARGS, USAGE_DEFAULT)?;
    let bits = typed(objects, rw, 0, USAGE_DEFAULT)?;
    let views = [
        uav(&prefix, PASSES * objects)?,
        uav(&sums, PASSES * blocks)?,
        uav(&lists, PASSES * objects)?,
        uav(&args, PASSES * groups * 5)?,
        uav(&bits, objects)?,
    ];
    let (sorted_view, table_view) =
        (srv(&sorted, FORMAT_R32_UINT, objects)?, srv(&table, FORMAT_R32G32B32A32_UINT, groups)?);
    Ok(Buffers {
        objects,
        groups,
        sorted: (sorted, sorted_view),
        table: (table, table_view),
        views,
        lists,
        args,
        rest: [prefix, sums, bits],
    })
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
