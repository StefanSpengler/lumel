//! The soft step (Box2D v3's TGS-soft, from Erin Catto's Solver2D study):
//! each step is cut into [`SUBSTEPS`] small steps, and each small step
//! integrates velocities, warm starts (applies last time's impulses), solves
//! every contact once with a soft spring (stiff but damped, so overlap is
//! pushed out at most its bodies' `push_out_speed` without bouncing), moves the bodies,
//! and relaxes (solves once more without the push, so the push leaves no
//! speed behind). After the small steps one restitution pass gives bounces
//! their speed back. Contacts keep their anchors for the whole step and
//! track the separation from how far each body moved and turned since.
//!
//! Everything goes in one fixed order: contacts by their pair, points in
//! their order, bodies by slot. No sines: turns integrate as quaternions.

use super::body::Body;
use super::collide::Manifold;
use super::quat::Quat;
use crate::math::Vec3;

/// Small steps per step, each solving every contact once.
pub const SUBSTEPS: usize = 4;
/// How stiff contacts are (Hz) and how damped (ratio; 10 is far past critical).
const CONTACT_HERTZ: f32 = 30.0;
const DAMPING_RATIO: f32 = 10.0;
/// Slower than this (m/s) an impact doesn't bounce.
pub const BOUNCE_THRESHOLD: f32 = 1.0;
/// Fastest a body may turn, radians a small step (how fast it may go is its own `max_speed`).
const MAX_TURN: f32 = 0.25 * std::f32::consts::PI;

/// A soft constraint's coefficients for a small step of `h` seconds.
#[derive(Clone, Copy, Debug)]
struct Soft {
    bias_rate: f32,
    mass_scale: f32,
    impulse_scale: f32,
}

impl Soft {
    fn new(hertz: f32, zeta: f32, h: f32) -> Soft {
        let omega = 2.0 * std::f32::consts::PI * hertz;
        let a1 = 2.0 * zeta + h * omega;
        let a2 = h * omega * a1;
        let a3 = 1.0 / (1.0 + a2);
        Soft { bias_rate: omega / a1, mass_scale: a2 * a3, impulse_scale: a3 }
    }
}

/// No body: the other side is a still or moving solid, or the player.
pub const NONE: u32 = u32::MAX;

/// One contact point as the solver works on it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Anchor {
    pub ra: Vec3,
    pub rb: Vec3,
    pub separation: f32,
    normal_mass: f32,
    tangent_mass: [f32; 2],
    /// Impulses per small step (warm started from the last step).
    pub normal: f32,
    pub tangent: [f32; 2],
    /// The approach speed at the start (for bouncing), and whether it was pushed.
    relative_velocity: f32,
    max_normal: f32,
    /// The whole step's normal impulse (newton seconds).
    pub total: f32,
    /// The velocity of the solid side's point (still: zero).
    pub kinematic: Vec3,
}

/// One manifold between body `a` and body `b` (or a solid, [`NONE`]).
#[derive(Clone, Debug)]
pub struct Constraint {
    pub a: u32,
    pub b: u32,
    pub normal: Vec3,
    tangents: [Vec3; 2],
    pub friction: f32,
    pub bounce: f32,
    /// The fastest its overlap is pushed out, metres a second (its bodies' `push_out_speed`).
    pub push_out: f32,
    /// Most normal impulse per small step (the player's push), else infinite.
    pub cap: f32,
    /// The solid side keeps moving at its point velocity through the step
    /// (the player pressing on); else it is already where the step ends
    /// (a moving solid is placed at the step's time).
    pub presses: bool,
    pub anchors: [Anchor; 4],
    pub count: usize,
    soft: Soft,
}

impl Constraint {
    /// From a manifold between body index `a` and `b`; `anchors` carry the
    /// warm-start impulses and the solid side's point velocity; `push_out`
    /// the fastest its overlap is pushed out.
    pub fn new(
        a: u32,
        b: u32,
        m: &Manifold,
        anchors: [Anchor; 4],
        (friction, bounce, push_out): (f32, f32, f32),
    ) -> Constraint {
        let n = m.normal;
        let t1 = if n.x.abs() >= 0.57735 { Vec3::new(n.y, -n.x, 0.0) } else { Vec3::new(0.0, n.z, -n.y) }.normalize();
        let t2 = n.cross(t1);
        let soft = Soft { bias_rate: 0.0, mass_scale: 1.0, impulse_scale: 0.0 };
        Constraint {
            a,
            b,
            normal: n,
            tangents: [t1, t2],
            friction,
            bounce,
            push_out,
            cap: f32::INFINITY,
            presses: false,
            anchors,
            count: m.count,
            soft,
        }
    }
}

