//! The shadow cache on the card (`render::still_plan`, the CPU's
//! `render::still_layer`): a zone within `shadow-cache` keeps a layer, a
//! depth texture of its map's size holding its still casters' depth, stored
//! by place on the sun's grid (texel X at X mod the side), so a moved map
//! keeps what both cover where it is.
//!
//! A zone drawn from its layer, each frame:
//! 1. the still casters touching the parts planned again (`ZoneCache::rects`)
//!    into its slice of the zones' array, cleared;
//! 2. those parts from the slice into the layer (`ps_depth_copy`, by place);
//! 3. the whole layer into the slice, by place again;
//! 4. the moving casters over it (nearer wins).
//!
//! The slice stays a plain map (texel x of the map at x), so lookups are
//! unchanged. Copies move depth bits as they are, so a texel holds what
//! drawing its casters afresh gave when it was drawn. A card's depth for a
//! triangle moved by whole texels is not quite the same bits (D3D11 does not
//! promise it; the CPU's is), so a fresh map differs as much from frame to
//! frame: within 1 step of the float on the card tested, more on WARP
//! (`tests/gpu_shadow_cache.rs`). Pictures: the same on that card.

use super::sun_shadows::{depth_array, depth_desc, GpuSunShadows, GRID_SLOT};
use crate::render::cascades::{Cascade, Zones, MAX_CASCADES};
use crate::render::shadow_wrap::runs;
use crate::render::still_plan::{self, Draw};
use crate::scene::Scene;
use crate::sys::d3d11::*;

/// One zone's layer: a one-slice depth array `size` texels square.
pub struct GpuLayer {
    size: usize,
    slice: Vec<DepthView>,
    view: ShaderView,
}

impl super::GpuRenderer {
    /// Takes in this frame's `scene` at `time` for the cache and plans the
    /// zones of `z` that `redraw` names: which draw from their layer (made
    /// here when missing; dropped for zones past the budget).
    pub(super) fn plan_still(
        &mut self,
        scene: &Scene,
        z: &Zones,
        redraw: &[bool; MAX_CASCADES],
        time: f32,
    ) -> Result<[bool; MAX_CASCADES], String> {
        self.models.clear();
        self.models.extend(scene.objects.iter().map(|o| o.model_matrix(time)));
        self.still.update(scene, &self.models);
        let on = still_plan::cached(z, scene.env.shadow_cache);
        let mut layered = [false; MAX_CASCADES];
        let Some(sun) = &mut self.sun else { return Ok(layered) };
        for i in 0..MAX_CASCADES {
            let size = z.cascades[i].size;
            let keep = i < z.count && on[i];
            if !keep {
                if sun.layers[i].take().is_some() {
                    self.still.new_map(i);
                }
            } else if redraw[i] && !matches!(&sun.layers[i], Some(l) if l.size == size) {
                // A new layer holds nothing: drawn whole first.
                sun.layers[i] = None;
                let a = depth_array(&self.device, size as u32, 1)?;
                sun.layers[i] = Some(GpuLayer { size, slice: a.slices, view: a.view });
                self.still.new_map(i);
            }
            if i < z.count && redraw[i] {
                let draw = self.still.draw(i, z, keep, scene.meshes_id());
                layered[i] = matches!(draw, Draw::Layer { .. });
            }
        }
        Ok(layered)
    }

