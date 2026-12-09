//! The sun's zones and the spot tiles on Direct3D 12, as `gpu::sun_shadows`
//! and `gpu::spot_shadows` draw them: each a depth texture array with a
//! depth view per slice and one view reading them all, the casters drawn
//! through the CPU's matrices (and the sun's fixed grid). Their constants
//! (`Sun` b5, `Spots` b2, `SunGrid` b6, and the frame's with each slice's
//! matrix) go through the upload ring, so nothing is rewritten in place.

use super::descriptors::Descriptors;
use super::frame::{PaneInstances, DRAW_B, FRAME_B, GRID_B};
use super::frames::Frames;
use super::pipelines::{Pso, DEPTH_FORMAT};
use super::states::States;
use super::usage::passes;
use super::usage::ResourceId;
use super::D3d12Renderer;
use crate::gpu::constants::{flat, FrameConstants};
use crate::gpu::instances::CellsDraw;
use crate::gpu::spot_shadows::SpotConstants;
use crate::gpu::sun_shadows::{GridConstants, SunConstants};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::spot_shadows::TILE_SIZE;
use crate::scene::MAX_SHADOWED_SPOTS;
use crate::sys::d3d11::{FORMAT_R32_FLOAT, FORMAT_R32_TYPELESS};
use crate::sys::d3d12::*;

/// The most slices an array has (the spot tiles; the sun has 4).
const MAX_SLICES: usize = if MAX_SHADOWED_SPOTS > MAX_CASCADES { MAX_SHADOWED_SPOTS } else { MAX_CASCADES };

/// A depth texture array: a depth view per slice, one view reading all.
pub struct DepthArray {
    pub id: ResourceId,
    /// A depth view per slice (the first `count`), kept in place so a frame copies them without allocating.
    slices: [CpuHandle; MAX_SLICES],
    count: usize,
    pub read: CpuHandle,
}

impl DepthArray {
    fn new(device: &Device, s: &mut States, d: &mut Descriptors, size: u32, count: u32) -> Result<DepthArray, String> {
        let desc =
            ResourceDesc::texture(size, size, count as u16, 1, FORMAT_R32_TYPELESS, RESOURCE_ALLOW_DEPTH_STENCIL);
        let clear = ClearValue { format: DEPTH_FORMAT, color: [1.0, 0.0, 0.0, 0.0] };
        let r = device.resource(HEAP_DEFAULT, &desc, STATE_DEPTH_WRITE, Some(&clear))?;
        let mut slices = [CpuHandle(0); MAX_SLICES];
        for layer in 0..count {
            let at = d.dsvs.take()?;
            device.depth_view(
                &r,
                &DsvDesc { format: DEPTH_FORMAT, dimension: DSV_TEXTURE2DARRAY, flags: 0, union: [0, layer, 1] },
                at,
            );
            slices[layer as usize] = at;
        }
        let read = d.views.take()?;
        device.shader_view(Some(&r), &SrvDesc::array(FORMAT_R32_FLOAT, count), read);
        Ok(DepthArray { id: s.add(r, STATE_DEPTH_WRITE), slices, count: count as usize, read })
    }

    fn release(self, s: &mut States, d: &mut Descriptors, frames: &mut Frames) {
        self.slices[..self.count].iter().for_each(|&at| d.dsvs.give(at));
        d.views.give(self.read);
        s.remove(self.id, frames);
    }
}

/// The sun's zones: the array (t0) and the `Sun` constants' address this pane (b5).
pub struct SunMaps {
    pub size: u32,
    maps: DepthArray,
    pub id: ResourceId,
    pub read: CpuHandle,
    pub constants: u64,
}

impl SunMaps {
    pub fn new(device: &Device, s: &mut States, d: &mut Descriptors, size: u32) -> Result<SunMaps, String> {
        let maps = DepthArray::new(device, s, d, size, MAX_CASCADES as u32)?;
        Ok(SunMaps { size, id: maps.id, read: maps.read, maps, constants: 0 })
    }

    pub fn release(self, s: &mut States, d: &mut Descriptors, frames: &mut Frames) {
        self.maps.release(s, d, frames);
    }
}

/// The spot tiles: the array (t24), the `Spots` constants' address (b2), each slice's key as drawn.
pub struct SpotMaps {
    maps: DepthArray,
    pub id: ResourceId,
    pub read: CpuHandle,
    pub constants: u64,
    drawn: Vec<Vec<u32>>,
}

