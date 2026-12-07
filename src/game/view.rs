//! A camera's place as a [`Pose`] in orbit space: a pivot, turned by yaw and
//! pitch, the camera `distance` behind it and `shoulder` to its right, with
//! a field of view. Every mode is one (first person: distance 0; a fixed
//! camera: its look point as the pivot), so two cameras blend by blending
//! these numbers and the camera swings around the pivot instead of cutting
//! a straight line through walls. Also the critically damped follow
//! ([`Follow`], set as a half-life). Pure maths, no clock.

use crate::camera::Camera;
use crate::math::Vec3;

/// Where a camera is, in orbit space. Angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pivot: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Metres behind the pivot (0: at it).
    pub distance: f32,
    /// Metres to the right of the line through the pivot.
    pub shoulder: f32,
    /// Metres further back along the ground (behind the yaw), past `distance`.
    pub back: f32,
    /// Vertical field of view.
    pub fov: f32,
    /// The view turned from where the orbit faces: yaw, pitch, roll (radians).
    /// It never moves the camera, only where it looks.
    pub rotate: Vec3,
}

impl Pose {
    /// At `pivot` turned by `yaw` and `pitch`, nothing else.
    pub fn at(pivot: Vec3, yaw: f32, pitch: f32, fov: f32) -> Pose {
        Pose { pivot, yaw, pitch, distance: 0.0, shoulder: 0.0, back: 0.0, fov, rotate: Vec3::ZERO }
    }

    /// Looking along yaw and pitch (the same as `Camera::forward`).
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cp * sy, sp, -cp * cy)
    }

    /// From the pivot to the camera.
    pub fn offset(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let side = Vec3::new(cy, 0.0, sy) * self.shoulder - self.forward() * self.distance;
        // Only when set, so poses without it keep their exact bits.
        if self.back == 0.0 {
            side
        } else {
            side + Vec3::new(-sy, 0.0, cy) * self.back
        }
    }

    /// The camera it gives. At distance 0 with no shoulder, exactly at the pivot.
    pub fn camera(&self) -> Camera {
        let still = self.distance == 0.0 && self.shoulder == 0.0 && self.back == 0.0;
        let at = if still { self.pivot } else { self.pivot + self.offset() };
        let mut camera = Camera::new(at);
        (camera.yaw, camera.pitch, camera.fov_y) = (self.yaw, self.pitch, self.fov);
        if self.rotate != Vec3::ZERO {
            camera.yaw += self.rotate.x;
            camera.pitch = (camera.pitch + self.rotate.y).clamp(-crate::control::MAX_PITCH, crate::control::MAX_PITCH);
            camera.roll = self.rotate.z;
        }
        camera
    }

    /// The same pose with the camera `scale` of the way out (a wall pulled it in).
    pub fn pulled(self, scale: f32) -> Pose {
        Pose { distance: self.distance * scale, shoulder: self.shoulder * scale, back: self.back * scale, ..self }
    }

    /// `t` of the way from `a` to `b` (0 = a, 1 = b); yaw takes the short way round.
    pub fn blend(a: &Pose, b: &Pose, t: f32) -> Pose {
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Pose {
            pivot: a.pivot.lerp(b.pivot, t),
            yaw: a.yaw + short_turn(a.yaw, b.yaw) * t,
            pitch: mix(a.pitch, b.pitch),
            distance: mix(a.distance, b.distance),
            shoulder: mix(a.shoulder, b.shoulder),
            back: mix(a.back, b.back),
            fov: mix(a.fov, b.fov),
            rotate: if a.rotate == b.rotate { a.rotate } else { a.rotate.lerp(b.rotate, t) },
        }
    }

    /// A camera at `at` looking at `look`, as a pose around `look`.
    pub fn looking(at: Vec3, look: Vec3, fov: f32) -> Pose {
        let probe = Camera::new(at).looking_at(look);
        Pose { distance: (look - at).length(), ..Pose::at(look, probe.yaw, probe.pitch, fov) }
    }
}

/// The turn from angle `a` to angle `b` the short way round, in -pi..pi.
pub fn short_turn(a: f32, b: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let d = (b - a).rem_euclid(tau);
    if d > std::f32::consts::PI {
        d - tau
    } else {
        d
    }
}

