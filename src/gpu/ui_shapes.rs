//! The UI's shapes on the graphics card (`ui::shape`): each one a quad over
//! its pixels whose `ps_ui_shape` runs the CPU's whole-number maths, read
//! from 11 rows of numbers per shape (t28), the shared tables (t29), image
//! maps (t30) and the image atlas (t31). Groups: `save` copies the picture
//! under a group into a picture-sized texture per nesting depth, and the
//! restore reads it back (t32). Blended with the rectangles' blend state.

use super::pipeline::{bytecode, element};
use crate::sys::d3d11::*;
use crate::ui::shape::{tables, Atlas, Paint, Shape, ShapeKind};

/// uint4 rows per shape (the layout in `shaders.hlsl`).
pub const ROWS: usize = 11;
/// The first shader slot of the shape buffers.
const SLOT: u32 = 28;
/// Bytes per vertex: clip x and y, the shape's number.
const STRIDE: u32 = 12;

pub struct GpuShapes {
    vs: VertexShader,
    ps: PixelShader,
    layout: InputLayout,
    tables: (Buffer, ShaderView),
    rows: Option<(Buffer, ShaderView, usize)>,
    maps: Option<(Buffer, ShaderView, usize)>,
    vertices: Option<(Buffer, usize)>,
    atlas: Option<(Texture2d, ShaderView, u64)>,
    /// One picture-sized texture per group depth, and their size.
    saved: Vec<(Texture2d, ShaderView)>,
    saved_size: (u32, u32),
    depth: usize,
}

/// A dynamic typed buffer of `count` elements of `size` bytes.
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

fn bytes(words: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), std::mem::size_of_val(words)) }
}

fn pack(c: [u8; 4]) -> u32 {
    u32::from_le_bytes(c)
}

/// A shape's rows; image maps go on the end of `maps` (Direct3D 12 writes the same, `gpu12::ui_shapes`).
pub(crate) fn rows(s: &Shape, maps: &mut Vec<u32>, out: &mut Vec<u32>) {
    let i = |v: [i32; 4]| v.map(|x| x as u32);
    let paint = match s.paint {
        Paint::Solid(_) => 0,
        Paint::Gradient { .. } => 1,
        Paint::Image { .. } => 2,
    };
    let mut r = [[0u32; 4]; ROWS];
    r[0] = i(s.a.rect);
    r[1] = i(s.a.radii);
    r[2] = i(s.b.rect);
    r[3] = i(s.b.radii);
    r[4] = [s.kind as u32, s.sigma as u32, s.sides, paint];
    r[5] = i(s.widths);
    r[8] = [0, 0, s.opacity, s.clip_shape as u32];
    match &s.paint {
        Paint::Solid(c) => r[6][0] = pack(*c),
        Paint::Gradient { dir, stops } => {
            r[6] = [0, dir[0] as u32, dir[1] as u32, stops.len() as u32];
            for (k, (at, c)) in stops.iter().enumerate() {
                r[7 + k / 2][(k % 2) * 2] = *at as u32;
                r[7 + k / 2][(k % 2) * 2 + 1] = pack(*c);
            }
        }
        Paint::Image { at, columns, rows, tint } => {
            r[6][0] = pack(*tint);
            r[7] = *at;
            r[8][0] = (maps.len() as i32 - s.area[0]) as u32;
            maps.extend(columns.iter().map(|&u| u as u32));
            r[8][1] = (maps.len() as i32 - s.area[1]) as u32;
            maps.extend(rows.iter().map(|&v| v as u32));
        }
    }
    out.extend(r.iter().flatten());
}

