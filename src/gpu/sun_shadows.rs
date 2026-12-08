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
//! keeps its map (`render::zone_keep`).

use super::constants::{bytes_of, flat, FrameConstants};
use super::sun_layer::GpuLayer;
use crate::render::cascades::{Cascade, Zones, MAX_CASCADES};
use crate::sys::d3d11::*;

/// The constant buffer slot of the zones' numbers.
pub const CONSTANTS_SLOT: u32 = 5;
/// The constant buffer slot of the grid's numbers (`SunGrid`).
pub const GRID_SLOT: u32 = 6;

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

/// The `SunGrid` constant buffer in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
struct GridConstants {
    /// Whole texels from the anchor to the map's corner, texels along its side, unused.
    grid: [f32; 4],
    /// For `ps_depth_copy`: added to a texel's place, the source slice, unused.
    copy: [i32; 4],
}

pub struct GpuSunShadows {
    pub size: u32,
    pub(super) texture: Texture2d,
    slices: Vec<DepthView>,
    pub view: ShaderView,
    pub constants: Buffer,
    grid: Buffer,
    /// Per zone, its layer of still casters if it keeps one (`sun_layer`).
    pub(super) layers: [Option<GpuLayer>; MAX_CASCADES],
}

/// A depth texture array of `count` slices, `size` texels square.
pub(super) fn depth_desc(size: u32, count: u32) -> Texture2dDesc {
    Texture2dDesc {
        width: size,
        height: size,
        mip_levels: 1,
        array_size: count,
        format: FORMAT_R32_TYPELESS,
        sample_desc: SampleDesc { count: 1, quality: 0 },
        usage: USAGE_DEFAULT,
        bind_flags: BIND_DEPTH_STENCIL | BIND_SHADER_RESOURCE,
        cpu_access_flags: 0,
        misc_flags: 0,
    }
}

/// A depth texture array ([`depth_desc`]): the texture, a view to draw into
/// per slice, and one to read them all.
pub(super) fn depth_array(device: &Device, size: u32, count: u32) -> Result<DepthArray, String> {
    let tex = device.texture2d(&depth_desc(size, count), None)?;
    let slices = (0..count)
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
        union: [0, 1, 0, count],
    };
    let view = device.shader_view(&tex.0, Some(&srv))?;
    Ok(DepthArray { texture: tex, slices, view })
}

/// What [`depth_array`] makes.
pub(super) struct DepthArray {
    pub texture: Texture2d,
    pub slices: Vec<DepthView>,
    pub view: ShaderView,
}

impl GpuSunShadows {
    pub fn new(device: &Device, size: u32) -> Result<Self, String> {
        let DepthArray { texture, slices, view } = depth_array(device, size, MAX_CASCADES as u32)?;
        let buffer = |bytes: usize| {
            let desc = BufferDesc {
                byte_width: bytes as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_CONSTANT_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            device.buffer(&desc, None)
        };
        Ok(GpuSunShadows {
            size,
            texture,
            slices,
            view,
            constants: buffer(std::mem::size_of::<SunConstants>())?,
            grid: buffer(std::mem::size_of::<GridConstants>())?,
            layers: Default::default(),
        })
    }

    /// Uploads `zones`' numbers for the scene shaders.
    pub fn update(&self, ctx: &Context, zones: &Zones) -> Result<(), String> {
        ctx.write_buffer(&self.constants, bytes_of(&SunConstants::new(zones)))
    }

    /// Uploads zone `c`'s grid numbers, and for a depth copy the shift and source slice.
    pub(super) fn write_grid(&self, ctx: &Context, c: &Cascade, shift: [i32; 2], slice: usize) -> Result<(), String> {
        let o = c.grid.offset();
        let grid =
            GridConstants { grid: [o[0], o[1], c.size as f32, 0.0], copy: [shift[0], shift[1], slice as i32, 0] };
        ctx.write_buffer(&self.grid, bytes_of(&grid))
    }

    /// The grid's numbers (b6).
    pub(super) fn grid(&self) -> &Buffer {
        &self.grid
    }

    /// Zone `i`'s depth view.
    pub fn slice(&self, i: usize) -> &DepthView {
        &self.slices[i]
    }
}

impl super::GpuRenderer {
    /// Step 1 of a pane: the sun's zones that `redraw` names, each into its
    /// slice: the casters `instances` picked for it, through its grid, or for
    /// zones `layered` its layer and the moving ones (`sun_layer`). The
    /// frame's constants `frame` go back after.
    pub(super) fn draw_sun_zones(
        &self,
        z: &Zones,
        redraw: &[bool; MAX_CASCADES],
        layered: &[bool; MAX_CASCADES],
        frame: &FrameConstants,
    ) -> Result<(), String> {
        let (ctx, Some(sun)) = (&self.ctx, &self.sun) else { return Ok(()) };
        sun.update(ctx, z)?;
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.depth_state(&self.pipe.depth_write);
        ctx.vs_shader(&self.pipe.vs_sun_shadow);
        ctx.vs_constant_buffers(GRID_SLOT, &[&sun.grid]);
        ctx.ps_shader(None);
        for (i, c) in z.cascades[..z.count].iter().enumerate().filter(|(i, _)| redraw[*i]) {
            ctx.viewport(c.size as u32, c.size as u32);
            let constants = FrameConstants { light_vp: flat(&c.grid.drawing(&z.sun_view)), ..*frame };
            ctx.write_buffer(&self.pipe.frame, bytes_of(&constants))?;
            sun.write_grid(ctx, c, [0, 0], 0)?;
            if layered[i] {
                self.draw_layer_zone(sun, z, i)?;
                continue;
            }
            ctx.render_targets(&[], Some(sun.slice(i)));
            ctx.clear_depth(sun.slice(i), 1.0);
            self.instances.shadow[i].iter().for_each(|b| self.draw_batch(b));
            self.draw_cells(&self.instances.shadow_cells[i])?;
        }
        ctx.write_buffer(&self.pipe.frame, bytes_of(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_buffers() {
        // Four matrices, eight float4 rows of zone numbers, one of fade numbers.
        assert_eq!(std::mem::size_of::<SunConstants>(), 4 * 64 + 9 * 16);
        assert_eq!(std::mem::size_of::<GridConstants>(), 2 * 16);
    }
}
