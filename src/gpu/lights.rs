//! The point lights and spotlights on the card: each camera's
//! [`LightGrid`] (`render::clusters`), uploaded as three typed buffers the
//! scene shaders read (t21 lamps, t22 each cluster's start and count, t23
//! the lists), so the card loops the same lights in the same order as the
//! CPU. Made the first time a scene has lights; a scene without any binds
//! nothing and the shaders skip the loop (`light_count` is 0).

use crate::render::clusters::{LightGrid, CELLS};
use crate::render::lights::Lamp;
use crate::render::spot_shadows::Tile;
use crate::scene::MAX_VIEW_LIGHTS;
use crate::sys::d3d11::*;

/// The first shader slot of the three buffers.
pub const FIRST_SLOT: u32 = 21;
/// Float4s per lamp: place and 1/range², aim and cone scale, color and
/// cone offset, shadow tile (-1: none), how strongly it lights the fog, an
/// area light's half height and its shape (`render::area`; 0: a plain point or
/// spot), and its sideways direction and half width.
pub const ROWS: usize = 5;

pub struct GpuLights {
    lamps: (Buffer, ShaderView),
    cells: (Buffer, ShaderView),
    items: Option<(Buffer, ShaderView, usize)>,
    /// Reused for the bytes of each upload.
    bytes: Vec<u32>,
}

/// A dynamic buffer of `count` elements of `format` (`size` bytes each) and a view of all of them.
fn typed(device: &Device, count: usize, size: usize, format: u32) -> Result<(Buffer, ShaderView), String> {
    let desc = BufferDesc {
        byte_width: (count * size) as u32,
        usage: USAGE_DYNAMIC,
        bind_flags: BIND_SHADER_RESOURCE,
        cpu_access_flags: CPU_ACCESS_WRITE,
        ..Default::default()
    };
    let buffer = device.buffer(&desc, None)?;
    let view = ShaderViewDesc { format, view_dimension: SRV_DIMENSION_BUFFER, union: [0, count as u32, 0, 0] };
    let view = device.shader_view(&buffer.0, Some(&view))?;
    Ok((buffer, view))
}

/// A lamp as the shaders read it.
pub fn rows(l: &Lamp) -> [[f32; 4]; ROWS] {
    let tile = l.shadow.map_or(-1.0, f32::from);
    // The shape's number is 1 to 4, plus 8 when two-sided (0: none).
    let (shape, half, right) = l.area.map_or((0.0, [0.0; 2], [0.0; 3]), |a| {
        (a.code() + if a.two_sided { 8.0 } else { 0.0 }, a.half, [a.right.x, a.right.y, a.right.z])
    });
    [
        [l.at.x, l.at.y, l.at.z, l.inv_range2],
        [l.dir.x, l.dir.y, l.dir.z, l.scale],
        [l.color.x, l.color.y, l.color.z, l.offset],
        [tile, l.volume, half[1], shape],
        [right[0], right[1], right[2], half[0]],
    ]
}

impl GpuLights {
    pub fn new(device: &Device) -> Result<Self, String> {
        Ok(GpuLights {
            lamps: typed(device, MAX_VIEW_LIGHTS * ROWS, 16, FORMAT_R32G32B32A32_FLOAT)?,
            cells: typed(device, CELLS, 8, FORMAT_R32G32_UINT)?,
            items: None,
            bytes: Vec::new(),
        })
    }

    /// Uploads one view's grid (a grid with no lamps uploads nothing).
    pub fn upload(&mut self, device: &Device, ctx: &Context, grid: &LightGrid) -> Result<(), String> {
        if grid.lamps.is_empty() {
            return Ok(());
        }
        self.bytes.clear();
        // Direct3D 11 draws every area light as the point or spot it is without a size.
        let plain = |l: &Lamp| rows(&Lamp { area: None, ..*l });
        self.bytes.extend(grid.lamps.iter().flat_map(|l| plain(l).into_iter().flatten().map(f32::to_bits)));
        write(ctx, &self.lamps.0, &self.bytes)?;
        self.bytes.clear();
        self.bytes.extend(grid.cells.iter().flatten().copied());
        write(ctx, &self.cells.0, &self.bytes)?;
        let need = grid.items.len().max(1);
        if !matches!(&self.items, Some((_, _, capacity)) if *capacity >= need) {
            let capacity = need.next_power_of_two().max(4096);
            let (buffer, view) = typed(device, capacity, 4, FORMAT_R32_UINT)?;
            self.items = Some((buffer, view, capacity));
        }
        let (buffer, _, _) = self.items.as_ref().expect("made above");
        write(ctx, buffer, &grid.items)
    }

