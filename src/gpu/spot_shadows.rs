//! Spot shadow tiles on the card: one depth texture array, a 512x512 slice
//! per tile (8), holding what `render::spot_shadows` plans: the same views
//! and the same keys, so a slice is drawn again only when its key changes.
//! The scene shaders read the slices at t24 and each tile's matrix and
//! texel size from the `Spots` constant buffer (b2), in `spot_lit`.
//!
//! An array rather than one big atlas texture: each slice has its own depth
//! view, so clearing and drawing one tile is one call and leaves the others
//! as they are (a single texture can only be cleared whole, or tile by tile
//! by drawing over it). Made the first time a scene has a shadowed spot.

use super::constants::flat;
use crate::render::spot_shadows::{Tile, TILE_SIZE};
use crate::scene::MAX_SHADOWED_SPOTS;
use crate::sys::d3d11::*;

/// The shader slot of the slices.
pub const SLOT: u32 = 24;
/// The constant buffer slot of the tiles' matrices.
pub const CONSTANTS_SLOT: u32 = 2;

/// The `Spots` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SpotConstants {
    pub(crate) light_vp: [[f32; 16]; MAX_SHADOWED_SPOTS],
    /// x: a texel's width per unit of distance from the spot; y, z: the view's near and far planes.
    pub(crate) texel: [[f32; 4]; MAX_SHADOWED_SPOTS],
}

pub struct GpuSpotShadows {
    slices: Vec<DepthView>,
    pub view: ShaderView,
    pub constants: Buffer,
    /// The key each slice was last drawn with.
    drawn: Vec<Vec<u32>>,
    /// Whether `constants` holds anything yet, and the bytes last written into it.
    written: (bool, Vec<u8>),
}

impl GpuSpotShadows {
    pub fn new(device: &Device) -> Result<Self, String> {
        let desc = Texture2dDesc {
            width: TILE_SIZE as u32,
            height: TILE_SIZE as u32,
            mip_levels: 1,
            array_size: MAX_SHADOWED_SPOTS as u32,
            format: FORMAT_R32_TYPELESS,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_DEFAULT,
            bind_flags: BIND_DEPTH_STENCIL | BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let tex = device.texture2d(&desc, None)?;
        let slices = (0..MAX_SHADOWED_SPOTS as u32)
            .map(|layer| {
                let dsv = DepthViewDesc {
                    format: FORMAT_D32_FLOAT,
                    view_dimension: DSV_DIMENSION_TEXTURE2DARRAY,
                    flags: 0,
                    union: [0, layer, 1],
                };
                device.depth_view(&tex.0, Some(&dsv))
            })
            .collect::<Result<_, _>>()?;
        let srv = ShaderViewDesc {
            format: FORMAT_R32_FLOAT,
            view_dimension: SRV_DIMENSION_TEXTURE2DARRAY,
            union: [0, 1, 0, MAX_SHADOWED_SPOTS as u32],
        };
        let buffer = BufferDesc {
            byte_width: std::mem::size_of::<SpotConstants>() as u32,
            usage: USAGE_DYNAMIC,
            bind_flags: BIND_CONSTANT_BUFFER,
            cpu_access_flags: CPU_ACCESS_WRITE,
            ..Default::default()
        };
        Ok(GpuSpotShadows {
            slices,
            view: device.shader_view(&tex.0, Some(&srv))?,
            constants: device.buffer(&buffer, None)?,
            drawn: vec![Vec::new(); MAX_SHADOWED_SPOTS],
            written: (false, vec![0; std::mem::size_of::<SpotConstants>()]),
        })
    }

    /// Uploads the tiles' matrices and returns the tiles to draw again
    /// (their key changed), taking their keys as drawn.
    pub fn update(&mut self, ctx: &Context, tiles: &[Tile]) -> Result<Vec<usize>, String> {
        let mut c = SpotConstants { light_vp: [[0.0; 16]; MAX_SHADOWED_SPOTS], texel: [[0.0; 4]; MAX_SHADOWED_SPOTS] };
        let mut stale = Vec::new();
        for (t, tile) in tiles.iter().enumerate() {
            c.light_vp[t] = flat(&tile.light_vp);
            c.texel[t][0] = tile.texel; // Direct3D 11 draws area lights as points: no soft shadow, no near and far
            if self.drawn[t] != tile.key {
                self.drawn[t].clone_from(&tile.key);
                stale.push(t);
            }
        }
        // Still spots: the buffer already holds these numbers.
        let bytes = super::constants::bytes_of(&c);
        if !self.written.0 || self.written.1 != bytes {
            self.written.0 = false; // until the write below has worked
            ctx.write_buffer(&self.constants, bytes)?;
            self.written.1.copy_from_slice(bytes);
            self.written.0 = true;
        }
        Ok(stale)
    }

    /// Tile `t`'s depth view.
    pub fn slice(&self, t: usize) -> &DepthView {
        &self.slices[t]
    }
}
