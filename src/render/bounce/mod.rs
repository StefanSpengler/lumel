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
//! (`gpu12/bounce.rs` uploads its numbers). Both follow the
//! same rules and the same steps, so the first frame is the same light;
//! after it the card updates `bounce-light-update` probes a frame and the
//! processor at most [`PROCESSOR_RAYS`] rays' worth, so when the light
//! changes they differ for a while and agree again once both have
//! updated every probe (`tests/gpu12_bounce.rs` holds them to it).
//!
//! # Updates
//!
//! The first frame (and any frame after another scene came, or the volume
//! was laid out again and the probes that stayed put can't be kept)
//! updates every probe, `bounce-light-count` times over: each pass lights
//! the rays' ends with the pass before, so light bounces that many times.
//! Each frame after updates the next `bounce-light-update` probes in order
//! (0: none, a bake), in that frame's light; with `bounce-light-count`
//! above 1 their rays' ends read the volume as it was before the frame, so
//! light keeps bouncing. Moving and posed meshes never start it again: the
//! rays meet them where they are, and the rolling update takes them in. An
//! auto-sized volume keeps its box while the objects stay inside it
//! (`MARGIN`); laid out again, the processor keeps the numbers of every
//! probe that stays where it was. After a jump in the light (the sun
//! turned, its light, the sky's or the lamps' changed a lot at once) the
//! slice is [`BOOST`] times bigger until every probe has been updated.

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
use crate::scene::Scene;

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

/// After a jump in the light (`LightKey::jumped`), the slice is this many
/// times `bounce-light-update` until every probe has been updated once (as
/// far as the processor's cut allows): a time-of-day jump or lamps switched
/// on reach the whole volume in a few frames, not a few seconds (DDGI's
/// light-change boost; its probes blend over frames, these are replaced).
pub const BOOST: usize = 8;

/// An auto-sized volume (`bounce-light-size 0 0 0`) is laid out over the
/// objects' box widened by this many spacings each way and snapped to the
/// spacing's grid; it is laid out again only when the box leaves it, or
/// when it could shrink by more than `2 * MARGIN` spacings on a side.
const MARGIN: f32 = 1.0;

/// One lamp as the probes see it: which light it is, where, how far it
/// reaches, its color times brightness, which way it shines.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LampKey {
    index: u32,
    at: Vec3,
    range: f32,
    color: Vec3,
    dir: Vec3,
}

/// What lights the probes, to tell a jump from the slow change of a day.
#[derive(Clone, Debug, PartialEq)]
struct LightKey {
    sun: Vec3,
    sun_color: Vec3,
    ambient: Vec3,
    lamps: Vec<LampKey>,
}

/// More than 5 degrees apart (zero vectors count as the same way).
fn turned(a: Vec3, b: Vec3) -> bool {
    let (la, lb) = (a.length(), b.length());
    la > 0.0 && lb > 0.0 && a.dot(b) < 5f32.to_radians().cos() * la * lb
}

/// A color changed by over a quarter of the brighter in any channel (light under 0.02 counts as none).
fn changed(a: Vec3, b: Vec3) -> bool {
    let far = |a: f32, b: f32| (a - b).abs() > 0.25 * a.max(b) && a.max(b) > 0.02;
    far(a.x, b.x) || far(a.y, b.y) || far(a.z, b.z)
}

impl LightKey {
    fn of(scene: &Scene, time: f32) -> LightKey {
        let env = &scene.env;
        let lamps = placed_lamps(scene, time)
            .iter()
            .map(|l| LampKey { index: l.index, at: l.at, range: l.range, color: l.color, dir: l.dir })
            .collect();
        LightKey { sun: env.sun_dir, sun_color: env.sun_color, ambient: env.ambient, lamps }
    }

    /// The sun turned more than 5 degrees, or its light or the sky's changed by over a
    /// quarter; or any lamp came or went, changed its light or reach by over a quarter,
    /// turned more than 5 degrees or moved more than a quarter of `spacing`.
    fn jumped(&self, to: &LightKey, spacing: f32) -> bool {
        let sky =
            turned(self.sun, to.sun) || changed(self.sun_color, to.sun_color) || changed(self.ambient, to.ambient);
        let lamp = |a: &LampKey, b: &LampKey| {
            a.index != b.index
                || (a.at - b.at).length() > 0.25 * spacing
                || (a.range - b.range).abs() > 0.25 * a.range.max(b.range)
                || changed(a.color, b.color)
                || turned(a.dir, b.dir)
        };
        sky || self.lamps.len() != to.lamps.len() || self.lamps.iter().zip(&to.lamps).any(|(a, b)| lamp(a, b))
    }
}

