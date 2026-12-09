//! Text on the graphics card: the same glyph quads as `text::draw` on the
//! CPU (`text::quads`), blended by the same integer rule in `ps_text`, so
//! both renderers give the same pixels. Each atlas is uploaded as an 8-bit
//! integer texture (again when it has grown). Per text block, in order:
//! clear its quads in a coverage target, add its glyphs' coverage there,
//! copy the picture under the block, then blend over that copy into the output.

use super::pipeline::{bytecode, element};
use crate::sys::d3d11::*;
use crate::text::{self, Glyphs, Quad, TextDraw};

/// Bytes per text vertex: clip position (2 floats), atlas offset (2 ints), color (1 uint).
const STRIDE: u32 = 20;

/// One uploaded atlas: which (font, size), at which version, and its texture.
struct Uploaded {
    font: u64,
    px: u32,
    version: u64,
    view: ShaderView,
    _texture: Texture2d,
}

/// Screen-sized targets: added-up coverage (one float a pixel), and the
/// copy of the picture under the text being drawn.
struct Targets {
    width: u32,
    height: u32,
    coverage_target: RenderView,
    coverage_view: ShaderView,
    under: Texture2d,
    under_view: ShaderView,
}

pub struct GpuText {
    vs: VertexShader,
    zero: PixelShader,
    add: PixelShader,
    blend: PixelShader,
    layout: InputLayout,
    adding: BlendState,
    atlases: Vec<Uploaded>,
    targets: Option<Targets>,
    vertices: Option<(Buffer, usize)>,
}

impl GpuText {
    /// How many atlas textures it holds.
    pub fn atlases(&self) -> usize {
        self.atlases.len()
    }

    pub fn new(device: &Device) -> Result<Self, String> {
        let elements = [
            element(b"POSITION\0", 0, FORMAT_R32G32_FLOAT, 0, 0),
            element(b"ATLAS\0", 0, FORMAT_R32G32_SINT, 0, 8),
            element(b"COLOR\0", 0, FORMAT_R32_UINT, 0, 16),
        ];
        let add_one = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_ONE,
            dest_blend: BLEND_ONE,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ONE,
            dest_blend_alpha: BLEND_ONE,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut adding = BlendDesc::default();
        adding.render_target[0] = add_one;
        Ok(GpuText {
            vs: device.vertex_shader(bytecode("vs_text"))?,
            zero: device.pixel_shader(bytecode("ps_text_zero"))?,
            add: device.pixel_shader(bytecode("ps_text_add"))?,
            blend: device.pixel_shader(bytecode("ps_text"))?,
            layout: device.input_layout(&elements, bytecode("vs_text"))?,
            adding: device.blend_state(&adding)?,
            atlases: Vec::new(),
            targets: None,
            vertices: None,
        })
    }

