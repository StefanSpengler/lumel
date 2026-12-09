//! Occlusion culling on the card: objects wholly hidden behind others in a
//! pane's view are not drawn. It joins culling on the card (`culling.rs`:
//! big worlds, a lit view) while the scene asks for it (`occlusion-culling`,
//! `Environment::occlusion_culling`), and only ever skips work: the picture
//! is the same, to the pixel, on or off.
//!
//! # A pane's frame while it pays (two phases)
//!
//! 1. The culling passes list, besides the sun's zones, the early list: the
//!    objects in view that showed last time (pass [`super::culling::EARLY`]).
//! 2. After the sun's zones, the early list's depth alone, then its depth
//!    pyramid (`cs_occl_hiz`: each level the farthest depth of 2 x 2 below,
//!    five levels a dispatch).
//! 3. The culling passes again for the scene alone: an object in view is
//!    left out when the box round its sphere is wholly behind the pyramid
//!    (`occl_shows`); what shows is the next frame's early list. The scene
//!    pass then draws the rest as always, in the same order, so the same
//!    objects win equal depths.
//!
//! Why it is exact: the pyramid holds depths of objects drawn this frame,
//! so an object behind them over every pixel it could cover is behind
//! something at each of its pixels and never shows. An object that comes
//! into view, or out from behind something that moved, is not in the early
//! list but is tested in step 3 against this frame's early depth, so it is
//! drawn the frame it shows: nothing pops. The sun's zones, spot tiles and
//! see-through objects are never occlusion culled: a hidden caster's shadow
//! can still show.
//!
//! # When it runs
//!
//! Step 3 counts what is in view and what the pyramid hides (the totals of
//! passes 0 and 5). The counts come back to the CPU [`RING`] - 1 frames
//! later (always that many, so the same frames make the same choices; a
//! frame that old is finished, so reading it never waits), and a pane turns
//! occlusion on once a quarter of what is in view is hidden, off below an
//! eighth. Off, nothing of it runs, but every [`PROBE`]th frame step 3 runs
//! once after the scene's opaque objects against the frame's whole depth,
//! counting and keeping what showed for when it turns on.
//!
//! State per pane (up to [`MAX_PANES`]): what each object showed is bit 16 +
//! pane of the culling's bits (u4); the pyramid (built at u0, read at t25) is one buffer of floats,
//! level by level, made again when the targets change size.
//!
//! The frame's steps: `occlusion/frame.rs`. The design and the numbers
//! behind it: `brainstorms/occlusion.md`.

mod frame;

pub use frame::OcclusionCounts;

use crate::sys::d3d11::*;

/// Panes with occlusion of their own (bits 16-23 of the culling's bits).
pub const MAX_PANES: usize = 8;
/// The read-back ring: counts are read this many frames minus one after they were made.
pub const RING: usize = 3;
/// While off, a pane's counts are taken every this many frames.
pub const PROBE: u64 = 8;
/// Where the culling passes read the pyramid (t25, the tone map's exposure, never bound with it).
pub const PYRAMID_SLOT: u32 = 25;
/// Where cs_occl_hiz writes it (u0).
const LEVELS_SLOT: u32 = 0;
/// The `OcclStep` constants (b9).
const STEP_SLOT: u32 = 9;
/// The scene's depth as cs_occl_hiz reads it (t26, the particles' `scene_depth`).
const DEPTH_SLOT: u32 = 26;
/// A cs_occl_hiz group's side in texels of its first level (`OCCL_TILE`),
/// and the levels it makes from them (`OCCL_TILE_LEVELS`: 16, 8, 4, 2, 1).
const TILE: u32 = 16;
const TILE_LEVELS: u32 = 5;

/// The `OcclStep` constants in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Step {
    level: u32,
    count: u32,
    pad: [u32; 2],
    level0: [u32; 2],
    targets: [u32; 2],
}

/// Which run of the culling passes the pane is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Before the sun's zones: the zones and the early list.
    Early,
    /// After a pyramid: the scene alone, less what it hides.
    Late,
    /// Off this frame but counting: the first run as without occlusion,
    /// then a late one after the frame's depth.
    Probe,
}

/// What the culling passes need of the pane (the `occl_*` constants).
#[derive(Clone, Copy, Debug)]
pub struct Pane {
    pub index: u32,
    pub stage: Stage,
    pub view_proj: [f32; 16],
    /// Left, top, width, height in pixels.
    pub area: [f32; 4],
    /// The pyramid's level 0 width and height, its levels, the pane.
    pub size: [u32; 4],
}

