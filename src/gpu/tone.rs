//! The tone map pass and auto exposure on the card, as `render::tone` and
//! `render::meter` do them on the CPU. The scene pass leaves light in the
//! RGBA16F target; per view, with auto exposure on, `cs_meter` counts its
//! pixels into 128 whole-number bins (u0) and `cs_adapt`, on one thread,
//! turns the bins into the view's ev for this frame and keeps it in
//! `exposure_state` (u1, read as t25); then `ps_tone` writes the 8-bit picture
//! FXAA reads. The ev stays on the card; the CPU only says how many world
//! steps passed since the view's last frame (or to snap), with the same
//! rules (`meter::steps_since`), and the step factors. A grade's table is
//! baked on the CPU (`render::grade`, the same numbers) and uploaded once
//! per grade (t35). No allocation per frame unless a grade changes.

use super::constants::bytes_of;
use super::pipeline::{bytecode, constant_buffer};
use crate::render::film::{Film, IDENTITY};
use crate::render::grade::{self, Grade, Lut};
use crate::render::lens;
use crate::render::meter::{self, Meter, BINS};
use crate::sys::d3d11::*;

/// `exposure_state`'s texture slot and the Tone constants' slot.
pub const STATE_SLOT: u32 = 25;
/// The grade's table (`grade_nodes`).
pub const GRADE_SLOT: u32 = 35;
/// The Lens constants' slot.
pub const LENS_SLOT: u32 = 8;

/// The Lens constant buffer (b8), byte for byte: `render::lens::View`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LensConstants {
    vignette: f32,
    smoothness: f32,
    roundness: f32,
    /// 1: pixels read their light elsewhere; 2: vignettes; 4: natural vignette; 8: grain.
    flags: u32,
    center: [f32; 2],
    tan_half: [f32; 2],
    aberration: f32,
    grain: f32,
    grain_response: f32,
    grain_size: f32,
    distortion: [f32; 2],
    tangential: [f32; 2],
    scale: f32,
    panini: f32,
    squeeze: f32,
    step: u32,
    size: [u32; 2],
    pad: [f32; 2],
}

impl LensConstants {
    pub(crate) fn new(view: Option<&lens::View>) -> LensConstants {
        let Some(v) = view else { return LensConstants::default() };
        let l = &v.lens;
        let flags = l.moves() as u32 | (l.vignettes() as u32) << 1 | (l.natural_vignette as u32) << 2;
        LensConstants {
            vignette: l.vignette,
            smoothness: l.vignette_smoothness,
            roundness: l.vignette_roundness,
            flags: flags | ((l.grain > 0.0) as u32) << 3,
            center: l.vignette_center,
            tan_half: v.tan_half,
            aberration: l.chromatic_aberration * lens::ABERRATION,
            grain: l.grain,
            grain_response: l.grain_response,
            grain_size: l.grain_size,
            distortion: l.distortion,
            tangential: l.distortion_tangential,
            scale: l.distortion_scale,
            panini: l.panini,
            squeeze: l.panini_squeeze,
            step: v.step as u32,
            size: [v.size.0 as u32, v.size.1 as u32],
            pad: [0.0; 2],
        }
    }
}
pub const CONSTANTS_SLOT: u32 = 3;
/// Views with an ev of their own (later panes have no auto exposure, as on the CPU).
pub const MAX_METERS: usize = meter::METERED_PANES;
/// `meter_steps` that snaps to the target.
pub(crate) const SNAP: u32 = u32::MAX;

/// The Tone constant buffer (b3), byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToneConstants {
    rows: [[f32; 4]; 3],
    curve: u32,
    auto_on: u32,
    slot: u32,
    steps: u32,
    ev_min: f32,
    ev_max: f32,
    step_up: f32,
    step_down: f32,
    log_target: f32,
    window: i32,
    bloom: f32,
    shift: i32,
    glow_size: [u32; 2],
    /// 1: the grade's table (t35) is read.
    grade: u32,
    /// Film::dither.
    dither: f32,
}

