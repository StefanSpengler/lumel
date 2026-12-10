//! The sun's shadow zones on the card: one depth texture array with a
//! slice per zone (`render::cascades::MAX_CASCADES`), as big as the largest
//! zone's map and made again when that changes, and the `Sun` constant
//! buffer (b5) with each zone's matrix and numbers exactly as
//! `cascades::Zones::plan` worked them out. A zone with a smaller map
//! (`shadow-zone-scale`) draws into the top-left corner of its slice and
//! lookups stay inside it. The scene shaders read the slices at t0
//! (`shadow_lit` in `shaders.hlsl`, the CPU's `render::sun_shadows`).
//!
//! Casters are drawn on the sun's fixed grid as the CPU draws them
//! (`vs_sun_shadow`, `render::sun_grid`), the grid's numbers in the
//! `SunGrid` constants (b6).
//!
//! Each pane plans its own zones (they follow its camera), so each pane
//! draws the slices again before its scene pass; with one pane, a zone with
//! `shadow-zone-refresh` above 1 keeps its slice between frames as the CPU
//! keeps its map (`render::zone_keep`). The renderers draw them
//! (`gpu12::shadows`, `gpuvk::shadows`); here: their constants.

use super::constants::flat;
use crate::render::cascades::{Zones, MAX_CASCADES};

/// The `Sun` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SunConstants {
    light_vp: [[f32; 16]; MAX_CASCADES],
    /// Per zone: where it ends, where the next starts blending in, the
    /// normal offset and the depth bias.
    zone: [[f32; 4]; MAX_CASCADES],
    /// Per zone: texels its filter is widened by, texels along its map's side, then unused.
    widen: [[f32; 4]; MAX_CASCADES],
    /// Where the fade starts, the distance, how many zones, the array's size.
    fade: [f32; 4],
}

impl SunConstants {
    pub(crate) fn new(z: &Zones) -> Self {
        let c = &z.cascades;
        SunConstants {
            light_vp: std::array::from_fn(|i| flat(&c[i].light_vp)),
            zone: std::array::from_fn(|i| [c[i].end, c[i].blend_from, c[i].normal_offset, c[i].bias]),
            widen: std::array::from_fn(|i| [c[i].widen, c[i].size as f32, 0.0, 0.0]),
            fade: [z.fade_from, z.distance, z.count as f32, z.size as f32],
        }
    }
}

/// The `SunGrid` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct GridConstants {
    /// Whole texels from the anchor to the map's corner, texels along its side, unused.
    pub(crate) grid: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_buffers() {
        // Four matrices, eight float4 rows of zone numbers, one of fade numbers.
        assert_eq!(std::mem::size_of::<SunConstants>(), 4 * 64 + 9 * 16);
        assert_eq!(std::mem::size_of::<GridConstants>(), 16);
    }
}