/// The depth pyramid for one size of targets.
struct Pyramid {
    targets: (u32, u32),
    level0: (u32, u32),
    levels: u32,
    write: UnorderedView,
    read: ShaderView,
    _buffer: Buffer,
}

/// Level 0's size (the targets' half, rounded up), the levels down to 1 x 1
/// and the texels of all of them.
fn shape((w, h): (u32, u32)) -> ((u32, u32), u32, usize) {
    let level0 = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
    let (mut size, mut levels, mut texels) = (level0, 1, 0);
    loop {
        texels += size.0 as usize * size.1 as usize;
        if size == (1, 1) {
            return (level0, levels, texels);
        }
        size = (size.0.div_ceil(2), size.1.div_ceil(2));
        levels += 1;
    }
}

impl Pyramid {
    fn new(device: &Device, targets: (u32, u32)) -> Result<Self, String> {
        let (level0, levels, texels) = shape(targets);
        let desc = BufferDesc {
            byte_width: (texels * 4) as u32,
            usage: USAGE_DEFAULT,
            bind_flags: BIND_UNORDERED_ACCESS | BIND_SHADER_RESOURCE,
            ..Default::default()
        };
        let buffer = device.buffer(&desc, None)?;
        let d = UnorderedViewDesc {
            format: FORMAT_R32_FLOAT,
            view_dimension: UAV_DIMENSION_BUFFER,
            union: [0, texels as u32, 0],
        };
        let write = device.unordered_view(&buffer.0, &d)?;
        let s = ShaderViewDesc {
            format: FORMAT_R32_FLOAT,
            view_dimension: SRV_DIMENSION_BUFFER,
            union: [0, texels as u32, 0, 0],
        };
        let read = device.shader_view(&buffer.0, Some(&s))?;
        Ok(Pyramid { targets, level0, levels, write, read, _buffer: buffer })
    }
}

/// One frame's counts on their way back: (shown, hidden) per pane.
struct Slot {
    buffer: Buffer,
    frame: u64,
    counted: [bool; MAX_PANES],
}

/// Occlusion's buffers, shaders and choices, made the first time a pane asks for it.
#[derive(Default)]
pub struct Occlusion {
    /// The pane being drawn, while it culls with occlusion or probes.
    pub pane: Option<Pane>,
    pyramid: Option<Pyramid>,
    hiz: Option<ComputeShader>,
    step: Option<Buffer>,
    vs_depth: Option<VertexShader>,
    ring: Vec<Slot>,
    /// Frames begun ([`Occlusion::begin`]).
    frame: u64,
    /// Each pane on or off.
    on: [bool; MAX_PANES],
}

impl Occlusion {
    /// The pyramid's view, for the culling passes to bind at [`PYRAMID_SLOT`].
    pub fn pyramid(&self) -> Option<&ShaderView> {
        self.pyramid.as_ref().map(|p| &p.read)
    }

    /// Makes what is missing; the pyramid again for targets of another size
    /// (the old one goes first).
    fn ready(&mut self, device: &Device, targets: (u32, u32)) -> Result<(), String> {
        if !matches!(&self.pyramid, Some(p) if p.targets == targets) {
            self.pyramid = None;
            self.pyramid = Some(Pyramid::new(device, targets)?);
        }
        if self.hiz.is_none() {
            let code = super::pipeline::bytecode;
            self.hiz = Some(device.compute_shader(code("cs_occl_hiz"))?);
            self.step = Some(super::pipeline::constant_buffer(device, std::mem::size_of::<Step>())?);
            self.vs_depth = Some(device.vertex_shader(code("vs_depth"))?);
            let desc = BufferDesc {
                byte_width: (MAX_PANES * 8) as u32,
                usage: USAGE_STAGING,
                cpu_access_flags: CPU_ACCESS_READ,
                ..Default::default()
            };
            for _ in 0..RING {
                self.ring.push(Slot { buffer: device.buffer(&desc, None)?, frame: 0, counted: [false; MAX_PANES] });
            }
        }
        Ok(())
    }

