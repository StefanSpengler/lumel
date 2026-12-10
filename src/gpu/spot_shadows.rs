//! Spot shadow tiles on the card: one depth texture array, a 512x512 slice
//! per tile (8), holding what `render::spot_shadows` plans: the same views
//! and the same keys, so a slice is drawn again only when its key changes.
//! The scene shaders read the slices at t24 and each tile's matrix and
//! texel size from the `Spots` constant buffer (b2), in `spot_lit`.
//!
//! An array rather than one big atlas texture: each slice has its own depth
//! view, so clearing and drawing one tile is one call and leaves the others
//! as they are (a single texture can only be cleared whole, or tile by tile
//! by drawing over it). Made the first time a scene has a shadowed spot
//! (`gpu12::shadows`).

use crate::scene::MAX_SHADOWED_SPOTS;

/// The `Spots` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SpotConstants {
    pub(crate) light_vp: [[f32; 16]; MAX_SHADOWED_SPOTS],
    /// x: a texel's width per unit of distance from the spot.
    pub(crate) texel: [[f32; 4]; MAX_SHADOWED_SPOTS],
}