/// The volume and what it is updated from, kept between frames.
#[derive(Default)]
pub struct Probes {
    world: world::World,
    volume: Option<Volume>,
    /// The scene the volume was laid out in (its first mesh's shape revision:
    /// a scene file loaded again or another scene). Not its meshes' poses or
    /// places: those change every step of a clip or a spinner, and the
    /// rolling update takes them in.
    scene: Option<u64>,
    /// An auto-sized volume's box (`MARGIN`).
    auto: Option<(Vec3, Vec3)>,
    /// The light the last plan saw, and probes still to update at the boosted rate.
    light: Option<LightKey>,
    boost: usize,
    /// Probes updated since the light last jumped. A jump boosts only after a
    /// whole round with no jump: a lamp that flickers every frame gets one
    /// boost, then the plain rate, never `BOOST` times forever; lights that
    /// change now and then still get every boost. Counted in probes, not
    /// frames, so it holds at any frame rate.
    calm: usize,
    /// The next probe to update.
    cursor: usize,
    dirs: Vec<Vec3>,
    weights: Vec<trace::Weights>,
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
        self.plan_within(scene, time, usize::MAX, false)
    }

    /// The box an auto-sized volume is laid out over: the objects' box at
    /// `time` widened and snapped (`MARGIN`), or the one it has while that
    /// still holds the objects and isn't far too big.
    fn auto_box(&mut self, scene: &Scene, time: f32, spacing: f32) -> Option<(Vec3, Vec3)> {
        let (lo, hi) = bounds(scene, time)?;
        let s = spacing.max(0.05);
        let snap =
            |v: Vec3, f: fn(f32) -> f32, by: f32| Vec3::new(f(v.x / s + by), f(v.y / s + by), f(v.z / s + by)) * s;
        let fresh = (snap(lo, f32::floor, -MARGIN), snap(hi, f32::ceil, MARGIN));
        let keep = self.auto.filter(|&(a, b)| {
            let holds = a.x <= lo.x && a.y <= lo.y && a.z <= lo.z && b.x >= hi.x && b.y >= hi.y && b.z >= hi.z;
            let slack = 2.0 * MARGIN * s + s * 0.5;
            let (under, over) = (fresh.0 - a, b - fresh.1);
            holds && under.x.max(under.y).max(under.z).max(over.x).max(over.y).max(over.z) <= slack
        });
        self.auto = Some(keep.unwrap_or(fresh));
        self.auto
    }

    /// [`Probes::plan`] with a slice of at most `most` probes; with `carry`
    /// (the processor, which holds the numbers) a volume laid out again
    /// keeps the numbers of the probes that stay where they were.
    fn plan_within(&mut self, scene: &Scene, time: f32, most: usize, carry: bool) -> Plan {
        let b = scene.env.bounce;
        if !b.active() {
            if self.volume.is_some() || self.scene.is_some() {
                self.restart();
            }
            return Plan::Nothing;
        }
        let around = if b.size == Vec3::ZERO { self.auto_box(scene, time, b.spacing) } else { None };
        let Some(layout) = Layout::of(&b, around) else {
            self.volume = None;
            self.scene = None;
            return Plan::Nothing;
        };
        if self.dirs.len() != b.rays as usize {
            self.dirs = directions(b.rays.max(1) as usize);
        }
        let count = layout.count();
        let light = LightKey::of(scene, time);
        let spacing = layout.step.x.min(layout.step.y).min(layout.step.z);
        if self.light.as_ref().is_some_and(|l| l.jumped(&light, spacing)) {
            if self.calm >= count {
                self.boost = count;
            }
            self.calm = 0;
        }
        self.light = Some(light);
        let scene_id = scene.revisions().first().map_or(0, |r| r[0]);
        let laid_out = self.volume.as_ref().map(|v| v.layout);
        if self.scene != Some(scene_id) || laid_out != Some(layout) {
            let old = self.volume.take().filter(|_| carry && self.scene == Some(scene_id) && b.update > 0);
            let (volume, kept) = match old {
                Some(old) => Volume::carried(&old, layout),
                None => (Volume::dark(layout), 0),
            };
            self.scene = Some(scene_id);
            self.volume = Some(volume);
            self.revision += 1;
            self.dirty = std::iter::once(0..count).collect();
            self.cursor %= count;
            // Most probes kept: the rolling update traces the rest in turn. Else every probe now.
            if kept * 2 < count {
                self.cursor = 0;
                self.boost = 0;
                self.calm = count;
                return Plan::Full { passes: b.bounces.max(1) };
            }
            self.boost = count;
        }
        let boosted = if self.boost > 0 { BOOST } else { 1 };
        let n = (b.update as usize).saturating_mul(boosted).min(count).min(most);
        if n == 0 {
            return Plan::Nothing;
        }
        self.boost = self.boost.saturating_sub(n);
        self.calm = self.calm.saturating_add(n);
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
        let plan = self.plan_within(scene, time, most, true);
        if plan == Plan::Nothing {
            return;
        }
        let threads = threads.max(1);
        if self.weights.first().map(|w| w.rays) != Some(self.dirs.len()) {
            self.weights = trace::weights(&self.dirs);
        }
        self.world.update(scene, time, threads);
        let lamps = placed_lamps(scene, time);
        let lamp_tree = (lamps.len() >= 32).then(|| {
            crate::collision::Bvh::new(
                lamps
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let r = Vec3::splat(l.range * 1.00001 + 1e-5);
                        (i as u32, crate::math::Aabb::new(l.at - r, l.at + r))
                    })
                    .collect(),
            )
        });
        let layout = self.volume.as_ref().expect("a plan with work has a volume").layout;
        let count = layout.count();
        match plan {
            Plan::Full { passes } => {
                let all: Vec<usize> = (0..count).collect();
                for pass in 0..passes {
                    let before = self.volume.as_ref().filter(|_| pass > 0);
                    let light = trace::Light {
                        env: &scene.env,
                        sky,
                        lamps: &lamps,
                        lamp_tree: lamp_tree.as_ref(),
                        before,
                        dirs: &self.dirs,
                        weights: &self.weights,
                    };
                    let (light_out, depth) = traced(&self.world, &light, &layout, &all, threads);
                    self.volume = Some(Volume::new(layout, light_out, depth));
                    self.traced += count;
                }
            }
            Plan::Slice { first, count: n, bounce_again } => {
                let picked: Vec<usize> = (0..n).map(|k| (first + k) % count).collect();
                let before = self.volume.as_ref().filter(|_| bounce_again);
                let light = trace::Light {
                    env: &scene.env,
                    sky,
                    lamps: &lamps,
                    lamp_tree: lamp_tree.as_ref(),
                    before,
                    dirs: &self.dirs,
                    weights: &self.weights,
                };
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