    /// A new frame: reads the counts made [`RING`] - 1 frames ago and turns
    /// each pane that counted on or off by them.
    fn begin(&mut self, ctx: &Context) -> Result<(), String> {
        self.frame += 1;
        let made = self.frame.checked_sub(RING as u64 - 1);
        if let Some(slot) = made.and_then(|f| self.ring.get(f as usize % RING).filter(|s| s.frame == f)) {
            if slot.counted.contains(&true) {
                let counts = read(ctx, &slot.buffer)?;
                for p in (0..MAX_PANES).filter(|&p| slot.counted[p]) {
                    let (shown, hidden) = counts[p];
                    let total = shown as u64 + hidden as u64;
                    // On from a quarter hidden, off below an eighth.
                    let share = if self.on[p] { 8 } else { 4 };
                    self.on[p] = hidden > 0 && hidden as u64 * share >= total;
                }
            }
        }
        let frame = self.frame;
        if let Some(slot) = self.ring.get_mut(frame as usize % RING) {
            (slot.frame, slot.counted) = (frame, [false; MAX_PANES]);
        }
        Ok(())
    }

    /// Copies a late run's counts (`sums`: the culling's block sums, `at`:
    /// the byte offsets of pass 0's and the early pass's totals) for pane `pane`.
    pub fn keep(&mut self, ctx: &Context, sums: &Buffer, at: [u32; 2], pane: u32) {
        let frame = self.frame;
        let Some(slot) = self.ring.get_mut(frame as usize % RING).filter(|s| s.frame == frame) else { return };
        ctx.copy_bytes(&slot.buffer.0, pane * 8, &sums.0, at[0], 4);
        ctx.copy_bytes(&slot.buffer.0, pane * 8 + 4, &sums.0, at[1], 4);
        slot.counted[pane as usize] = true;
    }

    /// Builds the pyramid of `depth` (the targets' depth, not bound as a target), level by level.
    fn build(&self, ctx: &Context, depth: &ShaderView) -> Result<(), String> {
        let (Some(p), Some(hiz), Some(step)) = (&self.pyramid, &self.hiz, &self.step) else { return Ok(()) };
        ctx.cs_shader(Some(hiz));
        ctx.cs_shader_views(DEPTH_SLOT, &[Some(depth)]);
        ctx.cs_unordered_views(LEVELS_SLOT, &[Some(&p.write)]);
        ctx.cs_constant_buffers(STEP_SLOT, &[step]);
        // Up to TILE_LEVELS levels a dispatch, each group a TILE x TILE tile of its first.
        let (mut size, mut level) = (p.level0, 0);
        while level < p.levels {
            let count = TILE_LEVELS.min(p.levels - level);
            let s = Step {
                level,
                count,
                pad: [0; 2],
                level0: [p.level0.0, p.level0.1],
                targets: [p.targets.0, p.targets.1],
            };
            ctx.write_buffer(step, super::constants::bytes_of(&s))?;
            ctx.dispatch(size.0.div_ceil(TILE), size.1.div_ceil(TILE), 1);
            for _ in 0..count {
                size = (size.0.div_ceil(2), size.1.div_ceil(2));
            }
            level += count;
        }
        ctx.cs_unordered_views(LEVELS_SLOT, &[None]);
        ctx.cs_shader_views(DEPTH_SLOT, &[None]);
        ctx.cs_shader(None);
        Ok(())
    }
}

/// The (shown, hidden) counts of every pane in a read-back slot. Waits for the card.
fn read(ctx: &Context, buffer: &Buffer) -> Result<[(u32, u32); MAX_PANES], String> {
    let mapped = ctx.map(&buffer.0, MAP_READ)?;
    // SAFETY: the buffer holds MAX_PANES pairs of numbers and stays mapped until `unmap` below.
    let n = unsafe { std::slice::from_raw_parts(mapped.data.cast::<u32>(), MAX_PANES * 2) };
    let counts = std::array::from_fn(|p| (n[p * 2], n[p * 2 + 1]));
    ctx.unmap(&buffer.0);
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pyramid_halves_down_to_one_texel() {
        let ((w, h), levels, _) = shape((1920, 1080));
        assert_eq!((w, h, levels), (960, 540, 11));
        // 2 x 1, then 1 x 1.
        assert_eq!(shape((4, 2)), ((2, 1), 2, 3));
        assert_eq!(shape((1, 1)), ((1, 1), 1, 1));
        // Odd sizes round up, so each texel covers all the pixels below it.
        assert_eq!(shape((5, 3)).0, (3, 2));
    }

    #[test]
    fn the_step_matches_the_shaders_cbuffer() {
        assert_eq!(std::mem::size_of::<Step>(), 32);
        const { assert!(MAX_PANES <= 8, "bits 16-23 of cull_bits") };
        const { assert!(RING >= 2 && PROBE >= 1) };
    }
}
