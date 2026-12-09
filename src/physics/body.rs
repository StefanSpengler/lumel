//! One physics body: its shape, mass, turn and motion, and what a scene
//! object's physics lines ([`Part`]) say about it.

use super::quat::{Mat3, Quat};
use super::{DEFAULT_BOUNCE, DEFAULT_DENSITY, DEFAULT_FRICTION, DEFAULT_MAX_SPEED, DEFAULT_PUSH_OUT_SPEED};
use crate::collision::{Filter, Obb, Shape};
use crate::math::{Aabb, Vec3};

/// The physics lines of one scene object (`body`, `mass`, `bounce`,
/// `friction`, `max-speed`, `push-out-speed`). An object without `body` but
/// with `bounce` or `friction` is a still collider with that surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// It moves: falls, is pushed, bounces.
    pub body: bool,
    /// Kilograms; `None`: from its size at [`DEFAULT_DENSITY`].
    pub mass: Option<f32>,
    /// 0 (dead) to 1 (bounces back as fast as it came).
    pub bounce: f32,
    /// How hard it is to slide along: the Coulomb coefficient.
    pub friction: f32,
    /// Fastest it may go, metres a second.
    pub max_speed: f32,
    /// Fastest an overlap pushes it out, metres a second (a pair of bodies: the lower).
    pub push_out_speed: f32,
}

impl Default for Part {
    fn default() -> Self {
        Part {
            body: false,
            mass: None,
            bounce: DEFAULT_BOUNCE,
            friction: DEFAULT_FRICTION,
            max_speed: DEFAULT_MAX_SPEED,
            push_out_speed: DEFAULT_PUSH_OUT_SPEED,
        }
    }
}

/// What a body collides as, in its own frame (centred on its centre of mass).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    /// Half its size along each of its axes.
    Box(Vec3),
    Ball(f32),
}

/// What a body is made of when it is added: everything that never changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Desc {
    pub form: Form,
    /// Its centre of mass (the middle of its shape) and turn at the start.
    pub center: Vec3,
    pub turn: Quat,
    /// Metres a second and radians a second at the start.
    pub velocity: Vec3,
    pub spin: Vec3,
    pub part: Part,
    /// The layers it is in and collides with ([`Filter::DEFAULT`]: as every body always did).
    pub filter: Filter,
}

/// One moving body, kept in slot order.
#[derive(Clone, Debug)]
pub(super) struct Body {
    pub slot: u32,
    pub form: Form,
    pub center: Vec3,
    pub turn: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
    pub inv_mass: f32,
    /// The inverse inertia along its own axes.
    pub inv_inertia: Vec3,
    pub mass: f32,
    pub friction: f32,
    pub bounce: f32,
    pub max_speed: f32,
    pub push_out_speed: f32,
    /// Its layers and mask (`World::set_filter`; every layer until set).
    pub filter: Filter,
    pub awake: bool,
    /// Seconds it has been nearly still.
    pub still_for: f32,
    /// While asleep: the group it fell asleep with (they wake together).
    pub group: u32,
    /// The pose the last step started from (frames show the move between).
    pub before: (Vec3, Quat),
    /// The step's own working values: the inverse inertia in the world, and
    /// the move and turn since the step began.
    pub inv_inertia_world: Mat3,
    pub moved: Vec3,
    pub turned: Quat,
    pub start_turn: Quat,
}

impl Body {
    pub fn new(slot: u32, d: &Desc) -> Body {
        let (mass, inertia) = mass_of(d.form, d.part.mass);
        let inv = |v: f32| if v > 0.0 { 1.0 / v } else { 0.0 };
        Body {
            slot,
            form: d.form,
            center: d.center,
            turn: d.turn,
            velocity: d.velocity,
            spin: d.spin,
            inv_mass: inv(mass),
            inv_inertia: Vec3::new(inv(inertia.x), inv(inertia.y), inv(inertia.z)),
            mass,
            friction: d.part.friction,
            bounce: d.part.bounce,
            max_speed: d.part.max_speed,
            push_out_speed: d.part.push_out_speed,
            filter: d.filter,
            awake: true,
            still_for: 0.0,
            group: 0,
            before: (d.center, d.turn),
            inv_inertia_world: Mat3::default(),
            moved: Vec3::ZERO,
            turned: Quat::IDENTITY,
            start_turn: d.turn,
        }
    }

    /// Its shape in the world now.
    pub fn shape(&self) -> Shape {
        match self.form {
            Form::Box(half) => Shape::Box(Obb { center: self.center, axes: self.turn.axes(), half }),
            Form::Ball(radius) => Shape::Sphere { center: self.center, radius },
        }
    }

    /// The box around it now.
    pub fn bounds(&self) -> Aabb {
        self.shape().bounds()
    }

    /// Its farthest point from the centre (for the sleep test's turning speed).
    pub fn extent(&self) -> f32 {
        match self.form {
            Form::Box(h) => h.length(),
            Form::Ball(r) => r,
        }
    }

    /// The velocity of its point at `r` from the centre.
    pub fn point_velocity(&self, r: Vec3) -> Vec3 {
        self.velocity + self.spin.cross(r)
    }
}

/// Half the thinnest a body counts as for its mass (m): 1 cm thick.
const MIN_HALF: f32 = 0.005;

/// Mass (kg) and inertia about its own axes of a solid `form`, `mass` if
/// given, else from its volume at [`DEFAULT_DENSITY`]. Weighed as at least
/// 1 cm thick each way, so a flat or tiny body still has a mass.
pub fn mass_of(form: Form, mass: Option<f32>) -> (f32, Vec3) {
    match form {
        Form::Box(h) => {
            let h = Vec3::new(h.x.max(MIN_HALF), h.y.max(MIN_HALF), h.z.max(MIN_HALF));
            let m = mass.unwrap_or(DEFAULT_DENSITY * 8.0 * h.x * h.y * h.z);
            let (x, y, z) = (4.0 * h.x * h.x, 4.0 * h.y * h.y, 4.0 * h.z * h.z);
            (m, Vec3::new(y + z, x + z, x + y) * (m / 12.0))
        }
        Form::Ball(r) => {
            let r = r.max(MIN_HALF);
            let m = mass.unwrap_or(DEFAULT_DENSITY * 4.0 / 3.0 * std::f32::consts::PI * r * r * r);
            (m, Vec3::splat(0.4 * m * r * r))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mass_comes_from_the_size_unless_given() {
        let (m, i) = mass_of(Form::Box(Vec3::new(0.5, 0.5, 0.5)), None);
        assert_eq!(m, DEFAULT_DENSITY);
        assert!((i.x - m / 6.0).abs() < 1e-3, "a cube's inertia is m s^2 / 6: {i:?}");
        let (m, i) = mass_of(Form::Ball(1.0), Some(10.0));
        assert_eq!((m, i), (10.0, Vec3::splat(4.0)));
    }

    #[test]
    fn a_flat_or_tiny_body_still_weighs_something() {
        for form in [Form::Box(Vec3::new(1.0, 0.0, 1.0)), Form::Box(Vec3::ZERO), Form::Ball(0.0)] {
            let (m, i) = mass_of(form, None);
            assert!(m > 0.0 && i.x > 0.0 && i.y > 0.0 && i.z > 0.0, "{form:?}: {m} {i:?}");
        }
    }
}