    /// Draws `items` over `output` (a `width` x `height` RGBA8 texture and its view).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &Device,
        ctx: &Context,
        output: (&Texture2d, &RenderView),
        size: (u32, u32),
        states: (&RasterizerState, &DepthState),
        glyphs: &mut Glyphs,
        items: &[TextDraw],
    ) -> Result<(), String> {
        let quads = text::quads(glyphs, items);
        if quads.is_empty() {
            return Ok(());
        }
        let (width, height) = size;
        self.sync_targets(device, width, height)?;
        let places = self.sync_atlases(device, glyphs, &quads)?;
        self.upload(device, ctx, &vertices(&quads, items, width, height))?;
        let t = self.targets.as_ref().expect("made by sync_targets");
        let (buffer, _) = self.vertices.as_ref().expect("made by upload");
        ctx.input_layout(Some(&self.layout));
        ctx.vertex_buffer(0, buffer, STRIDE);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.vs);
        ctx.rasterizer_state(states.0);
        ctx.depth_state(states.1);
        ctx.viewport(width, height);
        let mut start = 0;
        while start < quads.len() {
            let item = quads[start].item;
            let count = quads[start..].iter().take_while(|q| q.item == item).count();
            let mine = &quads[start..start + count];
            let (first, vertex_count) = (start as u32 * 6, count as u32 * 6);
            start += count;
            let Some(area) = area(mine, width, height) else { continue };
            // 1 and 2: this block's coverage, added up.
            ctx.ps_shader_views(19, &[None, None]);
            ctx.render_targets(&[&t.coverage_target], None);
            ctx.blend_state(None);
            ctx.ps_shader(Some(&self.zero));
            ctx.draw(vertex_count, first);
            ctx.blend_state(Some(&self.adding));
            ctx.ps_shader(Some(&self.add));
            let atlas = places[mine[0].atlas].expect("every atlas drawn from was uploaded");
            ctx.ps_shader_views(18, &[Some(&self.atlases[atlas].view)]);
            ctx.draw(vertex_count, first);
            // 3 and 4: blend over a copy of what is under it.
            ctx.render_targets(&[output.1], None);
            ctx.copy_area(&t.under.0, &output.0 .0, &area);
            ctx.blend_state(None);
            ctx.ps_shader(Some(&self.blend));
            ctx.ps_shader_views(19, &[Some(&t.coverage_view), Some(&t.under_view)]);
            ctx.draw(vertex_count, first);
        }
        ctx.ps_shader_views(18, &[None, None, None]);
        ctx.blend_state(None);
        Ok(())
    }

    fn sync_targets(&mut self, device: &Device, width: u32, height: u32) -> Result<(), String> {
        if matches!(&self.targets, Some(t) if (t.width, t.height) == (width, height)) {
            return Ok(());
        }
        let desc = |format, bind| Texture2dDesc {
            width,
            height,
            mip_levels: 1,
            array_size: 1,
            format,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_DEFAULT,
            bind_flags: bind,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let coverage = device.texture2d(&desc(FORMAT_R32_FLOAT, BIND_RENDER_TARGET | BIND_SHADER_RESOURCE), None)?;
        let under = device.texture2d(&desc(FORMAT_R8G8B8A8_UNORM, BIND_SHADER_RESOURCE), None)?;
        self.targets = Some(Targets {
            width,
            height,
            coverage_target: device.render_view(&coverage.0)?,
            coverage_view: device.shader_view(&coverage.0, None)?,
            under_view: device.shader_view(&under.0, None)?,
            under,
        });
        Ok(())
    }

    /// Releases the textures of atlases `glyphs` dropped (past its caps or
    /// not drawn for a while).
    pub fn forget_dropped(&mut self, glyphs: &Glyphs) {
        let kept = |font: u64, px: u32| glyphs.atlases.iter().any(|a| (a.font.id(), a.px.to_bits()) == (font, px));
        self.atlases.retain(|u| kept(u.font, u.px));
    }

    /// Uploads every atlas `quads` use that is new or has grown; returns,
    /// per atlas of `glyphs`, its place in `self.atlases` (None if not drawn now).
    fn sync_atlases(&mut self, device: &Device, glyphs: &Glyphs, quads: &[Quad]) -> Result<Vec<Option<usize>>, String> {
        self.forget_dropped(glyphs);
        let mut places = Vec::with_capacity(glyphs.atlases.len());
        for (i, a) in glyphs.atlases.iter().enumerate() {
            if !quads.iter().any(|q| q.atlas == i) {
                places.push(None);
                continue;
            }
            let key = (a.font.id(), a.px.to_bits());
            let place = match self.atlases.iter().position(|u| (u.font, u.px) == key) {
                Some(u) if self.atlases[u].version == a.version => u,
                Some(u) => {
                    self.atlases[u] = upload_atlas(device, a)?;
                    u
                }
                None => {
                    self.atlases.push(upload_atlas(device, a)?);
                    self.atlases.len() - 1
                }
            };
            places.push(Some(place));
        }
        Ok(places)
    }

    fn upload(&mut self, device: &Device, ctx: &Context, words: &[u32]) -> Result<(), String> {
        let bytes = unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 4) };
        if !matches!(&self.vertices, Some((_, capacity)) if *capacity >= bytes.len()) {
            let capacity = bytes.len().next_power_of_two();
            let desc = BufferDesc {
                byte_width: capacity as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.vertices = Some((device.buffer(&desc, None)?, capacity));
        }
        let (buffer, _) = self.vertices.as_ref().expect("made above");
        let m = ctx.map(&buffer.0, MAP_WRITE_DISCARD)?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.data.cast::<u8>(), bytes.len()) };
        ctx.unmap(&buffer.0);
        Ok(())
    }
}

fn upload_atlas(device: &Device, a: &text::Atlas) -> Result<Uploaded, String> {
    let desc = Texture2dDesc {
        width: a.width,
        height: a.height.max(1),
        mip_levels: 1,
        array_size: 1,
        format: FORMAT_R8_UINT,
        sample_desc: SampleDesc { count: 1, quality: 0 },
        usage: USAGE_IMMUTABLE,
        bind_flags: BIND_SHADER_RESOURCE,
        cpu_access_flags: 0,
        misc_flags: 0,
    };
    let blank = vec![0u8; a.width as usize];
    let data = if a.height == 0 { &blank[..] } else { &a.pixels[..] };
    let texture = device.texture2d(&desc, Some((data, a.width)))?;
    Ok(Uploaded {
        font: a.font.id(),
        px: a.px.to_bits(),
        version: a.version,
        view: device.shader_view(&texture.0, None)?,
        _texture: texture,
    })
}

/// The pixels the quads cover on the picture, as a copy box.
fn area(quads: &[Quad], width: u32, height: u32) -> Option<TexelBox> {
    let (w, h) = (width as usize, height as usize);
    let (x0, y0, x1, y1) = quads
        .iter()
        .filter_map(|q| text::clip(q, w, h))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
    Some(TexelBox { left: x0 as u32, top: y0 as u32, front: 0, right: x1 as u32, bottom: y1 as u32, back: 1 })
}

/// Six vertices per quad, as raw 4-byte words: clip x and y (floats), the
/// offset from picture pixel to atlas texel (ints), and opacity + color (`gpu12::text` too).
pub(crate) fn vertices(quads: &[Quad], items: &[TextDraw], width: u32, height: u32) -> Vec<u32> {
    let (w, h) = (width as f32, height as f32);
    let mut out = Vec::with_capacity(quads.len() * 30);
    for q in quads {
        let d = &items[q.item];
        let color = (d.alpha as u32) << 24 | (d.color & 0xff_ffff);
        // Clamped far off the picture so the floats stay sane; the viewport cuts the rest.
        let x0 = q.x.clamp(-1 << 20, 1 << 20) as f32;
        let y0 = q.y.clamp(-1 << 20, 1 << 20) as f32;
        let (x1, y1) = (x0 + q.width as f32, y0 + q.height as f32);
        let to_atlas = [(q.atlas_x as i64 - q.x as i64) as i32, (q.atlas_y as i64 - q.y as i64) as i32];
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
            let clip = [x / w * 2.0 - 1.0, 1.0 - y / h * 2.0];
            out.extend_from_slice(&[clip[0].to_bits(), clip[1].to_bits()]);
            out.extend_from_slice(&[to_atlas[0] as u32, to_atlas[1] as u32, color]);
        }
    }
    out
}
