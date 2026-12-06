//! The world's lighting and atmosphere: sun, sky colors, ambient light, fog,
//! and the area the sun's shadow map covers.
//!
//! Colors are linear RGB and may go above 1 (the renderer tone-maps them).

use crate::math::{Mat4, Vec3};

/// The sun's eye for shadows sits this many shadow radii from the centre, towards the sun.
pub const SHADOW_LIGHT_DISTANCE: f32 = 2.0;
/// Depth the shadow box covers, in shadow radii, measured from the sun's eye.
pub const SHADOW_DEPTH_RANGE: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Direction from the world towards the sun. Must be normalized.
    pub sun_dir: Vec3,
    /// Sun light color times brightness.
    pub sun_color: Vec3,
    /// Sky color straight up.
    pub zenith: Vec3,
    /// Sky color at the horizon; also the color distant things fade into.
    pub horizon: Vec3,
    /// Light bouncing up from the ground onto downward-facing surfaces.
    pub ground_bounce: Vec3,
    /// Strength of the sky/ground fill light that reaches shadowed surfaces.
    pub ambient: f32,
    /// How quickly distant things fade into the sky (per world unit).
    pub fog_density: f32,
    /// Shadows are computed in a box around this point: `shadow_radius` to
    /// each side, and from 2 radii towards the sun to 2 radii away from it
    /// (see [`Environment::in_shadow_box`]). Things outside the box cast no shadow.
    pub shadow_center: Vec3,
    pub shadow_radius: f32,
}

impl Default for Environment {
    /// Late-afternoon sun from behind the default camera's left shoulder.
    fn default() -> Self {
        Self {
            sun_dir: Vec3::new(-0.55, 0.62, 0.48).normalize(),
            sun_color: Vec3::new(1.0, 0.9, 0.76) * 1.6,
            zenith: Vec3::new(0.06, 0.16, 0.5),
            horizon: Vec3::new(0.45, 0.56, 0.74),
            ground_bounce: Vec3::new(0.24, 0.2, 0.16),
            ambient: 0.45,
            fog_density: 0.009,
            shadow_center: Vec3::ZERO,
            shadow_radius: 18.0,
        }
    }
}

impl Environment {
    /// Average sky color, used as fill light on upward-facing surfaces.
    pub fn sky_ambient(&self) -> Vec3 {
        self.horizon.lerp(self.zenith, 0.5)
    }

    /// World to the sun's view for shadows: x and y run across the shadow
    /// box, -z points away from the sun, and the box's sun side is at z = 0.
    pub fn shadow_view(&self) -> Mat4 {
        let eye = self.shadow_center + self.sun_dir * (self.shadow_radius * SHADOW_LIGHT_DISTANCE);
        let up = if self.sun_dir.y.abs() > 0.99 { Vec3::new(0.0, 0.0, -1.0) } else { Vec3::UP };
        Mat4::look_at(eye, self.shadow_center, up)
    }

    /// True if `p` is inside the box where shadows are computed.
    pub fn in_shadow_box(&self, p: Vec3) -> bool {
        let q = self.shadow_view().transform_point(p);
        let r = self.shadow_radius;
        q.x.abs() <= r && q.y.abs() <= r && (0.0..=r * SHADOW_DEPTH_RANGE).contains(&-q.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_box_reaches_the_radius_sideways_and_two_radii_along_the_sun() {
        let env = Environment::default();
        let r = env.shadow_radius;
        let side = env.sun_dir.cross(Vec3::UP).normalize();
        assert!(env.in_shadow_box(Vec3::ZERO));
        assert!(env.in_shadow_box(side * (r * 0.99)) && !env.in_shadow_box(side * (r * 1.01)));
        assert!(env.in_shadow_box(env.sun_dir * (r * 1.99)) && !env.in_shadow_box(env.sun_dir * (r * 2.01)));
        assert!(env.in_shadow_box(-env.sun_dir * (r * 1.99)) && !env.in_shadow_box(-env.sun_dir * (r * 2.01)));
    }
}
