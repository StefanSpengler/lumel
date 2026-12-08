//! Playing a model's clips: each object with a rig has a [`Player`] that
//! holds, per clip, where it is (`time`), how fast it goes (`speed`, may be
//! negative), whether it wraps (`loop`) and how much it counts (`weight`).
//! The game advances it once per fixed step and nowhere else, so a pose is
//! a function of the steps alone (same input, same pixels). Games build
//! crossfades, layers, one-shots and state machines from these blocks in
//! scripts; the engine ships none of them.
//!
//! # The design, and why
//!
//! - **Skinning: linear blend skinning** (glTF 2.0 §3.7.3:
//!   `Σ weight · global(joint) · inverseBind`). It is what glTF defines and
//!   what every exporter and artist weights for; it handles scaled joints.
//!   Dual quaternion skinning keeps volume in twists (no "candy wrapper") but
//!   bulges at bends and, in Kavan et al.'s form, can't take non-uniform or
//!   non-compensating scale (Kavan 2008; Disney's "Enhanced DQS for
//!   production use" exists because of that), and the same file would then
//!   look different here than in the tool that made it. Four weights per
//!   vertex (glTF's set 0), normalized when read.
//! - **On the processor, once per step, for both renderers.** The step poses
//!   each moving object and writes its skinned vertices into its own copy of
//!   the model's meshes ([`crate::scene::Scene::pose_mesh`]); the CPU
//!   renderer draws them as any mesh and the card re-uploads only the meshes
//!   whose vertices changed. Both renderers get the very same vertices, so
//!   their pictures can't drift (shadows, culling boxes, `inspect` and
//!   collision boxes included), with no shader work. The cost is a copy of
//!   the meshes per moving object and an upload per step: measured with
//!   `bench --scene scenes/anim-crowd.scene` (100 figures). Skinning on the
//!   card (a compute pass) is the step up if a game needs thousands.
//! - **Sampling as the spec says** (Appendix C): STEP, LINEAR (rotations by
//!   slerp), CUBICSPLINE (Hermite with tangents times the key gap); times
//!   outside the keys hold the first or last value (`sample.rs`). Slerp uses
//!   the script module's sine and arc tangent, the same bits on any machine.
//! - **Blending: a weighted average per node and path, rest pose filling the
//!   gap.** A clip counts only for the nodes and paths it animates. For each,
//!   the rest pose weighs `max(0, 1 - Σ weights)`; translations and scales
//!   are averaged, rotations summed after turning each to the rest's side and
//!   made unit (normalized lerp: order-free, so two clips at the same weights
//!   give the same pose whichever was set first). One clip at weight 1 is
//!   that clip exactly; walk 1 and wave 1, animating different bones, layer;
//!   tweening one weight down while another goes up crossfades.
//! - **Bones as attach points**: an object attached to a bone
//!   (`attach(child, parent, "hand")`) rides the bone's place in the pose of
//!   the step, as attached objects ride objects (`game::attach`).
//!
//! Sources: the glTF 2.0 spec (registry.khronos.org/glTF/specs/2.0),
//! §3.7.3 skins, §3.11 animations, Appendix C; L. Kavan et al., "Geometric
//! Skinning with Approximate Dual Quaternion Blending" (2008).
//!
//! Files: `mod.rs` (Player, ClipState, the step, pose blending), `sample.rs`
//! (one channel at a time, slerp), `tests.rs`. The rig data (nodes, clips,
//! skins and the skinning sum) is read by `gltf` (`gltf/rig.rs`).

mod sample;
#[cfg(test)]
mod tests;

pub use sample::{sample, slerp};

use crate::control::command::Ease;
use crate::gltf::{ChannelPath, Rig, Trs};
use crate::math::Mat4;

/// One clip's state on one object.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipState {
    /// Seconds into the clip.
    pub time: f32,
    /// How fast `time` goes, 1 = as made; negative plays it backwards.
    pub speed: f32,
    /// How much it counts in the pose, 0 to 1.
    pub weight: f32,
    /// Wraps at its ends (else stops at them).
    pub looping: bool,
    /// `weight` and `speed` on their way to a value (`set_clip ... SECONDS`).
    ramps: [Option<Ramp>; 2],
}

impl Default for ClipState {
    fn default() -> Self {
        ClipState { time: 0.0, speed: 1.0, weight: 0.0, looping: true, ramps: [None, None] }
    }
}

/// A number blending over whole steps, worked out from its start every time
/// (as `game::tweens` are), so it ends exactly on its value.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    from: f32,
    to: f32,
    start: u64,
    steps: u64,
    ease: Ease,
}

/// Which clip number blends over time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blended {
    Weight = 0,
    Speed = 1,
}

/// One object's clips and its last pose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    /// One per clip of the rig, in the rig's order.
    pub clips: Vec<ClipState>,
    /// Each node's place in the model at the last pose (empty before the first).
    pub globals: Vec<Mat4>,
}