impl ToneConstants {
    /// `film`'s numbers for view `slot`, `steps` world steps after its last
    /// frame (`SNAP`: snap), its light pre-exposed (`Film::pre_stops`), and
    /// the glow's size if bloom is drawn (`None`: no bloom).
    pub(crate) fn new(film: &Film, slot: usize, steps: u32, glow: Option<(u32, u32)>) -> ToneConstants {
        let m = film.matrix_after(film.pre_stops()).unwrap_or(IDENTITY);
        let a = &film.auto;
        ToneConstants {
            rows: m.map(|r| [r[0], r[1], r[2], 0.0]),
            curve: film.curve as u32,
            auto_on: a.on as u32,
            slot: slot as u32,
            steps,
            ev_min: a.min,
            ev_max: a.max,
            step_up: meter::step_factor(a.up),
            step_down: meter::step_factor(a.down),
            log_target: a.target.log2(),
            window: meter::window_stops(film),
            bloom: if glow.is_some() { film.bloom.min(1.0) } else { 0.0 },
            shift: meter::window_stops(film) - film.pre_stops(),
            glow_size: glow.map_or([0, 0], |(w, h)| [w, h]),
            grade: !film.grade.is_none() as u32,
            dither: film.dither,
        }
    }
}

pub struct GpuTone {
    ps_tone: PixelShader,
    cs_meter: ComputeShader,
    cs_adapt: ComputeShader,
    constants: Buffer,
    lens: Buffer,
    bins: UnorderedView,
    state: UnorderedView,
    state_view: ShaderView,
    /// The world step of each view's last frame with auto exposure on.
    last: [Option<i64>; MAX_METERS],
    /// Uploaded grade tables, the last used at the end ([`grade::KEEP`] of them).
    grades: Vec<(Grade, Buffer, ShaderView)>,
    /// Tables uploaded so far.
    pub grade_uploads: usize,
}

impl GpuTone {
    pub fn new(device: &Device) -> Result<GpuTone, String> {
        let buffer = |count: usize, bind: u32| {
            let desc = BufferDesc {
                byte_width: (count * 4) as u32,
                usage: USAGE_DEFAULT,
                bind_flags: bind,
                ..Default::default()
            };
            device.buffer(&desc, None)
        };
        let typed = |format, count: usize| UnorderedViewDesc {
            format,
            view_dimension: UAV_DIMENSION_BUFFER,
            union: [0, count as u32, 0],
        };
        let bins = buffer(BINS, BIND_UNORDERED_ACCESS)?;
        let state = buffer(MAX_METERS, BIND_UNORDERED_ACCESS | BIND_SHADER_RESOURCE)?;
        let state_desc = ShaderViewDesc {
            format: FORMAT_R32_FLOAT,
            view_dimension: SRV_DIMENSION_BUFFER,
            union: [0, MAX_METERS as u32, 0, 0],
        };
        Ok(GpuTone {
            ps_tone: device.pixel_shader(bytecode("ps_tone"))?,
            cs_meter: device.compute_shader(bytecode("cs_meter"))?,
            cs_adapt: device.compute_shader(bytecode("cs_adapt"))?,
            constants: constant_buffer(device, std::mem::size_of::<ToneConstants>())?,
            lens: constant_buffer(device, std::mem::size_of::<LensConstants>())?,
            bins: device.unordered_view(&bins.0, &typed(FORMAT_R32_UINT, BINS))?,
            state: device.unordered_view(&state.0, &typed(FORMAT_R32_FLOAT, MAX_METERS))?,
            state_view: device.shader_view(&state.0, Some(&state_desc))?,
            last: [None; MAX_METERS],
            grades: Vec::new(),
            grade_uploads: 0,
        })
    }

    /// The view of `grade`'s table on the card, baked and uploaded only if
    /// it isn't kept already; `None` for no grade.
    fn grade_view(&mut self, device: &Device, grade: &Grade) -> Result<Option<&ShaderView>, String> {
        if grade.is_none() {
            return Ok(None);
        }
        let kept = match self.grades.iter().position(|g| g.0 == *grade) {
            Some(i) => self.grades.remove(i),
            None => {
                let lut = Lut::bake(grade);
                let data: Vec<u8> =
                    lut.nodes.iter().flat_map(|n| [n[0], n[1], n[2], 0.0]).flat_map(f32::to_ne_bytes).collect();
                let desc = BufferDesc {
                    byte_width: data.len() as u32,
                    usage: USAGE_IMMUTABLE,
                    bind_flags: BIND_SHADER_RESOURCE,
                    ..Default::default()
                };
                let buffer = device.buffer(&desc, Some(&data))?;
                let view_desc = ShaderViewDesc {
                    format: FORMAT_R32G32B32A32_FLOAT,
                    view_dimension: SRV_DIMENSION_BUFFER,
                    union: [0, lut.nodes.len() as u32, 0, 0],
                };
                let view = device.shader_view(&buffer.0, Some(&view_desc))?;
                self.grade_uploads += 1;
                (*grade, buffer, view)
            }
        };
        self.grades.push(kept);
        if self.grades.len() > grade::KEEP {
            self.grades.remove(0);
        }
        Ok(self.grades.last().map(|g| &g.2))
    }

