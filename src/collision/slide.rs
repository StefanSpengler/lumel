//! Moving the body through solids: sweep, stop at the first contact, slide
//! along it, at most [`ITERATIONS`] times; climbing steps; and feeling for
//! the ground. Every function here takes the solids near the body
//! ([`Solids::near`](super::Solids::near), sorted by slot), with their
//! shapes at the step's time, found once for the whole step.
//!
//! A move is split in two passes. Across (the walk): walls and slopes too
//! steep to walk block it, flattened to upright so they never lift the body;
//! walkable slopes turn it up or down the slope. Up and down (jumping,
//! falling): a walkable floor stops a fall dead, so standing on a slope
//! never creeps; ceilings and steep slopes slide. Neither pass follows a
//! slope or step down: [`ground`] feels 0.05 m below, and [`stick`] snaps a
//! body that was on the ground back down onto it.

use super::{boxes_meet, separation, sweep, Capsule, Shape};
use crate::math::Vec3;

/// Sweeps and slides in one move, at most.
pub const ITERATIONS: usize = 4;

/// How the body walks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Highest step climbed without jumping, in metres.
    pub step_height: f32,
    /// The steepest slope walked on, as the lowest upward part of its
    /// surface's direction: the cosine of the slope's angle.
    pub walkable: f32,
    /// How far below the feet the ground is felt for, in metres.
    pub probe: f32,
}

impl Settings {
    /// Steps of 0.35 m, slopes up to 50 degrees, the ground felt 0.05 m down.
    pub const DEFAULT: Settings = Settings { step_height: 0.35, walkable: 0.642_787_6, probe: 0.05 };

    /// How far the body sticks to the ground down a step or slope after a
    /// sideways move of `across` metres: a step plus the steepest walkable slope's drop.
    pub fn stick_reach(&self, across: f32) -> f32 {
        let w = self.walkable;
        self.step_height + across * (1.0 - w * w).max(0.0).sqrt() / w
    }
}

/// What the move touched: each slot once, in the order first touched.
pub type Touched = Vec<u32>;

/// The solids near the body: slot and shape, by slot.
pub type Near = [(u32, Shape)];

/// How far into a surface a move must go, as a part of its length, to be
/// stopped by it. Sliding along a turned surface leaves a rounding hair of
/// the move pointing into it; counted as a hit at time 0, that stops the body
/// dead against any wall not lined up with the axes. Convex shapes touched
/// while moving along them are left, never entered, so skipping is safe.
const INTO: f32 = 1e-4;

