//! The sun's shadow zones on the card: one depth texture array with a
//! slice per zone (`render::cascades::MAX_CASCADES`), as big as the largest
//! zone's map and made again when that changes, and the `Sun` constant
//! buffer (b5) with each zone's matrix and numbers exactly as
//! `cascades::Zones::plan` worked them out. A zone with a smaller map
//! (`shadow-zone-scale`) draws into the top-left corner of its slice and
//! lookups stay inside it. The scene shaders read the slices at t0
//! (`shadow_lit` in `shaders.hlsl`, the CPU's `render::sun_shadows`).
//!
//! Each pane plans its own zones (they follow its camera), so each pane
//! draws the slices again before its scene pass; with one pane, a zone with
//! `shadow-zone-refresh` above 1 keeps its slice between frames as the CPU
//! keeps its map (`render::zone_keep`).

use super::constants::{bytes_of, flat};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::sys::d3d11::*;

/// The constant buffer slot of the zones' numbers.
pub const CONSTANTS_SLOT: u32 = 5;

/// The `Sun` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SunConstants {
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
    fn new(z: &Zones) -> Self {
        let c = &z.cascades;
        SunConstants {
            light_vp: std::array::from_fn(|i| flat(&c[i].light_vp)),
            zone: std::array::from_fn(|i| [c[i].end, c[i].blend_from, c[i].normal_offset, c[i].bias]),
            widen: std::array::from_fn(|i| [c[i].widen, c[i].size as f32, 0.0, 0.0]),
            fade: [z.fade_from, z.distance, z.count as f32, z.size as f32],
        }
    }
}

pub struct GpuSunShadows {
    pub size: u32,
    slices: Vec<DepthView>,
    pub view: ShaderView,
    pub constants: Buffer,
}

impl GpuSunShadows {
    pub fn new(device: &Device, size: u32) -> Result<Self, String> {
        let desc = Texture2dDesc {
            width: size,
            height: size,
            mip_levels: 1,
            array_size: MAX_CASCADES as u32,
            format: FORMAT_R32_TYPELESS,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_DEFAULT,
            bind_flags: BIND_DEPTH_STENCIL | BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let tex = device.texture2d(&desc, None)?;
        let slices = (0..MAX_CASCADES as u32)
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
            union: [0, 1, 0, MAX_CASCADES as u32],
        };
        let buffer = BufferDesc {
            byte_width: std::mem::size_of::<SunConstants>() as u32,
            usage: USAGE_DYNAMIC,
            bind_flags: BIND_CONSTANT_BUFFER,
            cpu_access_flags: CPU_ACCESS_WRITE,
            ..Default::default()
        };
        Ok(GpuSunShadows {
            size,
            slices,
            view: device.shader_view(&tex.0, Some(&srv))?,
            constants: device.buffer(&buffer, None)?,
        })
    }

    /// Uploads `zones`' numbers for the scene shaders.
    pub fn update(&self, ctx: &Context, zones: &Zones) -> Result<(), String> {
        ctx.write_buffer(&self.constants, bytes_of(&SunConstants::new(zones)))
    }

    /// Zone `i`'s depth view.
    pub fn slice(&self, i: usize) -> &DepthView {
        &self.slices[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_buffer() {
        // Four matrices, eight float4 rows of zone numbers, one of fade numbers.
        assert_eq!(std::mem::size_of::<SunConstants>(), 4 * 64 + 9 * 16);
    }
}