    /// Zone `i` of `z` from its layer (steps 1 to 4 above). The caster
    /// drawing state is set for it, and stays so after.
    pub(super) fn draw_layer_zone(&self, sun: &GpuSunShadows, z: &Zones, i: usize) -> Result<(), String> {
        let (ctx, c) = (&self.ctx, &z.cascades[i]);
        let layer = sun.layers[i].as_ref().ok_or("a layered zone without its layer")?;
        let n = c.size;
        let turn = c.grid.origin.map(|o| o.rem_euclid(n as i64) as usize);
        let rects = &self.still.zones[i].rects;
        let still = i + MAX_CASCADES;
        ctx.render_targets(&[], Some(sun.slice(i)));
        ctx.clear_depth(sun.slice(i), 1.0);
        if !rects.is_empty() {
            self.instances.shadow[still].iter().for_each(|b| self.draw_batch(b));
            self.draw_cells(&self.instances.shadow_cells[still])?;
            // 2. Layer texel s takes the map's texel s - turn.
            ctx.render_targets(&[], Some(&layer.slice[0]));
            self.copy_state(sun);
            ctx.ps_shader_views(0, &[Some(&sun.view)]);
            sun.write_grid(ctx, c, turn.map(|t| ((n - t) % n) as i32), i)?;
            for r in rects {
                for (x0, x1) in runs(r[0], r[2], turn[0], n).into_iter().filter(|p| p.0 < p.1) {
                    for (y0, y1) in runs(r[1], r[3], turn[1], n).into_iter().filter(|p| p.0 < p.1) {
                        ctx.viewport_at(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
                        ctx.draw(3, 0);
                    }
                }
            }
            ctx.ps_shader_views(0, &[None]);
            ctx.render_targets(&[], Some(sun.slice(i)));
        } else {
            self.copy_state(sun);
        }
        // 3. Map texel x takes the layer's texel x + turn.
        ctx.ps_shader_views(0, &[Some(&layer.view)]);
        sun.write_grid(ctx, c, turn.map(|t| t as i32), 0)?;
        ctx.viewport(n as u32, n as u32);
        ctx.draw(3, 0);
        ctx.ps_shader_views(0, &[None]);
        // 4. The moving casters, drawn as any zone's.
        self.caster_state(sun, c)?;
        self.instances.shadow[i].iter().for_each(|b| self.draw_batch(b));
        self.draw_cells(&self.instances.shadow_cells[i])
    }

    /// Every zone's map as last drawn, as bits (each slice of the zones'
    /// array whole, row by row), to check the cache against. Waits for the card.
    pub fn sun_map_bits(&mut self) -> Result<Vec<Vec<u32>>, String> {
        let Some(sun) = &self.sun else { return Ok(Vec::new()) };
        let desc = Texture2dDesc {
            usage: USAGE_STAGING,
            bind_flags: 0,
            cpu_access_flags: CPU_ACCESS_READ,
            ..depth_desc(sun.size, MAX_CASCADES as u32)
        };
        let staging = self.device.texture2d(&desc, None)?;
        self.ctx.copy_resource(&staging.0, &sun.texture.0);
        let n = sun.size as usize;
        let mut out = Vec::new();
        for slice in 0..MAX_CASCADES as u32 {
            let mapped = self.ctx.map_at(&staging.0, slice, MAP_READ)?;
            let mut bits = Vec::with_capacity(n * n);
            for y in 0..n {
                let row = unsafe {
                    std::slice::from_raw_parts(mapped.data.cast::<u8>().add(y * mapped.row_pitch as usize), n * 4)
                };
                bits.extend(row.chunks_exact(4).map(|t| u32::from_le_bytes(t.try_into().expect("4 bytes"))));
            }
            self.ctx.unmap_at(&staging.0, slice);
            out.push(bits);
        }
        Ok(out)
    }

    /// The state the depth copies draw with: one triangle over the viewport writing `ps_depth_copy`'s depth.
    fn copy_state(&self, sun: &GpuSunShadows) {
        let ctx = &self.ctx;
        ctx.input_layout(None);
        ctx.vs_shader(&self.pipe.vs_full);
        ctx.ps_shader(Some(&self.pipe.ps_depth_copy));
        ctx.ps_constant_buffers(GRID_SLOT, &[sun.grid()]);
        ctx.depth_state(&self.pipe.depth_always);
    }

    /// Back to drawing casters into zone `c`'s slice through its grid.
    fn caster_state(&self, sun: &GpuSunShadows, c: &Cascade) -> Result<(), String> {
        let ctx = &self.ctx;
        ctx.input_layout(Some(&self.pipe.scene_layout));
        ctx.vs_shader(&self.pipe.vs_sun_shadow);
        ctx.ps_shader(None);
        ctx.depth_state(&self.pipe.depth_write);
        ctx.viewport(c.size as u32, c.size as u32);
        sun.write_grid(ctx, c, [0, 0], 0)
    }
}
