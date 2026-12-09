//! Bounce light (diffuse global illumination): sunlight, lamp light and
//! glow that hit a surface light the surfaces around it, so shade is lit
//! by the ground and walls and takes their color (green grass tints a
//! wall's foot), and corners, eaves and insides darken where the sky
//! can't reach. On with `bounce-light on` (`scene::Bounce`: the
//! `bounce-light-*` scene properties); off, nothing here runs.
//!
//! # Design (2026-12-09, `brainstorms/visuals-round.md` lane B1)
//!
//! A probe volume: a grid of probes over the scene (`volume.rs`), each
//! holding the light arriving from every side and how far it sees each
//! way, updated by tracing rays from it. A surface reads the 8 probes
//! around it in the lit shading, where the sky light was
//! (`shading::shade4`, `shaders.hlsl`'s `bounce_fill`): it replaces the
//! plain sky light inside the volume, so ambient occlusion and any other
//! darkening of indirect light keep one place to multiply (`s.occlusion`
//! there). Chosen over screen-space bounce (misses what is off screen,
//! wrong at large scale) and over temporally accumulated rays per pixel
//! (needs history and a denoiser, so one frame no longer stands alone).
//! Same input, same pixels: the rays are a fixed set, probes update in
//! index order from where the last frame stopped, nothing reads the clock.
//!
//! Who traces: on Direct3D 12 with hardware ray tracing the card does
//! (`gpu12/bounce_rays.hlsl`, through the scene's acceleration
//! structures); everywhere else the processor does (`trace.rs` through the
//! scene's own triangles, `world.rs`, `tree.rs`, on every thread), the CPU
//! renderer's reference and the fallback for cards without ray tracing
//! (Direct3D 11 uploads its numbers: `gpu/bounce.rs`). Both follow the
//! same [`Plan`] and the same steps, so they draw the same light.
//!
//! # Updates
//!
//! The first frame (and any frame after the volume's place, size, spacing
//! or rays changed, or another scene came) updates every probe,
//! `bounce-light-count` times over: each pass lights the rays' ends with
//! the pass before, so light bounces that many times. Each frame after
//! updates the next `bounce-light-update` probes in order (0: none, a
//! bake), in that frame's light; with `bounce-light-count` above 1 their rays' ends read
//! the volume as it was before the frame, so light keeps bouncing.

pub(crate) mod atlas;
mod trace;
mod tree;
pub(crate) mod volume;
mod world;

pub use trace::directions;
pub use volume::{Layout, Volume};
pub use world::{albedo, takes_part};

use crate::math::Vec3;
use crate::render::ambient::SkyLight;
use crate::render::lights;
use crate::scene::{Bounce, Scene};

/// Probes traced per task at most (enough work to share between threads).
const PER_TASK: usize = 8;

/// Rays the processor traces in a frame after the first, at most: `bounce-light-update`
/// probes, cut to this many rays' worth (16 probes at 128 rays: about a millisecond on
/// 8 threads of a 2020 desktop), so a frame stays in its budget where the card can't
/// trace. The cut is the same on every renderer that traces on the processor.
pub const PROCESSOR_RAYS: usize = 2048;

/// What a frame's update traces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Plan {
    #[default]
    Nothing,
    /// Every probe, `passes` times over (light bounces that many times).
    Full { passes: u32 },
    /// `count` probes from `first` on, wrapping round; their rays' ends read
    /// the volume as it was (`bounce_again`) or the plain sky light.
    Slice { first: usize, count: usize, bounce_again: bool },
}

/// The volume and what it is updated from, kept between frames.
#[derive(Default)]
pub struct Probes {
    world: world::World,
    volume: Option<Volume>,
    /// The settings and scene the volume was laid out for.
    key: Option<(Bounce, u64)>,
    /// The next probe to update.
    cursor: usize,
    dirs: Vec<Vec3>,
    /// Counts up whenever the volume's numbers change (cards upload then).
    pub revision: u64,
    /// The probes the latest revision changed (a card one revision behind uploads only these).
    pub dirty: Vec<std::ops::Range<usize>>,
    /// Probes traced so far (tests hold the update rules to it).
    pub traced: usize,
}

/// The lamps of `scene` at `time`, each marked as casting shadows (`shadow`
/// `Some`) when its light does: bounce light's rays test those for
/// shadow, as the lamp's own light is shadowed.
pub fn placed_lamps(scene: &Scene, time: f32) -> Vec<lights::Lamp> {
    let mut lamps = Vec::new();
    lights::place(scene, time, &mut lamps);
    for l in &mut lamps {
        l.shadow = scene.lights[l.index as usize].shadows.then_some(0);
    }
    lamps
}

/// The box around every object that takes part (`takes_part`), at `time`.
fn bounds(scene: &Scene, time: f32) -> Option<(Vec3, Vec3)> {
    let mut b: Option<(Vec3, Vec3)> = None;
    for (i, o) in scene.objects.iter().enumerate().filter(|(_, o)| takes_part(o)) {
        if let Some(a) = scene.placed_bounds(i, &o.model_matrix(time)) {
            b = Some(b.map_or((a.min, a.max), |(lo, hi)| (lo.min(a.min), hi.max(a.max))));
        }
    }
    b
}

impl Probes {
    /// The volume to draw with, while bounce light is on (its numbers are the processor's when it traces).
    pub fn volume(&self) -> Option<&Volume> {
        self.volume.as_ref()
    }