/// Bodies `a` and `b` of a constraint (either may be missing).
fn pair(bodies: &mut [Body], a: u32, b: u32) -> (Option<&mut Body>, Option<&mut Body>) {
    match (a, b) {
        (NONE, NONE) => (None, None),
        (a, NONE) => (Some(&mut bodies[a as usize]), None),
        (NONE, b) => (None, Some(&mut bodies[b as usize])),
        (a, b) if a < b => {
            let (lo, hi) = bodies.split_at_mut(b as usize);
            (Some(&mut lo[a as usize]), Some(&mut hi[0]))
        }
        (a, b) => {
            let (lo, hi) = bodies.split_at_mut(a as usize);
            (Some(&mut hi[0]), Some(&mut lo[b as usize]))
        }
    }
}

/// Inverse mass and the turn response along `dir` at `r`, for one side.
fn reach(body: &Option<&mut Body>, r: Vec3, dir: Vec3) -> f32 {
    match body {
        Some(b) => {
            let rn = r.cross(dir);
            b.inv_mass + rn.dot(b.inv_inertia_world.mul(rn))
        }
        None => 0.0,
    }
}

fn velocity(body: &Option<&mut Body>, r: Vec3, kinematic: Vec3) -> Vec3 {
    body.as_ref().map_or(kinematic, |b| b.point_velocity(r))
}

fn push(body: &mut Option<&mut Body>, r: Vec3, impulse: Vec3) {
    if let Some(b) = body {
        b.velocity += impulse * b.inv_mass;
        b.spin += b.inv_inertia_world.mul(r.cross(impulse));
    }
}

/// How far the point at `r` moved since the step began.
fn moved(body: &Option<&mut Body>, r: Vec3) -> Vec3 {
    body.as_ref().map_or(Vec3::ZERO, |b| b.moved + b.turned.rotate(r) - r)
}

/// Runs the whole step on `bodies` (only awake ones take part) with
/// `constraints`: gravity `gravity`, `dt` seconds.
pub fn solve(bodies: &mut [Body], awake: &[u32], constraints: &mut [Constraint], gravity: Vec3, dt: f32) {
    let h = dt / SUBSTEPS as f32;
    let contact = Soft::new(CONTACT_HERTZ.min(0.25 / h), DAMPING_RATIO, h);
    let still = Soft::new(2.0 * CONTACT_HERTZ.min(0.25 / h), DAMPING_RATIO, h);
    for &i in awake {
        let b = &mut bodies[i as usize];
        b.inv_inertia_world = super::quat::Mat3::turned_diagonal(b.turn.axes(), b.inv_inertia);
        (b.moved, b.turned, b.start_turn, b.before) = (Vec3::ZERO, Quat::IDENTITY, b.turn, (b.center, b.turn));
    }
    for c in constraints.iter_mut() {
        c.soft = if c.a == NONE || c.b == NONE { still } else { contact };
        let (n, tangents) = (c.normal, c.tangents);
        let (a, b) = pair(bodies, c.a, c.b);
        for p in &mut c.anchors[..c.count] {
            p.normal_mass = inverse(reach(&a, p.ra, n) + reach(&b, p.rb, n));
            p.tangent_mass = tangents.map(|t| inverse(reach(&a, p.ra, t) + reach(&b, p.rb, t)));
            p.relative_velocity = (velocity(&b, p.rb, p.kinematic) - velocity(&a, p.ra, Vec3::ZERO)).dot(n);
            (p.max_normal, p.total) = (0.0, 0.0);
        }
    }
    for i in 0..SUBSTEPS {
        for &i in awake {
            let b = &mut bodies[i as usize];
            b.velocity += gravity * h;
        }
        for c in constraints.iter_mut() {
            warm_start(bodies, c);
        }
        for c in constraints.iter_mut() {
            solve_one(bodies, c, h, i as f32 * h, true);
        }
        for &i in awake {
            let b = &mut bodies[i as usize];
            let speed = b.velocity.length();
            if speed > b.max_speed {
                b.velocity = b.velocity * (b.max_speed / speed);
            }
            let turn = b.spin.length() * h;
            if turn > MAX_TURN {
                b.spin = b.spin * (MAX_TURN / turn);
            }
            b.center += b.velocity * h;
            b.moved += b.velocity * h;
            b.turn = b.turn.integrate(b.spin, h);
            b.turned = b.turn * b.start_turn.conjugate();
        }
        for c in constraints.iter_mut() {
            solve_one(bodies, c, h, (i + 1) as f32 * h, false);
            for p in &mut c.anchors[..c.count] {
                p.total += p.normal;
            }
        }
    }
    for c in constraints.iter_mut() {
        restitution(bodies, c);
    }
}

