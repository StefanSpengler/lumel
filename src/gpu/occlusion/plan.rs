//! Occlusion's choices, the same on every card renderer (Direct3D 11 here,
//! Direct3D 12 in `gpu12::occlusion`): which stage each pane runs at, when
//! a pane turns on or off by its counts read back [`RING`] - 1 frames later,
//! which read-back slot a frame's counts go to, and the pyramid's shape and
//! `OcclStep` constants. Plain CPU code: a renderer owns the buffers and
//! hands this the counts it read.

use super::{Pane, Stage, MAX_PANES, PROBE, RING};

/// Each pane's (shown, hidden) counts in one read-back slot.
pub type Counts = [(u32, u32); MAX_PANES];

/// A cs_occl_hiz group's side in texels of its first level (`OCCL_TILE`),
/// and the levels it makes from them (`OCCL_TILE_LEVELS`: 16, 8, 4, 2, 1).
pub const TILE: u32 = 16;
pub const TILE_LEVELS: u32 = 5;

/// The `OcclStep` constants in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Step {
    pub level: u32,
    pub count: u32,
    pub pad: [u32; 2],
    pub level0: [u32; 2],
    pub targets: [u32; 2],
}

/// Level 0's size (the targets' half, rounded up), the levels down to 1 x 1
/// and the texels of all of them.
pub fn shape((w, h): (u32, u32)) -> ((u32, u32), u32, usize) {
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

/// Each dispatch building the pyramid of `targets`: its `OcclStep` constants and its
/// groups (x, y). Made as it goes: a frame that builds the pyramid allocates nothing.
pub fn steps(targets: (u32, u32)) -> impl Iterator<Item = (Step, (u32, u32))> {
    let (level0, levels, _) = shape(targets);
    let (mut size, mut level) = (level0, 0);
    std::iter::from_fn(move || {
        if level >= levels {
            return None;
        }
        let count = TILE_LEVELS.min(levels - level);
        let s = Step { level, count, pad: [0; 2], level0: [level0.0, level0.1], targets: [targets.0, targets.1] };
        let groups = (size.0.div_ceil(TILE), size.1.div_ceil(TILE));
        for _ in 0..count {
            size = (size.0.div_ceil(2), size.1.div_ceil(2));
        }
        level += count;
        Some((s, groups))
    })
}

/// What occlusion decided and keeps between frames.
#[derive(Default)]
pub struct Plan {
    /// The pane being drawn, while it culls with occlusion or probes.
    pub pane: Option<Pane>,
    /// Frames begun ([`Plan::begin`]).
    pub frame: u64,
    /// Each pane on or off.
    pub on: [bool; MAX_PANES],
    /// Each read-back slot's frame and the panes that counted in it.
    slots: [(u64, [bool; MAX_PANES]); RING],
}

impl Plan {
    /// A new frame: the counts made [`RING`] - 1 frames ago (`read` gives a
    /// slot's) turn each pane that counted on or off.
    pub fn begin(&mut self, read: impl FnOnce(usize) -> Result<Counts, String>) -> Result<(), String> {
        self.frame += 1;
        let made = self.frame.checked_sub(RING as u64 - 1);
        let due = made.map(|f| (f as usize % RING, f)).filter(|&(s, f)| self.slots[s].0 == f);
        if let Some((s, _)) = due.filter(|&(s, _)| self.slots[s].1.contains(&true)) {
            let counts = read(s)?;
            for p in (0..MAX_PANES).filter(|&p| self.slots[s].1[p]) {
                let (shown, hidden) = counts[p];
                let total = shown as u64 + hidden as u64;
                // On from a quarter hidden, off below an eighth.
                let share = if self.on[p] { 8 } else { 4 };
                self.on[p] = hidden > 0 && hidden as u64 * share >= total;
            }
        }
        self.slots[self.frame as usize % RING] = (self.frame, [false; MAX_PANES]);
        Ok(())
    }

    /// The stage pane `index` runs at this frame: none while off, except on probe frames.
    pub fn stage(&self, index: usize) -> Option<Stage> {
        match (self.on[index], self.frame % PROBE == 1) {
            (true, _) => Some(Stage::Early),
            (false, true) => Some(Stage::Probe),
            (false, false) => None,
        }
    }

    /// The pane as the culling passes see it, at `stage`: its view, area (x, y, width,
    /// height in pixels) and the pyramid of targets of `targets`' size.
    pub fn pane(
        index: usize,
        stage: Stage,
        view_proj: &crate::math::Mat4,
        area: [u32; 4],
        targets: (u32, u32),
    ) -> Pane {
        let (level0, levels, _) = shape(targets);
        Pane {
            index: index as u32,
            stage,
            view_proj: crate::gpu::constants::flat(view_proj),
            area: area.map(|v| v as f32),
            size: [level0.0, level0.1, levels, index as u32],
        }
    }

    /// Pane `pane` counted this frame: the read-back slot its counts go to.
    pub fn keep(&mut self, pane: u32) -> Option<usize> {
        let s = self.frame as usize % RING;
        let slot = &mut self.slots[s];
        (slot.0 == self.frame).then(|| {
            slot.1[pane as usize] = true;
            s
        })
    }

    /// The read-back slot with pane `pane`'s newest counts, if any is still kept.
    pub fn newest(&self, pane: usize) -> Option<usize> {
        (0..RING as u64)
            .filter_map(|back| self.frame.checked_sub(back))
            .map(|f| (f as usize % RING, f))
            .find(|&(s, f)| self.slots[s].0 == f && self.slots[s].1[pane])
            .map(|(s, _)| s)
    }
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
        // 11 levels: five, five, one, each dispatch a group per 16 x 16 of its first.
        let firsts: Vec<_> = steps((1920, 1080)).map(|(s, g)| (s.level, s.count, g)).collect();
        assert_eq!(firsts, [(0, 5, (60, 34)), (5, 5, (2, 2)), (10, 1, (1, 1))]);
    }

    #[test]
    fn a_pane_turns_on_from_a_quarter_hidden_and_off_below_an_eighth() {
        let mut plan = Plan::default();
        let mut slots = [[(0, 0); MAX_PANES]; RING];
        let mut on = Vec::new();
        for hidden in [30, 30, 30, 20, 10, 10, 10] {
            plan.begin(|s| Ok(slots[s])).unwrap();
            on.push(plan.on[0]);
            let s = plan.keep(0).expect("this frame's slot");
            slots[s][0] = (100 - hidden, hidden);
        }
        // A frame's counts decide RING - 1 frames later.
        assert_eq!(on, [false, false, true, true, true, true, false]);
        // Off: a probe every PROBE frames (the first frame is one), nothing between.
        assert_eq!((plan.frame, plan.stage(0)), (7, None));
        assert_eq!(Plan { frame: PROBE + 1, ..Plan::default() }.stage(0), Some(Stage::Probe));
        assert_eq!(plan.newest(0), plan.keep(0));
    }

    #[test]
    fn the_step_matches_the_shaders_cbuffer() {
        assert_eq!(std::mem::size_of::<Step>(), 32);
        const { assert!(MAX_PANES <= 8, "bits 16-23 of cull_bits") };
        const { assert!(RING >= 2 && PROBE >= 1) };
    }
}