/// Smoothstep: a blend that starts and ends gently.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A point that follows a moving goal like a critically damped spring: no
/// overshoot, half the distance gone every `half_life` seconds once it
/// moves along. Exact for any step length, so the same at any step rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Follow {
    pub at: Vec3,
    pub velocity: Vec3,
}

impl Follow {
    pub fn new(at: Vec3) -> Follow {
        Follow { at, velocity: Vec3::ZERO }
    }

    /// Moves `dt` seconds towards `goal`. A half-life of 0 jumps there.
    pub fn toward(&mut self, goal: Vec3, half_life: f32, dt: f32) {
        if half_life <= 0.0 {
            *self = Follow::new(goal);
            return;
        }
        // Critical damping: the spring's decay rate from the half-life (ln 2 / half-life, doubled).
        let y = 2.0 * std::f32::consts::LN_2 / half_life;
        let j0 = self.at - goal;
        let j1 = self.velocity + j0 * y;
        let decay = (-y * dt).exp();
        self.at = (j0 + j1 * dt) * decay + goal;
        self.velocity = (self.velocity - j1 * (y * dt)) * decay;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pose_at_distance_zero_is_the_first_person_camera_exactly() {
        let mut eyes = Camera::new(Vec3::new(1.5, 1.6, -3.25));
        eyes.rotate(0.7, -0.2);
        let pose = Pose {
            pivot: eyes.position,
            yaw: eyes.yaw,
            pitch: eyes.pitch,
            distance: 0.0,
            shoulder: 0.0,
            back: 0.0,
            fov: eyes.fov_y,
            rotate: Vec3::ZERO,
        };
        assert_eq!(pose.camera(), eyes);
    }

    #[test]
    fn an_orbit_sits_behind_the_pivot_and_its_shoulder_to_the_right() {
        let pose = Pose { distance: 4.0, shoulder: 0.5, ..Pose::at(Vec3::new(0.0, 1.0, 0.0), 0.0, 0.0, 1.0) };
        let c = pose.camera();
        assert!((c.position - Vec3::new(0.5, 1.0, 4.0)).length() < 1e-6, "{:?}", c.position);
        assert!((c.forward() - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-6, "looks the way the player faces");
        let looking = Pose::looking(Vec3::new(3.0, 4.0, 5.0), Vec3::new(1.0, 1.0, 1.0), 1.0);
        assert!((looking.camera().position - Vec3::new(3.0, 4.0, 5.0)).length() < 1e-5);
    }

    #[test]
    fn blends_turn_the_short_way_and_end_exactly_at_the_target() {
        let a = Pose { distance: 4.0, ..Pose::at(Vec3::ZERO, 3.0, 0.0, 1.0) };
        let b = Pose { yaw: -3.0, distance: 0.0, ..a };
        let mid = Pose::blend(&a, &b, 0.5);
        assert!((mid.yaw - (3.0 + (std::f32::consts::TAU - 6.0) / 2.0)).abs() < 1e-5, "through pi, not through 0");
        assert_eq!(Pose::blend(&a, &b, 0.0), a);
        assert!((Pose::blend(&a, &b, 1.0).yaw - b.yaw).rem_euclid(std::f32::consts::TAU) < 1e-5);
        assert_eq!((ease(0.0), ease(0.5), ease(1.0)), (0.0, 0.5, 1.0));
    }

    #[test]
    fn following_halves_the_gap_each_half_life_at_any_step_rate() {
        let goal = Vec3::new(10.0, 0.0, 0.0);
        let run = |steps: u32| {
            let mut f = Follow::new(Vec3::ZERO);
            // A goal that jumped and holds still: after a long time it is there, never past it.
            for _ in 0..steps {
                f.toward(goal, 0.1, 1.0 / steps as f32);
                assert!(f.at.x <= 10.0 + 1e-4);
            }
            f.at.x
        };
        let (at_60, at_240) = (run(60), run(240));
        assert!((at_60 - at_240).abs() < 1e-3, "one second at 60 or 240 steps: {at_60} vs {at_240}");
        assert!(at_60 > 9.99, "{at_60}");
        let mut f = Follow::new(Vec3::ZERO);
        f.toward(goal, 0.0, 1.0 / 60.0);
        assert_eq!(f.at, goal, "a half-life of 0 follows exactly");
    }
}