impl GpuShapes {
    pub fn new(device: &Device) -> Result<Self, String> {
        let elements =
            [element(b"POSITION\0", 0, FORMAT_R32G32_FLOAT, 0, 0), element(b"INDEX\0", 0, FORMAT_R32_UINT, 0, 8)];
        let t = tables();
        let words: Vec<u32> = t.phi.iter().chain(&t.gauss).copied().collect();
        let desc = BufferDesc {
            byte_width: (words.len() * 4) as u32,
            usage: USAGE_IMMUTABLE,
            bind_flags: BIND_SHADER_RESOURCE,
            ..Default::default()
        };
        let buffer = device.buffer(&desc, Some(bytes(&words)))?;
        let view = ShaderViewDesc {
            format: FORMAT_R32_UINT,
            view_dimension: SRV_DIMENSION_BUFFER,
            union: [0, words.len() as u32, 0, 0],
        };
        let view = device.shader_view(&buffer.0, Some(&view))?;
        Ok(GpuShapes {
            vs: device.vertex_shader(bytecode("vs_ui_shape"))?,
            ps: device.pixel_shader(bytecode("ps_ui_shape"))?,
            layout: device.input_layout(&elements, bytecode("vs_ui_shape"))?,
            tables: (buffer, view),
            rows: None,
            maps: None,
            vertices: None,
            atlas: None,
            saved: Vec::new(),
            saved_size: (0, 0),
            depth: 0,
        })
    }

    fn sync_atlas(&mut self, device: &Device, atlas: &Atlas) -> Result<(), String> {
        if matches!(&self.atlas, Some((_, _, v)) if *v == atlas.version) {
            return Ok(());
        }
        let (w, h) = (atlas.width.max(1), atlas.height.max(1));
        let blank = [0u32];
        let pixels = if atlas.pixels.is_empty() { &blank[..] } else { &atlas.pixels[..] };
        let desc = Texture2dDesc {
            width: w,
            height: h,
            mip_levels: 1,
            array_size: 1,
            format: FORMAT_R8G8B8A8_UINT,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_IMMUTABLE,
            bind_flags: BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let texture = device.texture2d(&desc, Some((bytes(pixels), w * 4)))?;
        let view = device.shader_view(&texture.0, None)?;
        self.atlas = Some((texture, view, atlas.version));
        Ok(())
    }

    /// Draws `shapes` over the output, in order.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &Device,
        ctx: &Context,
        output: &RenderView,
        size: (u32, u32),
        states: (&RasterizerState, &DepthState, &BlendState),
        shapes: &[Shape],
        atlas: &Atlas,
    ) -> Result<(), String> {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let mut words = Vec::with_capacity(shapes.len() * ROWS * 4);
        let mut maps = Vec::new();
        let mut vertices: Vec<u32> = Vec::with_capacity(shapes.len() * 18);
        for s in shapes {
            let [x0, y0, x1, y1] = s.area.map(|v| v as f32);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            rows(s, &mut maps, &mut words);
            let index = (words.len() / (ROWS * 4) - 1) as u32;
            for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
                vertices.extend([(x / w * 2.0 - 1.0).to_bits(), (1.0 - y / h * 2.0).to_bits(), index]);
            }
        }
        if vertices.is_empty() {
            return Ok(());
        }
        self.sync_atlas(device, atlas)?;
        let need_rows = words.len() / 4;
        if !matches!(&self.rows, Some((_, _, c)) if *c >= need_rows) {
            let c = need_rows.next_power_of_two().max(64);
            let (b, v) = typed(device, c, 16, FORMAT_R32G32B32A32_UINT)?;
            self.rows = Some((b, v, c));
        }
        let need_maps = maps.len().max(1);
        if !matches!(&self.maps, Some((_, _, c)) if *c >= need_maps) {
            let c = need_maps.next_power_of_two().max(1024);
            let (b, v) = typed(device, c, 4, FORMAT_R32_SINT)?;
            self.maps = Some((b, v, c));
        }
        let vbytes = bytes(&vertices);
        if !matches!(&self.vertices, Some((_, c)) if *c >= vbytes.len()) {
            let c = vbytes.len().next_power_of_two();
            let desc = BufferDesc {
                byte_width: c as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.vertices = Some((device.buffer(&desc, None)?, c));
        }
        let (rows, maps_buf, vbuf) = (
            self.rows.as_ref().expect("made above"),
            self.maps.as_ref().expect("made above"),
            self.vertices.as_ref().expect("made above"),
        );
        ctx.write_buffer(&rows.0, bytes(&words))?;
        if !maps.is_empty() {
            ctx.write_buffer(&maps_buf.0, bytes(&maps))?;
        }
        ctx.write_buffer(&vbuf.0, vbytes)?;
        let atlas_view = &self.atlas.as_ref().expect("made by sync_atlas").1;
        let saved = self.depth.checked_sub(1).map(|d| &self.saved[d].1);
        ctx.ps_shader_views(SLOT, &[Some(&rows.1), Some(&self.tables.1), Some(&maps_buf.1), Some(atlas_view), saved]);
        ctx.render_targets(&[output], None);
        ctx.viewport(size.0, size.1);
        ctx.depth_state(states.1);
        ctx.rasterizer_state(states.0);
        ctx.input_layout(Some(&self.layout));
        ctx.vertex_buffer(0, &vbuf.0, STRIDE);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.vs);
        ctx.ps_shader(Some(&self.ps));
        ctx.blend_state(Some(states.2));
        ctx.draw((vertices.len() / 3) as u32, 0);
        ctx.blend_state(None);
        ctx.ps_shader_views(SLOT, &[None, None, None, None, None]);
        Ok(())
    }

    /// Keeps the picture under `area` for the restore that ends this group.
    pub fn save(
        &mut self,
        device: &Device,
        ctx: &Context,
        output: &Texture2d,
        size: (u32, u32),
        area: [i32; 4],
    ) -> Result<(), String> {
        if self.saved_size != size {
            self.saved.clear();
            self.saved_size = size;
        }
        if self.saved.len() <= self.depth {
            let desc = Texture2dDesc {
                width: size.0,
                height: size.1,
                mip_levels: 1,
                array_size: 1,
                format: FORMAT_R8G8B8A8_UNORM,
                sample_desc: SampleDesc { count: 1, quality: 0 },
                usage: USAGE_DEFAULT,
                bind_flags: BIND_SHADER_RESOURCE,
                cpu_access_flags: 0,
                misc_flags: 0,
            };
            let texture = device.texture2d(&desc, None)?;
            let view = device.shader_view(&texture.0, None)?;
            self.saved.push((texture, view));
        }
        let [x0, y0, x1, y1] = crate::ui::on_picture(area, size.0 as usize, size.1 as usize);
        if x0 < x1 && y0 < y1 {
            let b =
                TexelBox { left: x0 as u32, top: y0 as u32, front: 0, right: x1 as u32, bottom: y1 as u32, back: 1 };
            ctx.copy_area(&self.saved[self.depth].0 .0, &output.0, &b);
        }
        self.depth += 1;
        Ok(())
    }

    /// Ends the newest group: `restore` (a [`ShapeKind::Restore`]) mixes its saved picture back.
    #[allow(clippy::too_many_arguments)]
    pub fn restore(
        &mut self,
        device: &Device,
        ctx: &Context,
        output: &RenderView,
        size: (u32, u32),
        states: (&RasterizerState, &DepthState, &BlendState),
        restore: &Shape,
        atlas: &Atlas,
    ) -> Result<(), String> {
        debug_assert_eq!(restore.kind, ShapeKind::Restore);
        let area = crate::ui::on_picture(restore.area, size.0 as usize, size.1 as usize);
        let shape = Shape { area, ..restore.clone() };
        let result = self.draw(device, ctx, output, size, states, &[shape], atlas);
        self.depth = self.depth.saturating_sub(1);
        result
    }
}

