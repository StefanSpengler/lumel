//! A first-person camera: a position plus yaw (turn left/right) and pitch
//! (look up/down). No roll, so the horizon always stays level.

use crate::math::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    /// Radians. 0 looks down -Z, positive turns right.
    pub yaw: f32,
    /// Radians, kept within about +-86 degrees. Positive looks up.
    pub pitch: f32,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
}

const MAX_PITCH: f32 = 1.5;

impl Camera {
    pub fn new(position: Vec3) -> Self {
        Self { position, yaw: 0.0, pitch: 0.0, fov_y: 60f32.to_radians(), near: 0.1, far: 500.0 }
    }

    pub fn looking_at(mut self, target: Vec3) -> Self {
        self.look_at(target);
        self
    }

    pub fn look_at(&mut self, target: Vec3) {
        let d = (target - self.position).normalize();
        self.pitch = d.y.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH);
        self.yaw = d.x.atan2(-d.z);
    }

    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cp * sy, sp, -cp * cy)
    }

    pub fn right(&self) -> Vec3 {
        self.forward().cross(Vec3::UP).normalize()
    }

    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward())
    }

    pub fn rotate(&mut self, d_yaw: f32, d_pitch: f32) {
        self.yaw += d_yaw;
        self.pitch = (self.pitch + d_pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at(self.position, self.position + self.forward(), Vec3::UP)
    }

    pub fn projection(&self, aspect: f32) -> Mat4 {
        Mat4::perspective(self.fov_y, aspect, self.near, self.far)
    }

    /// Everything needed to find the view direction through any pixel.
    pub fn ray_basis(&self, aspect: f32) -> RayBasis {
        let t = (self.fov_y * 0.5).tan();
        RayBasis { forward: self.forward(), right: self.right() * (t * aspect), up: self.up() * t }
    }
}

/// Turns a screen position into a world-space view direction.
#[derive(Clone, Copy, Debug)]
pub struct RayBasis {
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl RayBasis {
    /// `ndc_x`/`ndc_y` run from -1 (left/bottom) to 1 (right/top). Returns a unit vector.
    pub fn dir(&self, ndc_x: f32, ndc_y: f32) -> Vec3 {
        (self.forward + self.right * ndc_x + self.up * ndc_y).normalize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec4;

    #[test]
    fn look_at_points_forward_at_the_target() {
        let target = Vec3::new(-4.0, 0.0, -2.0);
        let cam = Camera::new(Vec3::new(1.0, 2.0, 3.0)).looking_at(target);
        assert!((cam.forward() - (target - cam.position).normalize()).length() < 1e-5);
    }

    #[test]
    fn default_looks_down_minus_z_with_x_to_the_right() {
        let cam = Camera::new(Vec3::ZERO);
        assert!((cam.forward() - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-6);
        assert!((cam.right() - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-6);
        assert!((cam.up() - Vec3::UP).length() < 1e-6);
    }

    #[test]
    fn pixel_rays_match_the_projection() {
        let cam = Camera::new(Vec3::new(1.0, 2.0, 3.0)).looking_at(Vec3::new(0.0, 0.0, -5.0));
        let aspect = 16.0 / 9.0;
        let point = cam.position + cam.ray_basis(aspect).dir(0.5, -0.25) * 7.0;
        let clip = (cam.projection(aspect) * cam.view()).transform(Vec4::point(point));
        assert!((clip.x / clip.w - 0.5).abs() < 1e-4 && (clip.y / clip.w + 0.25).abs() < 1e-4, "{clip:?}");
    }
}
