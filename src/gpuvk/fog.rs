//! The fog's light volume on Vulkan, as `gpu12/fog.rs` builds it (the same
//! two compute shaders on the same registers: the segments written through
//! u7 and read at t75, the volume written through u7 and read at t74), per
//! pane after the sun's zones (drawn for it even when the sun's shadow is
//! traced: the volume reads the maps, `gpu12::fog::shadow_zones` plans their
//! small size) and before the lit pass. Its two typed buffers are in the state
//! table, readable by every shader and storage only while a pass writes them,
//! so each build's declaration gives the barriers: the light pass's segments
//! before the sum reads them, the volume before the lit shaders read it, and,
//! for the next pane or frame, the reads before the next write. They hold the
//! whole picture's grid: a resize or another quality makes them again,
//! smaller as well as bigger, and a frame whose fog needs no volume lets
//! them go (retired until the card is done with them).

use super::binds::View;
use super::buffers::{Shape, Typed};
use super::VulkanRenderer;
use crate::gpu12::usage::Use;
use crate::sys::vulkan::*;

/// The volume's register for every shader, the segments' for `cs_fog_sum`, both passes' output.
const SLOT: usize = crate::gpu::fog::SLOT as usize;
const SEGMENTS: usize = SLOT + 1;
const OUT: usize = 7;

/// The segments, the volume, and how many texels each holds.
#[derive(Default)]
pub struct Fog {
    tables: Option<(Typed, Typed, usize)>,
}

impl VulkanRenderer {
    /// Builds a `cols` x `rows` x `slices` volume (every register the light pass reads is
    /// bound by the scene's views already) and binds it at t74 for every shader after.
    /// The buffers hold `whole` texels at least, the whole picture's grid.
    pub(super) fn build_fog(&mut self, grid: (usize, usize, usize), whole: usize) -> Result<(), String> {
        let (cols, rows, slices) = grid;
        let texels = whole.max(cols * rows * (slices + 1));
        if self.fog.held() != texels {
            self.release_fog();
            let shape = Shape {
                format: FORMAT_R32G32B32A32_SFLOAT,
                element: 16,
                count: texels as u64,
                write: true,
                draws: false,
            };
            let segments = Typed::new(&mut self.gpu, &mut self.states, shape)?;
            let volume = Typed::new(&mut self.gpu, &mut self.states, shape)
                .inspect_err(|_| segments.release(&mut self.states, &mut self.gpu))?;
            self.fog.tables = Some((segments, volume, texels));
        }
        let (segments, volume, _) = self.fog.tables.expect("made above");
        let groups = ((cols as u32).div_ceil(8), (rows as u32).div_ceil(8));
        // The light pass: every slice's own light into the segments.
        self.binds.srv(SLOT, View::None);
        self.binds.srv(SEGMENTS, View::None);
        self.need(&[(segments.id, Use::Storage)])?;
        self.binds.uav(OUT, View::Texel(segments.view));
        self.compute("cs_fog_light")?;
        self.dispatch(groups.0, groups.1, slices as u32)?;
        // The sum: each column front to back into the volume.
        self.need(&[(segments.id, Use::ShaderRead), (volume.id, Use::Storage)])?;
        self.binds.srv(SEGMENTS, View::Texel(segments.view));
        self.binds.uav(OUT, View::Texel(volume.view));
        self.compute("cs_fog_sum")?;
        self.dispatch(groups.0, groups.1, 1)?;
        self.need(&[(volume.id, Use::ShaderRead)])?;
        self.binds.srv(SEGMENTS, View::None);
        self.binds.uav(OUT, View::None);
        self.binds.srv(SLOT, View::Texel(volume.view));
        Ok(())
    }

    /// Hands the buffers to the retire list (nothing is bound to them any more).
    pub(super) fn release_fog(&mut self) {
        if let Some((segments, volume, _)) = self.fog.tables.take() {
            self.binds.srv(SLOT, View::None);
            segments.release(&mut self.states, &mut self.gpu);
            volume.release(&mut self.states, &mut self.gpu);
        }
    }

    /// How many texels each of the fog volume's two buffers holds (0: none on the card).
    pub fn fog_held(&self) -> usize {
        self.fog.held()
    }
}

impl Fog {
    fn held(&self) -> usize {
        self.tables.as_ref().map_or(0, |t| t.2)
    }
}
