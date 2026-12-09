//! The sun's zones and the spot tiles, as `gpu12/shadows.rs` draws them:
//! each a depth image array with a depth view per layer (to draw into) and
//! one view of all layers (to read), the casters drawn through the CPU's
//! matrices and the sun's fixed grid. Their constants (`Sun` b5, `Spots` b2,
//! `SunGrid` b6, and the frame's with each slice's matrix) go through the ring.

use super::binds::Constants;
use super::context::Gpu;
use super::frame::{PaneInstances, DRAW_B, FRAME_B, GRID_B};
use super::pipelines::{Pso, DEPTH_FORMAT};
use super::record::Attach;
use super::ring::Written;
use super::states::States;
use super::VulkanRenderer;
use crate::gpu::constants::{flat, FrameConstants};
use crate::gpu::instances::CellsDraw;
use crate::gpu::spot_shadows::SpotConstants;
use crate::gpu::sun_shadows::{GridConstants, SunConstants};
use crate::gpu12::usage::{passes, ResourceId};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::spot_shadows::TILE_SIZE;
use crate::scene::MAX_SHADOWED_SPOTS;
use crate::sys::vulkan::*;

const MAX_SLICES: usize = if MAX_SHADOWED_SPOTS > MAX_CASCADES { MAX_SHADOWED_SPOTS } else { MAX_CASCADES };

/// A depth image array: a view per layer, one view of all.
pub struct DepthArray {
    pub id: ResourceId,
    slices: [Handle; MAX_SLICES],
    pub read: Handle,
}

impl DepthArray {
    fn new(gpu: &mut Gpu, s: &mut States, size: u32, count: u32) -> Result<DepthArray, String> {
        let info = ImageCreateInfo::new_2d(DEPTH_FORMAT, (size, size), count, IMAGE_DEPTH_ATTACHMENT | IMAGE_SAMPLED);
        let image = gpu.image(&info, VIEW_TYPE_2D_ARRAY, ASPECT_DEPTH)?;
        let (handle, read) = (image.handle, image.view);
        let id = s.add_image(image, ASPECT_DEPTH);
        let mut slices = [NULL; MAX_SLICES];
        for layer in 0..count {
            let view = ImageViewCreateInfo {
                s_type: ST_IMAGE_VIEW_CREATE_INFO,
                next: std::ptr::null(),
                flags: 0,
                image: handle,
                view_type: VIEW_TYPE_2D,
                format: DEPTH_FORMAT,
                components: [0; 4],
                range: SubresourceRange {
                    aspect: ASPECT_DEPTH,
                    base_mip: 0,
                    mip_count: 1,
                    base_layer: layer,
                    layer_count: 1,
                },
            };
            let d = &gpu.device;
            // SAFETY: a valid info on a live image.
            let made = d.create(Kind::ImageView, "vkCreateImageView", |h| unsafe {
                (d.fns.vkCreateImageView)(d.handle, &view, std::ptr::null(), h)
            });
            match made {
                Ok(v) => {
                    s.own(id, Kind::ImageView, v);
                    slices[layer as usize] = v;
                }
                Err(e) => {
                    s.remove(id, gpu);
                    return Err(e);
                }
            }
        }
        Ok(DepthArray { id, slices, read })
    }
}

/// The sun's zones: the array (t0) and the `Sun` constants this pane (b5).
pub struct SunMaps {
    pub size: u32,
    pub maps: DepthArray,
    pub constants: Option<Written>,
}

impl SunMaps {
    pub fn new(gpu: &mut Gpu, s: &mut States, size: u32) -> Result<SunMaps, String> {
        Ok(SunMaps { size, maps: DepthArray::new(gpu, s, size, MAX_CASCADES as u32)?, constants: None })
    }

    pub fn release(self, s: &mut States, gpu: &mut Gpu) {
        s.remove(self.maps.id, gpu);
    }
}

/// The spot tiles: the array (t24), the `Spots` constants (b2), each slice's key as drawn.
pub struct SpotMaps {
    pub maps: DepthArray,
    pub constants: Option<Written>,
    drawn: Vec<Vec<u32>>,
}

