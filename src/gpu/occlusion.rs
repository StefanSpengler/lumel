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
//! The frame's steps: `gpu12::occlusion`; the choices: `occlusion/plan.rs`.
//! The design and the numbers behind it: `brainstorms/occlusion.md`.

pub(crate) mod plan;

/// Panes with occlusion of their own (bits 16-23 of the culling's bits).
pub const MAX_PANES: usize = 8;
/// The read-back ring: counts are read this many frames minus one after they were made.
pub const RING: usize = 3;
/// While off, a pane's counts are taken every this many frames.
pub const PROBE: u64 = 8;
/// Where the culling passes read the pyramid (t25, the tone map's exposure, never bound with it).
pub const PYRAMID_SLOT: u32 = 25;
/// Where cs_occl_hiz writes it (u0).
pub const LEVELS_SLOT: u32 = 0;
/// The `OcclStep` constants (b9).
pub const STEP_SLOT: u32 = 9;
/// The scene's depth as cs_occl_hiz reads it (t26, the particles' `scene_depth`).
pub const DEPTH_SLOT: u32 = 26;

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

/// What `D3d12Renderer::occlusion_counts` reads back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OcclusionCounts {
    /// Objects the last scene pass drew from its groups.
    pub drawn: u32,
    /// Objects in view the last count found showing.
    pub shown: u32,
    /// Objects in view it found hidden.
    pub hidden: u32,
    /// On for the coming frames.
    pub on: bool,
    /// Objects in groups (everything but see-through ones).
    pub total: u32,
}