impl Player {
    /// A player for `rig`: every clip at time 0, speed 1, weight 0, looping.
    pub fn new(rig: &Rig) -> Player {
        Player { clips: vec![ClipState::default(); rig.clips.len()], globals: Vec::new() }
    }

    /// Sets `which` of clip `clip` to `to` over `steps` steps from step `now` (0: at once).
    pub fn blend(&mut self, clip: usize, which: Blended, to: f32, now: u64, steps: u64, ease: Ease) {
        let c = &mut self.clips[clip];
        let from = if which == Blended::Weight { c.weight } else { c.speed };
        c.ramps[which as usize] = (steps > 0).then_some(Ramp { from, to, start: now, steps, ease });
        if steps == 0 {
            *c.number(which) = to;
        }
    }

    /// One step of `dt` seconds, the `step`th: ramps move, then every clip's time.
    pub fn advance(&mut self, rig: &Rig, step: u64, dt: f32) {
        for (c, clip) in self.clips.iter_mut().zip(&rig.clips) {
            for which in [Blended::Weight, Blended::Speed] {
                let Some(r) = c.ramps[which as usize] else { continue };
                let done = step.saturating_sub(r.start) as f32 / r.steps as f32;
                let t = if step >= r.start + r.steps { 1.0 } else { r.ease.apply(done) };
                *c.number(which) = if t >= 1.0 { r.to } else { r.from + (r.to - r.from) * t };
                if step >= r.start + r.steps {
                    c.ramps[which as usize] = None;
                }
            }
            c.time += c.speed * dt;
            c.time = match (c.looping, clip.length > 0.0) {
                (true, true) => c.time.rem_euclid(clip.length),
                _ => c.time.clamp(0.0, clip.length),
            };
        }
    }

    /// Whether any clip counts (else the rest pose is drawn).
    pub fn playing(&self) -> bool {
        self.clips.iter().any(|c| c.weight > 0.0)
    }

    /// Works out the pose of the clips now into [`Player::globals`] and
    /// returns the palette's matrices.
    pub fn pose(&mut self, rig: &Rig) -> Vec<Mat4> {
        let locals = self.locals(rig);
        self.globals = rig.globals(|n| rig.nodes[n].fixed.unwrap_or_else(|| locals[n].matrix()));
        rig.palette.iter().map(|&(n, offset)| self.globals[n as usize] * offset).collect()
    }

    /// Each node's blended translation, rotation and scale (see the module notes).
    pub fn locals(&self, rig: &Rig) -> Vec<Trs> {
        let n = rig.nodes.len();
        // Per node: weighted sums of translation, rotation, scale, and their weights.
        let mut sums = vec![([0.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 3]); n];
        let mut value = [0.0f32; 4];
        for (state, clip) in self.clips.iter().zip(&rig.clips).filter(|(s, _)| s.weight > 0.0) {
            let w = state.weight;
            for ch in &clip.channels {
                let node = ch.node as usize;
                let width = if ch.path == ChannelPath::Rotation { 4 } else { 3 };
                sample(ch, state.time, &mut value[..width]);
                let sum = &mut sums[node];
                let (acc, k) = match ch.path {
                    ChannelPath::Translation => (&mut sum.0, 0),
                    ChannelPath::Rotation => (&mut sum.1, 1),
                    ChannelPath::Scale => (&mut sum.2, 2),
                };
                // A rotation on the rest's side (q and -q are the same turn).
                let rest = rig.nodes[node].rest.r;
                let side = match width == 4 && (0..4).map(|i| value[i] * rest[i]).sum::<f32>() < 0.0 {
                    true => -w,
                    false => w,
                };
                for i in 0..width {
                    acc[i] += value[i] * side;
                }
                sum.3[k] += w;
            }
        }
        (0..n)
            .map(|node| {
                let rest = rig.nodes[node].rest;
                let (t, r, s, w) = &sums[node];
                let mix = |acc: &[f32; 4], weight: f32, rest: &[f32], out: &mut [f32]| {
                    if weight == 0.0 {
                        return out.copy_from_slice(rest);
                    }
                    let fill = (1.0 - weight).max(0.0);
                    for i in 0..out.len() {
                        out[i] = (acc[i] + rest[i] * fill) / (weight + fill);
                    }
                };
                let mut out = rest;
                mix(t, w[0], &rest.t, &mut out.t);
                mix(r, w[1], &rest.r, &mut out.r);
                mix(s, w[2], &rest.s, &mut out.s);
                if w[1] > 0.0 {
                    sample::normalize(&mut out.r);
                }
                out
            })
            .collect()
    }
}

impl ClipState {
    fn number(&mut self, which: Blended) -> &mut f32 {
        match which {
            Blended::Weight => &mut self.weight,
            Blended::Speed => &mut self.speed,
        }
    }

    /// Whether `which` is on its way to a value.
    pub fn blending(&self, which: Blended) -> bool {
        self.ramps[which as usize].is_some()
    }
}