fn inverse(k: f32) -> f32 {
    if k > 0.0 {
        1.0 / k
    } else {
        0.0
    }
}

fn warm_start(bodies: &mut [Body], c: &Constraint) {
    let (mut a, mut b) = pair(bodies, c.a, c.b);
    for p in &c.anchors[..c.count] {
        let impulse = c.normal * p.normal + c.tangents[0] * p.tangent[0] + c.tangents[1] * p.tangent[1];
        push(&mut a, p.ra, -impulse);
        push(&mut b, p.rb, impulse);
    }
}

/// Solves `c` once, `elapsed` seconds into the step.
fn solve_one(bodies: &mut [Body], c: &mut Constraint, h: f32, elapsed: f32, use_bias: bool) {
    let (mut a, mut b) = pair(bodies, c.a, c.b);
    let n = c.normal;
    for p in &mut c.anchors[..c.count] {
        // The separation now, from how far each side moved and turned.
        let solid = if c.presses { p.kinematic * elapsed } else { Vec3::ZERO };
        let b_moved = if b.is_some() { moved(&b, p.rb) } else { solid };
        let s = (b_moved - moved(&a, p.ra)).dot(n) + p.separation;
        let (bias, mass_scale, impulse_scale) = if s > 0.0 {
            (s / h, 1.0, 0.0) // not touching yet: may close the gap, no more
        } else if use_bias {
            ((c.soft.bias_rate * s).max(-c.push_out), c.soft.mass_scale, c.soft.impulse_scale)
        } else {
            (0.0, 1.0, 0.0)
        };
        let vn = (velocity(&b, p.rb, p.kinematic) - velocity(&a, p.ra, Vec3::ZERO)).dot(n);
        let impulse = -p.normal_mass * mass_scale * (vn + bias) - impulse_scale * p.normal;
        let total = (p.normal + impulse).clamp(0.0, c.cap);
        let applied = total - p.normal;
        p.normal = total;
        p.max_normal = p.max_normal.max(applied);
        push(&mut a, p.ra, -n * applied);
        push(&mut b, p.rb, n * applied);
    }
    for p in &mut c.anchors[..c.count] {
        let most = c.friction * p.normal;
        for k in 0..2 {
            let t = c.tangents[k];
            let vt = (velocity(&b, p.rb, p.kinematic) - velocity(&a, p.ra, Vec3::ZERO)).dot(t);
            let total = (p.tangent[k] - p.tangent_mass[k] * vt).clamp(-most, most);
            let applied = total - p.tangent[k];
            p.tangent[k] = total;
            push(&mut a, p.ra, -t * applied);
            push(&mut b, p.rb, t * applied);
        }
    }
}

/// Gives back `bounce` of the approach speed of points that hit hard enough.
fn restitution(bodies: &mut [Body], c: &mut Constraint) {
    if c.bounce == 0.0 {
        return;
    }
    let (mut a, mut b) = pair(bodies, c.a, c.b);
    let n = c.normal;
    for p in &mut c.anchors[..c.count] {
        if p.relative_velocity > -BOUNCE_THRESHOLD || p.max_normal == 0.0 {
            continue;
        }
        let vn = (velocity(&b, p.rb, p.kinematic) - velocity(&a, p.ra, Vec3::ZERO)).dot(n);
        let impulse = -p.normal_mass * (vn + c.bounce * p.relative_velocity);
        let total = (p.normal + impulse).clamp(0.0, c.cap);
        let applied = total - p.normal;
        p.normal = total;
        p.total += applied;
        push(&mut a, p.ra, -n * applied);
        push(&mut b, p.rb, n * applied);
    }
}