    /// Fills the Tone constants for view `pane` at `time` and, with auto
    /// exposure on, meters `light` inside the view (its size and corner are
    /// in the frame constants, `frame`) and adapts its ev. Then binds what
    /// `ps_tone` reads but the glow (`glow`: its size, if bloom is drawn),
    /// the grade's table among them (uploaded with `device` when new); the
    /// caller draws the screen-sized triangle with it.
    pub fn prepare(
        &mut self,
        device: &Device,
        ctx: &Context,
        (frame, light): (&Buffer, &ShaderView),
        (film, lens, pane, time): (&Film, Option<&lens::View>, usize, f32),
        (width, height): (u32, u32),
        glow: Option<(u32, u32)>,
    ) -> Result<&PixelShader, String> {
        // Panes past MAX_METERS come with auto exposure off (`meter::film_of`)
        // and leave every slot as it is.
        let slot = pane.min(MAX_METERS - 1);
        let last = self.last[slot].map(|step| Meter { ev: 0.0, step });
        let steps = meter::steps_since(last, time).unwrap_or(SNAP);
        if let Some(last) = self.last.get_mut(pane) {
            *last = film.auto.on.then(|| meter::step_of(time));
        }
        ctx.write_buffer(&self.constants, bytes_of(&ToneConstants::new(film, slot, steps, glow)))?;
        ctx.write_buffer(&self.lens, bytes_of(&LensConstants::new(lens)))?;
        ctx.ps_constant_buffers(LENS_SLOT, &[&self.lens]);
        let grade = self.grade_view(device, &film.grade)?;
        ctx.ps_shader_views(GRADE_SLOT, &[grade]);
        if film.auto.on {
            ctx.clear_unordered(&self.bins, 0);
            ctx.cs_constant_buffers(0, &[frame]);
            ctx.cs_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
            ctx.cs_shader_views(1, &[Some(light)]);
            ctx.cs_unordered_views(0, &[Some(&self.bins), Some(&self.state)]);
            ctx.cs_shader(Some(&self.cs_meter));
            ctx.dispatch(width.div_ceil(16), height.div_ceil(16), 1);
            ctx.cs_shader(Some(&self.cs_adapt));
            ctx.dispatch(1, 1, 1);
            ctx.cs_unordered_views(0, &[None, None]);
            ctx.cs_shader_views(1, &[None]);
            ctx.cs_shader(None);
        }
        ctx.ps_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
        ctx.ps_shader_views(STATE_SLOT, &[Some(&self.state_view)]);
        Ok(&self.ps_tone)
    }

    /// Forgets the views from `panes` on (the frame's list got shorter), so a
    /// pane that comes back snaps, as on the CPU.
    pub fn keep(&mut self, panes: usize) {
        for last in self.last.iter_mut().skip(panes) {
            *last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::film::Auto;

    #[test]
    fn the_constants_match_the_hlsl_layout() {
        // 3 float4 rows, 4 uints, 4 floats, log_target, the meter's window,
        // bloom, the meter's shift, then the glow's size and 2 floats of padding.
        assert_eq!(std::mem::size_of::<ToneConstants>(), 112);
        let film = Film { exposure: 1.5, auto: Auto { on: true, ..Auto::default() }, bloom: 0.04, ..Film::default() };
        let c = ToneConstants::new(&film, 3, SNAP, Some((640, 360)));
        // 1.5 stops: two stored with the light (pre-exposure), half a stop down
        // here; the meter's bins move the light back to window 0.
        assert_eq!((c.window, c.shift), (0, -2));
        assert_eq!(c.rows[0], [0.5f32.sqrt(), 0.0, 0.0, 0.0]);
        assert_eq!((c.auto_on, c.slot, c.steps), (1, 3, SNAP));
        assert_eq!((c.bloom, c.glow_size), (0.04, [640, 360]));
        let plain = ToneConstants::new(&Film { bloom: 0.04, ..Film::default() }, 0, 0, None);
        assert_eq!(plain.rows[2], [0.0, 0.0, 1.0, 0.0], "no matrix: the identity");
        assert_eq!(plain.bloom, 0.0, "no glow drawn: none mixed in");
    }
}