    /// The probes a copy holding revision `held` must take to be up to
    /// date: the latest change when it is one revision behind, else all.
    pub fn to_send(&self, held: Option<u64>) -> Vec<std::ops::Range<usize>> {
        match held {
            Some(r) if r == self.revision => Vec::new(),
            Some(r) if r + 1 == self.revision => self.dirty.clone(),
            _ => self.volume.iter().map(|v| 0..v.layout.count()).collect(),
        }
    }

    /// Drops the volume: the next plan lays it out again and updates every probe.
    pub fn restart(&mut self) {
        *self = Probes { revision: self.revision + 1, traced: self.traced, ..Probes::default() };
    }

    /// The rays every probe sends (fixed directions, `bounce-light-rays` of them).
    pub fn directions(&self) -> &[Vec3] {
        &self.dirs
    }

    /// Works out what this frame updates of `scene` at `time` and moves on
    /// to the next slice; the volume's layout follows the settings. A new
    /// volume starts with every probe dark. For the card: the slice is
    /// `bounce-light-update` probes.
    pub fn plan(&mut self, scene: &Scene, time: f32) -> Plan {
        self.plan_within(scene, time, usize::MAX)
    }

    /// [`Probes::plan`] with a slice of at most `most` probes.
    fn plan_within(&mut self, scene: &Scene, time: f32, most: usize) -> Plan {
        let b = scene.env.bounce;
        if !b.active() {
            if self.volume.is_some() || self.key.is_some() {
                self.restart();
            }
            return Plan::Nothing;
        }
        let around = if b.size == Vec3::ZERO { bounds(scene, time) } else { None };
        let Some(layout) = Layout::of(&b, around) else {
            self.volume = None;
            self.key = None;
            return Plan::Nothing;
        };
        if self.dirs.len() != b.rays as usize {
            self.dirs = directions(b.rays.max(1) as usize);
        }
        // What the layout and the rays depend on: a change starts the volume again.
        let shape = Bounce { intensity: 0.0, update: 0, bounces: 0, ..b };
        let key = (shape, scene.meshes_id());
        let count = layout.count();
        if self.key != Some(key) || self.volume.as_ref().map_or(true, |v| v.layout != layout) {
            self.key = Some(key);
            self.cursor = 0;
            self.volume = Some(Volume::dark(layout));
            self.revision += 1;
            self.dirty = std::iter::once(0..count).collect();
            return Plan::Full { passes: b.bounces.max(1) };
        }
        let n = (b.update as usize).min(count).min(most);
        if n == 0 {
            return Plan::Nothing;
        }
        let first = self.cursor;
        self.dirty = match first + n > count {
            true => vec![first..count, 0..first + n - count],
            false => std::iter::once(first..first + n).collect(),
        };
        self.cursor = (first + n) % count;
        self.revision += 1;
        Plan::Slice { first, count: n, bounce_again: b.bounces > 1 }
    }

    /// Plans this frame and traces it on the processor: `scene` at `time`,
    /// lit by `sky` (already up to date), on `threads` threads; a slice is
    /// at most [`PROCESSOR_RAYS`] rays' worth of probes.
    pub fn update(&mut self, scene: &Scene, sky: &SkyLight, time: f32, threads: usize) {
        let most = (PROCESSOR_RAYS / scene.env.bounce.rays.max(1) as usize).max(1);
        let plan = self.plan_within(scene, time, most);
        if plan == Plan::Nothing {
            return;
        }
        let threads = threads.max(1);
        self.world.update(scene, time, threads);
        let lamps = placed_lamps(scene, time);
        let layout = self.volume.as_ref().expect("a plan with work has a volume").layout;
        let count = layout.count();
        match plan {
            Plan::Full { passes } => {
                let all: Vec<usize> = (0..count).collect();
                for pass in 0..passes {
                    let before = self.volume.as_ref().filter(|_| pass > 0);
                    let light = trace::Light { env: &scene.env, sky, lamps: &lamps, before, dirs: &self.dirs };
                    let (light_out, depth) = traced(&self.world, &light, &layout, &all, threads);
                    self.volume = Some(Volume::new(layout, light_out, depth));
                    self.traced += count;
                }
            }
            Plan::Slice { first, count: n, bounce_again } => {
                let picked: Vec<usize> = (0..n).map(|k| (first + k) % count).collect();
                let before = self.volume.as_ref().filter(|_| bounce_again);
                let light = trace::Light { env: &scene.env, sky, lamps: &lamps, before, dirs: &self.dirs };
                let (light_out, depth) = traced(&self.world, &light, &layout, &picked, threads);
                self.traced += n;
                let volume = self.volume.as_mut().expect("checked above");
                for (k, &i) in picked.iter().enumerate() {
                    volume.set(i, light_out[k], depth[k]);
                }
            }
            Plan::Nothing => {}
        }
    }
}

/// What one update traced: each probe's harmonics and distance map.
type Traced = (Vec<[f32; volume::FLOATS]>, Vec<[[f32; 2]; volume::OCT * volume::OCT]>);

/// Probes `picked` of `layout` traced in `light`, on `threads` threads, in order.
fn traced(world: &world::World, light: &trace::Light, layout: &Layout, picked: &[usize], threads: usize) -> Traced {
    // A small slice still spreads over every thread (16 probes: one each), a big one in runs of PER_TASK.
    let per = picked.len().div_ceil(threads.max(1)).clamp(1, PER_TASK);
    let runs: Vec<&[usize]> = picked.chunks(per).collect();
    let done = crate::render::parallel::run_each(runs, threads, |run| {
        run.iter().map(|&i| trace::probe(world, light, layout, i)).collect::<Vec<_>>()
    });
    done.into_iter().flatten().unzip()
}

#[cfg(test)]
mod tests;
