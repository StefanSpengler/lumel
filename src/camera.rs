//! A first-person camera: a position plus yaw (turn left/right) and pitch
//! (look up/down). No roll, so the horizon always stays level. Also
//! `RayBasis`: a screen position -> its view direction.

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
/// Room left around a framed object: 1.15 = 15% beyond its bounding sphere.
const FRAME_MARGIN: f32 = 1.15;

impl Camera {
    pub fn new(position: Vec3) -> Self {
        Self { position, yaw: 0.0, pitch: 0.0, fov_y: 60f32.to_radians(), near: 0.1, far: 500.0 }
    }

    /// A camera that looks at `center` from `direction` (pointing from the
    /// target towards the camera) and is just far enough away that the sphere
    /// of `radius` fits a picture of `aspect` (width / height) with a margin.
    pub fn framing(center: Vec3, radius: f32, direction: Vec3, aspect: f32) -> Camera {
        let probe = Camera::new(center);
        let half_v = probe.fov_y * 0.5;
        let half_h = (half_v.tan() * aspect).atan();
        let distance = (radius.max(0.01) / half_v.min(half_h).sin() * FRAME_MARGIN).max(probe.near * 2.0);
        let direction =
            if direction.length() > 1e-6 { direction.normalize() } else { Vec3::new(0.0, 0.5, 1.0).normalize() };
        Camera::new(center + direction * distance).looking_at(center)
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

/// Turns a screen position into a world-space view direction:
/// `forward + right * ndc_x + up * ndc_y`, unnormalized.
#[derive(Clone, Copy, Debug)]
pub struct RayBasis {
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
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
    fn framing_fits_the_sphere_with_a_margin_on_the_narrow_side() {
        let center = Vec3::new(2.0, 1.0, -3.0);
        for aspect in [16.0 / 9.0, 0.5] {
            let cam = Camera::framing(center, 2.0, Vec3::new(1.0, 1.0, 1.0), aspect);
            assert!((cam.forward() - (center - cam.position).normalize()).length() < 1e-5);
            let distance = (cam.position - center).length();
            let half_h = ((cam.fov_y * 0.5).tan() * aspect).atan();
            let half = (cam.fov_y * 0.5).min(half_h);
            // The sphere's edge sits at 1 / FRAME_MARGIN of the narrow half-angle.
            assert!(((2.0 / distance).asin() - (half.sin() / FRAME_MARGIN).asin()).abs() < 1e-4, "aspect {aspect}");
        }
        let fallback = Camera::framing(Vec3::ZERO, 1.0, Vec3::ZERO, 1.0);
        assert!(fallback.position.z > 0.0 && fallback.position.y > 0.0, "no direction: front and above");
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