impl VulkanRenderer {
    /// The sun's zones `redraw` names, each into its slice through its grid.
    pub(super) fn draw_sun_zones(
        &mut self,
        z: &Zones,
        redraw: &[bool; MAX_CASCADES],
        frame: &FrameConstants,
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let Some(sun) = &self.sun else { return Ok(()) };
        let (id, slices) = (sun.maps.id, sun.maps.slices);
        let constants = self.ring.constants(&mut self.gpu, &SunConstants::new(z))?;
        self.sun.as_mut().expect("checked above").constants = Some(constants);
        self.need(&[(id, passes::SUN_ZONES[0].1)])?;
        for (i, c) in z.cascades[..z.count].iter().enumerate().filter(|(i, _)| redraw[*i]) {
            let drawing = FrameConstants { light_vp: flat(&c.grid.drawing(&z.sun_view)), ..*frame };
            let at = self.ring.constants(&mut self.gpu, &drawing)?;
            let o = c.grid.offset();
            let grid = GridConstants { grid: [o[0], o[1], c.size as f32, 0.0] };
            let grid_at = self.ring.constants(&mut self.gpu, &grid)?;
            self.binds.cbv(FRAME_B, Some(Constants::ring(at)));
            self.binds.cbv(GRID_B, Some(Constants::ring(grid_at)));
            self.targets(None, Some(Attach { id, view: slices[i], clear: Some([1.0, 0.0, 0.0, 0.0]) }), false)?;
            self.viewport(0, 0, c.size as u32, c.size as u32)?;
            self.pso(Pso::SunZone)?;
            for k in 0..self.instances.shadow[i].len() {
                let b = self.instances.shadow[i][k];
                self.draw_batch(instances, &b)?;
            }
            self.draw_cells(Pso::SunCells, Some(i), instances)?;
        }
        Ok(())
    }

    /// The spot tiles whose key changed, each with every caster near a shadowed spot.
    pub(super) fn draw_spot_tiles(&mut self, instances: &PaneInstances) -> Result<(), String> {
        if self.lights.tiles().is_empty() {
            return Ok(());
        }
        if self.spots.is_none() {
            let maps = DepthArray::new(&mut self.gpu, &mut self.states, TILE_SIZE as u32, MAX_SHADOWED_SPOTS as u32)?;
            self.spots = Some(SpotMaps { maps, constants: None, drawn: vec![Vec::new(); MAX_SHADOWED_SPOTS] });
        }
        let mut c = SpotConstants { light_vp: [[0.0; 16]; MAX_SHADOWED_SPOTS], texel: [[0.0; 4]; MAX_SHADOWED_SPOTS] };
        let mut stale = [false; MAX_SHADOWED_SPOTS];
        let spots = self.spots.as_mut().expect("made above");
        let tiles = self.lights.tiles();
        for (t, tile) in tiles.iter().enumerate() {
            c.light_vp[t] = flat(&tile.light_vp);
            c.texel[t][0] = tile.texel;
            if spots.drawn[t] != tile.key {
                spots.drawn[t].clone_from(&tile.key);
                stale[t] = true;
            }
        }
        let count = tiles.len();
        let constants = self.ring.constants(&mut self.gpu, &c)?;
        let spots = self.spots.as_mut().expect("made above");
        spots.constants = Some(constants);
        if !stale.contains(&true) {
            return Ok(());
        }
        let (id, slices) = (spots.maps.id, spots.maps.slices);
        self.need(&[(id, passes::SPOT_TILES[0].1)])?;
        let size = TILE_SIZE as u32;
        for t in (0..count).filter(|&t| stale[t]) {
            let constants = FrameConstants { light_vp: flat(&self.lights.tiles()[t].light_vp), ..Default::default() };
            let at = self.ring.constants(&mut self.gpu, &constants)?;
            self.binds.cbv(FRAME_B, Some(Constants::ring(at)));
            self.targets(None, Some(Attach { id, view: slices[t], clear: Some([1.0, 0.0, 0.0, 0.0]) }), false)?;
            self.viewport(0, 0, size, size)?;
            self.pso(Pso::SpotTile)?;
            for k in 0..self.instances.spot.len() {
                let b = self.instances.spot[k];
                self.draw_batch(instances, &b)?;
            }
            self.draw_cells(Pso::SpotCells, None, instances)?;
        }
        Ok(())
    }

    /// The casters with a lighter shadow, one by one, each writing only the pattern cells it covers.
    fn draw_cells(&mut self, pso: Pso, zone: Option<usize>, instances: &PaneInstances) -> Result<(), String> {
        fn of(r: &VulkanRenderer, zone: Option<usize>) -> &[CellsDraw] {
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
            let at = self.ring.constants(&mut self.gpu, &[0.0, d.cells as f32, 0.0, 0.0f32])?;
            self.binds.cbv(DRAW_B, Some(Constants::ring(at)));
            self.draw_batch(instances, &d.batch)?;
        }
        Ok(())
    }
}