impl super::GpuRenderer {
    fn shapes(&mut self) -> Result<&mut GpuShapes, String> {
        if self.shapes.is_none() {
            self.shapes = Some(GpuShapes::new(&self.device)?);
        }
        Ok(self.shapes.as_mut().expect("made above"))
    }

    /// One part of a UI frame that isn't panels or text: shapes, a save or a restore.
    pub(super) fn draw_ui_part(&mut self, part: &crate::ui::Part, atlas: &Atlas) -> Result<(), String> {
        use crate::ui::Part;
        let size = (self.scene_targets.width, self.scene_targets.height);
        self.shapes()?;
        let output = self.output.as_ref().expect("an output exists outside resize");
        let states = (&self.pipe.cull_none, &self.pipe.depth_off, &self.pipe.ui.blend);
        let shapes = self.shapes.as_mut().expect("made above");
        match part {
            Part::Shapes(ss) => shapes.draw(&self.device, &self.ctx, output.view(), size, states, ss, atlas),
            Part::Save(area) => shapes.save(&self.device, &self.ctx, output.texture(), size, *area),
            Part::Restore(s) => shapes.restore(&self.device, &self.ctx, output.view(), size, states, s, atlas),
            Part::Panels(_) | Part::Text(_) => Ok(()),
        }
    }
}