    /// The three views, for `ps_shader_views` at [`FIRST_SLOT`].
    pub fn views(&self) -> [Option<&ShaderView>; 3] {
        [Some(&self.lamps.1), Some(&self.cells.1), self.items.as_ref().map(|i| &i.1)]
    }
}

/// A frame's lights on the card: where they are, each view's grid, and its buffers.
#[derive(Default)]
pub struct ViewLights {
    lamps: Vec<Lamp>,
    grid: LightGrid,
    gpu: Option<GpuLights>,
    /// The shadowed spots' tiles (`render::spot_shadows::plan`).
    tiles: Vec<Tile>,
    /// The lamps and view (camera, aspect) the card's grid was last built
    /// from: the same again (a still camera, still lights) uploads nothing.
    built: Vec<Lamp>,
    built_view: Option<(crate::camera::Camera, f32)>,
}

impl ViewLights {
    /// Puts the scene's lights where they are at `time` and, with
    /// `shadows` on, plans the shadowed spots' tiles (once a frame).
    pub fn place(&mut self, scene: &crate::scene::Scene, time: f32, shadows: bool) {
        crate::render::lights::place(scene, time, &mut self.lamps);
        self.tiles.clear();
        if shadows && !self.lamps.is_empty() {
            crate::render::spot_shadows::plan(scene, time, &mut self.lamps, &mut self.tiles);
        }
    }

    /// The three buffers of the view last listed, when the frame has lights (the fog's light pass reads them).
    pub fn bound(&self) -> Option<[Option<&ShaderView>; 3]> {
        self.gpu.as_ref().filter(|_| !self.lamps.is_empty()).map(|g| g.views())
    }

    /// This frame's shadowed spot tiles, in tile order.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// Where each shadowed spot is and how far it reaches.
    pub fn shadowed_spheres(&self) -> Vec<(crate::math::Vec3, f32)> {
        self.lamps.iter().filter(|l| l.shadow.is_some()).map(|l| (l.at, l.range)).collect()
    }

    /// Lists the lights of one camera's view without uploading them (for
    /// another card's upload); `None` when the frame has none.
    pub fn grid(&mut self, camera: &crate::camera::Camera, aspect: f32) -> Option<&LightGrid> {
        if self.lamps.is_empty() {
            return None;
        }
        self.grid.build(&self.lamps, camera, aspect);
        Some(&self.grid)
    }

    /// Lists and uploads the lights of one camera's view (`aspect`: its
    /// width over height); `None` (nothing bound) when the frame has none.
    pub fn view(
        &mut self,
        device: &Device,
        ctx: &Context,
        camera: &crate::camera::Camera,
        aspect: f32,
    ) -> Result<Option<&LightGrid>, String> {
        if self.lamps.is_empty() {
            return Ok(None);
        }
        if self.gpu.is_none() {
            self.gpu = Some(GpuLights::new(device)?);
        }
        let gpu = self.gpu.as_mut().expect("made above");
        let view = Some((*camera, aspect));
        if self.built_view != view || self.built != self.lamps {
            self.built_view = None; // until the upload below has worked
            self.grid.build(&self.lamps, camera, aspect);
            gpu.upload(device, ctx, &self.grid)?;
            self.built.clear();
            self.built.extend_from_slice(&self.lamps);
            self.built_view = view;
        }
        ctx.ps_shader_views(FIRST_SLOT, &gpu.views());
        Ok(Some(&self.grid))
    }
}

fn write(ctx: &Context, buffer: &Buffer, words: &[u32]) -> Result<(), String> {
    let bytes = unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), std::mem::size_of_val(words)) };
    ctx.write_buffer(buffer, bytes)
}