impl D3d12Renderer {
    /// The sun's zones `redraw` names, each into its slice through its grid.
    pub(super) fn draw_sun_zones(
        &mut self,
        z: &Zones,
        redraw: &[bool; MAX_CASCADES],
        frame: &FrameConstants,
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let Some(sun) = &self.sun else { return Ok(()) };
        let (id, slices) = (sun.id, sun.maps.slices);
        let constants = self.ring.constants(&self.device, &mut self.frames, &SunConstants::new(z))?;
        self.sun.as_mut().expect("checked above").constants = constants;
        self.states.need(&self.frames.list, &[(id, passes::SUN_ZONES[0].1)]);
        self.frames.list.topology(4);
        for (i, c) in z.cascades[..z.count].iter().enumerate().filter(|(i, _)| redraw[*i]) {
            let drawing = FrameConstants { light_vp: flat(&c.grid.drawing(&z.sun_view)), ..*frame };
            let at = self.ring.constants(&self.device, &mut self.frames, &drawing)?;
            let o = c.grid.offset();
            let grid = GridConstants { grid: [o[0], o[1], c.size as f32, 0.0] };
            let grid_at = self.ring.constants(&self.device, &mut self.frames, &grid)?;
            let list = &self.frames.list;
            list.graphics_constants(FRAME_B, at);
            list.graphics_constants(GRID_B, grid_at);
            list.render_targets(&[], Some(slices[i]));
            list.clear_depth(slices[i], 1.0);
            list.viewport(0, 0, c.size as u32, c.size as u32);
            self.flush()?;
            self.pso(Pso::SunZone)?;
            for k in 0..self.instances.shadow[i].len() {
                let b = self.instances.shadow[i][k];
                self.draw_batch(instances, &b);
            }
            self.draw_cells(Pso::SunCells, Some(i), instances)?;
        }
        Ok(())
    }

    /// The spot tiles whose key changed (`render::spot_shadows`), each with every caster near a shadowed spot.
    pub(super) fn draw_spot_tiles(&mut self, instances: &PaneInstances) -> Result<(), String> {
        let tiles = self.lights.tiles();
        if tiles.is_empty() {
            return Ok(());
        }
        if self.spots.is_none() {
            let maps = DepthArray::new(
                &self.device,
                &mut self.states,
                &mut self.descriptors,
                TILE_SIZE as u32,
                MAX_SHADOWED_SPOTS as u32,
            )?;
            self.spots = Some(SpotMaps {
                id: maps.id,
                read: maps.read,
                maps,
                constants: 0,
                drawn: vec![Vec::new(); MAX_SHADOWED_SPOTS],
            });
        }
        let spots = self.spots.as_mut().expect("made above");
        let mut c = SpotConstants { light_vp: [[0.0; 16]; MAX_SHADOWED_SPOTS], texel: [[0.0; 4]; MAX_SHADOWED_SPOTS] };
        let mut stale = [false; MAX_SHADOWED_SPOTS];
        let tiles = self.lights.tiles();
        for (t, tile) in tiles.iter().enumerate() {
            c.light_vp[t] = flat(&tile.light_vp);
            c.texel[t][0] = tile.texel;
            if spots.drawn[t] != tile.key {
                spots.drawn[t].clone_from(&tile.key);
                stale[t] = true;
            }
        }
        spots.constants = self.ring.constants(&self.device, &mut self.frames, &c)?;
        if !stale.contains(&true) {
            return Ok(());
        }
        let (id, slices) = (spots.maps.id, spots.maps.slices);
        self.states.need(&self.frames.list, &[(id, passes::SPOT_TILES[0].1)]);
        self.frames.list.topology(4);
        let size = TILE_SIZE as u32;
        for t in (0..tiles.len()).filter(|&t| stale[t]) {
            let constants = FrameConstants { light_vp: flat(&self.lights.tiles()[t].light_vp), ..Default::default() };
            let at = self.ring.constants(&self.device, &mut self.frames, &constants)?;
            let list = &self.frames.list;
            list.graphics_constants(FRAME_B, at);
            list.render_targets(&[], Some(slices[t]));
            list.clear_depth(slices[t], 1.0);
            list.viewport(0, 0, size, size);
            self.flush()?;
            self.pso(Pso::SpotTile)?;
            for k in 0..self.instances.spot.len() {
                let b = self.instances.spot[k];
                self.draw_batch(instances, &b);
            }
            self.draw_cells(Pso::SpotCells, None, instances)?;
        }
        Ok(())
    }

    /// The casters with a lighter shadow, one by one, each writing only the pattern cells it covers.
    /// `zone`: a sun zone's casters; `None`: the spot tiles'.
    fn draw_cells(&mut self, pso: Pso, zone: Option<usize>, instances: &PaneInstances) -> Result<(), String> {
        fn of(r: &D3d12Renderer, zone: Option<usize>) -> &[CellsDraw] {
            match zone {
                Some(z) => &r.instances.shadow_cells[z],
                None => &r.instances.spot_cells,
            }
        }
        let count = of(self, zone).len();
        if count == 0 {
            return Ok(());
        }
        self.pso(pso)?;
        for k in 0..count {
            let d = of(self, zone)[k];
            let at = self.ring.constants(&self.device, &mut self.frames, &[0.0, d.cells as f32, 0.0, 0.0f32])?;
            self.frames.list.graphics_constants(DRAW_B, at);
            self.draw_batch(instances, &d.batch);
        }
        Ok(())
    }
}