/// The first thing `capsule` touches moving by `motion` (and moving into):
/// the time (0 to 1), the surface's direction and the slot. Equal times go
/// to the lowest slot.
pub fn first_hit(near: &Near, capsule: &Capsule, motion: Vec3) -> Option<(f32, Vec3, u32)> {
    let area = capsule.swept_bounds(motion);
    let mut first: Option<(f32, Vec3, u32)> = None;
    let into = -INTO * motion.length();
    for (slot, shape) in near {
        if !boxes_meet(&shape.bounds(), &area) {
            continue;
        }
        if let Some(hit) = sweep(capsule, motion, shape).filter(|hit| motion.dot(hit.normal) < into) {
            if !matches!(first, Some((kept, ..)) if hit.time >= kept) {
                first = Some((hit.time, hit.normal, *slot));
            }
        }
    }
    first
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pass {
    Across,
    UpDown,
}

/// Moves `capsule` by `motion`, sliding along what it meets, and takes from
/// `velocity` what pushes into it (so landing ends a fall, a wall stops a run).
pub fn slide(
    near: &Near,
    mut capsule: Capsule,
    motion: Vec3,
    velocity: &mut Vec3,
    pass: Pass,
    settings: &Settings,
    touched: &mut Touched,
) -> Capsule {
    let mut left = motion;
    let mut planes: Vec<Vec3> = Vec::new();
    for _ in 0..ITERATIONS {
        if left == Vec3::ZERO {
            break;
        }
        let Some((time, normal, slot)) = first_hit(near, &capsule, left) else {
            capsule = capsule.moved(left);
            break;
        };
        capsule = capsule.moved(left * time);
        if !touched.contains(&slot) {
            touched.push(slot);
        }
        let walkable = normal.y >= settings.walkable;
        if pass == Pass::UpDown && walkable && left.y < 0.0 {
            // Landed: the fall ends here, nothing slides.
            velocity.y = velocity.y.max(0.0);
            break;
        }
        let n = match pass {
            Pass::Across if !walkable => {
                let flat = Vec3::new(normal.x, 0.0, normal.z).normalize();
                if flat == Vec3::ZERO {
                    normal
                } else {
                    flat
                }
            }
            _ => normal,
        };
        left = along(left * (1.0 - time), n);
        if !(pass == Pass::Across && walkable) {
            *velocity = along(*velocity, n);
        }
        // Into a surface met before in this move: run along the crease between them.
        for &before in &planes {
            if left.dot(before) < 0.0 {
                let crease = n.cross(before).normalize();
                left = crease * left.dot(crease);
                *velocity = crease * velocity.dot(crease);
            }
        }
        planes.push(n);
    }
    capsule
}

/// `x` without the part that goes into a surface facing `n`.
fn along(x: Vec3, n: Vec3) -> Vec3 {
    let into = x.dot(n);
    if into < 0.0 {
        x - n * into
    } else {
        x
    }
}

/// The across pass, climbing a step when it is blocked: up by the step
/// height, across, then down onto walkable ground no higher than a step
/// above the feet. Kept only if that gets further across than walking did.
/// `walked` is where plain walking ended.
pub fn step_up(
    near: &Near,
    from: Capsule,
    motion: Vec3,
    walked: Capsule,
    velocity: &mut Vec3,
    settings: &Settings,
    touched: &mut Touched,
) -> Capsule {
    let across = |c: &Capsule| Vec3::new(c.a.x - from.a.x, 0.0, c.a.z - from.a.z).length();
    let wanted = Vec3::new(motion.x, 0.0, motion.z).length();
    if across(&walked) >= wanted - 1e-4 {
        return walked;
    }
    let up = Vec3::new(0.0, settings.step_height, 0.0);
    let raised = match first_hit(near, &from, up) {
        Some((time, ..)) => from.moved(up * time),
        None => from.moved(up),
    };
    let mut v = *velocity;
    let mut also = Vec::new();
    let over = slide(near, raised, motion, &mut v, Pass::Across, settings, &mut also);
    let down = Vec3::new(0.0, from.a.y - raised.a.y - settings.probe, 0.0);
    let Some((landed, slot)) = landing(near, &over, down, settings) else { return walked };
    // What it stands on must be within a step of the feet (not a ledge crept up on, lip by lip).
    let top = near.iter().find(|(s, _)| *s == slot).map_or(f32::MAX, |(_, s)| separation(&landed, s).point.y);
    let feet = from.a.y - from.radius;
    if top > feet + settings.step_height || landed.a.y < from.a.y - 1e-4 || across(&landed) <= across(&walked) + 1e-4 {
        return walked;
    }
    *velocity = v;
    for slot in also {
        if !touched.contains(&slot) {
            touched.push(slot);
        }
    }
    landed
}

/// Feeling for the ground up to the probe distance below: the slot of
/// walkable ground found and the body snapped down onto it, or `None` (in the
/// air, or on a slope too steep to stand on).
pub fn ground(near: &Near, capsule: Capsule, settings: &Settings) -> (Capsule, Option<u32>) {
    let down = Vec3::new(0.0, -settings.probe, 0.0);
    match stand(near, capsule, down, settings) {
        Some((landed, slot)) => (landed, Some(slot)),
        None => (capsule, None),
    }
}

/// [`landing`] for standing: on a lip (the round bottom resting on an edge,
/// not a face) it stands where it is instead of being lowered, so walking
/// off a ledge never rolls down around it a little each step until the drop
/// fits in [`stick`]'s reach.
fn stand(near: &Near, capsule: Capsule, down: Vec3, settings: &Settings) -> Option<(Capsule, u32)> {
    let (landed, slot) = landing(near, &capsule, down, settings)?;
    let (_, shape) = near.iter().find(|(s, _)| *s == slot)?;
    let lip = separation(&landed, shape).normal.y < footing(shape, &landed).y - 1e-4;
    Some((if lip { capsule } else { landed }, slot))
}

/// Keeping a body that walked off the ground on it: down by up to a step
/// plus how far the steepest walkable slope falls over `across` (this
/// step's sideways move), onto walkable ground only. The plain probe is too
/// short for that: walking downhill, the across pass leaves the slope by
/// `across` times the slope's tangent, and a step down drops a whole step.
/// Further down than that is a fall.
pub fn stick(near: &Near, capsule: Capsule, across: f32, settings: &Settings) -> Option<(Capsule, u32)> {
    stand(near, capsule, Vec3::new(0.0, -settings.stick_reach(across), 0.0), settings)
}

/// Moving down by `down`, where the body lands on walkable ground, and the slot.
fn landing(near: &Near, capsule: &Capsule, down: Vec3, settings: &Settings) -> Option<(Capsule, u32)> {
    let (time, _, slot) = first_hit(near, capsule, down)?;
    let landed = capsule.moved(down * time);
    let (_, shape) = near.iter().find(|(s, _)| *s == slot)?;
    (footing(shape, &landed).y >= settings.walkable).then_some((landed, slot))
}

/// The direction of the ground the body rests on: the surface's own
/// direction where it touches, not the line between the closest points.
/// Resting on a box's edge or corner (the round bottom over a step's lip),
/// it is the most upward of the faces that meet there, so a step's top
/// counts as ground before the body's middle is over it.
pub fn footing(shape: &Shape, capsule: &Capsule) -> Vec3 {
    let s = separation(capsule, shape);
    let (Shape::Box(o) | Shape::Rect(o)) = shape else { return s.normal };
    let q = s.point - o.center;
    let mut best = s.normal;
    for k in 0..3 {
        let (along, half) = (q.dot(o.axes[k]), [o.half.x, o.half.y, o.half.z][k]);
        if along.abs() >= half - 1e-4 {
            let face = o.axes[k] * if along >= 0.0 { 1.0 } else { -1.0 };
            if face.y > best.y {
                best = face;
            }
        }
    }
    best
}
