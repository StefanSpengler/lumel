//! A camera: a position plus yaw (turn left/right), pitch (look up/down)
//! and roll (tilt around the view direction). The player's camera never
//! rolls, so its horizon stays level; a scene's camera may (`rotate` in a
//! camera block). Roll 0 takes exactly the unrolled maths, so it costs
//! nothing and changes no pixel. Also `RayBasis`: a screen position -> its
//! view direction.
//!
//! Its lens: perspective (`fov_y`) or orthographic (parallel rays; `ortho_size`
//! is the world height the picture shows, its width follows the aspect), and
//! the `near` and `far` planes, for both. An orthographic camera has no eye
//! point: each pixel looks along `forward` from its own spot on the camera's
//! plane, so shading's view direction is `-forward` everywhere and fog counts
//! the distance from that plane ([`Camera::eye_of`]); its sky is the one its
//! `fov_y` would show (a sky has no place, only directions, and parallel rays
//! would paint it one flat color). [`Viewport`] is the part of the window a
//! camera draws into. Its film (exposure, tone curve, white balance, auto
//! exposure) is `render::film`.

use crate::math::{Mat4, Vec3};
use crate::render::Film;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    /// Radians. 0 looks down -Z, positive turns right.
    pub yaw: f32,
    /// Radians, kept within about +-86 degrees. Positive looks up.
    pub pitch: f32,
    /// Radians around the view direction; positive banks right (the camera's
    /// top leans right, so the world in the picture turns the other way).
    pub roll: f32,
    /// Field of view in radians: vertical, or across when `fit_width` is set.
    pub fov_y: f32,
    /// `fov_y` is the picture's width's angle (the height's follows the aspect).
    pub fit_width: bool,
    /// Lens shift: the picture's middle moved right and up by these shares
    /// of its width and height, the view's direction kept (an architect's
    /// straight verticals, a horizon off centre).
    pub shift: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub projection: Projection,
    /// Orthographic only: the world height the picture shows, in metres.
    pub ortho_size: f32,
    /// How its picture turns light into colors: exposure, curve, white balance.
    pub film: Film,
}

/// How a camera maps the world onto the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    /// Rays from one eye point: far things look smaller.
    Perspective,
    /// Parallel rays: sizes don't change with distance (maps, plans, 2D views).
    Orthographic,
}

impl Projection {
    pub const ALL: [Projection; 2] = [Projection::Perspective, Projection::Orthographic];

    pub fn name(self) -> &'static str {
        match self {
            Projection::Perspective => "perspective",
            Projection::Orthographic => "orthographic",
        }
    }
}

/// Part of the window, as fractions of its width and height from the
/// top-left corner (0..1). Both renderers turn it into the same whole
/// pixels ([`Viewport::pixels`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Viewport {
    /// The whole window.
    pub const FULL: Viewport = Viewport { x: 0.0, y: 0.0, width: 1.0, height: 1.0 };

    /// Its pixels in a `width` x `height` window: x, y, width, height. Each
    /// edge is rounded to the nearest pixel line and kept inside the window;
    /// `None` when nothing is left.
    pub fn pixels(&self, width: usize, height: usize) -> Option<[usize; 4]> {
        let edge = |f: f32, n: usize| ((f.max(0.0) * n as f32).round() as usize).min(n);
        let (x0, x1) = (edge(self.x, width), edge(self.x + self.width, width));
        let (y0, y1) = (edge(self.y, height), edge(self.y + self.height, height));
        (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
    }
}

const MAX_PITCH: f32 = 1.5;
/// Room left around a framed object: 1.15 = 15% beyond its bounding sphere.
const FRAME_MARGIN: f32 = 1.15;

impl Camera {
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            fov_y: 60f32.to_radians(),
            fit_width: false,
            shift: [0.0; 2],
            near: 0.1,
            far: 500.0,
            projection: Projection::Perspective,
            ortho_size: 10.0,
            film: Film::default(),
        }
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
        let level = self.forward().cross(Vec3::UP).normalize();
        if self.roll == 0.0 {
            return level;
        }
        let (s, c) = self.roll.sin_cos();
        level * c - level.cross(self.forward()) * s
    }

    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward())
    }

    pub fn rotate(&mut self, d_yaw: f32, d_pitch: f32) {
        self.yaw += d_yaw;
        self.pitch = (self.pitch + d_pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn view(&self) -> Mat4 {
        let up = if self.roll == 0.0 { Vec3::UP } else { self.up() };
        Mat4::look_at(self.position, self.position + self.forward(), up)
    }

    pub fn projection(&self, aspect: f32) -> Mat4 {
        let mut m = match self.projection {
            Projection::Perspective if self.fit_width => {
                Mat4::perspective(2.0 * self.half_tangents(aspect).1.atan(), aspect, self.near, self.far)
            }
            Projection::Perspective => Mat4::perspective(self.fov_y, aspect, self.near, self.far),
            Projection::Orthographic => {
                let (h, w) = (self.ortho_size * 0.5, self.ortho_size * 0.5 * aspect);
                Mat4::orthographic(-w, w, -h, h, self.near, self.far)
            }
        };
        // Shifted: what was 2 * shift across in clip space is the middle now
        // (in the column w comes from: -z for perspective, 1 for orthographic).
        if self.shift != [0.0; 2] {
            let (col, sign) = if self.projection == Projection::Perspective { (2, 1.0) } else { (3, -1.0) };
            m.m[0][col] += sign * 2.0 * self.shift[0];
            m.m[1][col] += sign * 2.0 * self.shift[1];
        }
        m
    }

    /// The tangents of half the view's angle across and up (perspective):
    /// the picture's edges at depth 1 before any shift.
    pub fn half_tangents(&self, aspect: f32) -> (f32, f32) {
        let t = (self.fov_y * 0.5).tan();
        if self.fit_width {
            (t, t / aspect)
        } else {
            (t * aspect, t)
        }
    }

    /// Half tangents wide enough for the shifted picture too, about the view's
    /// axis (what shadow fitting and culling around the axis use).
    pub fn covering_tangents(&self, aspect: f32) -> (f32, f32) {
        let (x, y) = self.half_tangents(aspect);
        if self.shift == [0.0; 2] {
            return (x, y);
        }
        (x * (1.0 + 2.0 * self.shift[0].abs()), y * (1.0 + 2.0 * self.shift[1].abs()))
    }

    /// The unit `forward` when the camera is orthographic (its rays' one direction).
    pub fn parallel(&self) -> Option<Vec3> {
        (self.projection == Projection::Orthographic).then(|| self.forward())
    }

    /// Where a pixel showing `world` looks from: the camera's position, or
    /// for an orthographic camera the spot on its plane straight behind `world`.
    pub fn eye_of(&self, world: Vec3) -> Vec3 {
        match self.parallel() {
            None => self.position,
            Some(f) => world - f * (world - self.position).dot(f),
        }
    }

    /// The ray through a screen position (`ndc_x`, `ndc_y` from -1 to 1): where
    /// it starts and its unit direction.
    pub fn ray(&self, aspect: f32, ndc_x: f32, ndc_y: f32) -> (Vec3, Vec3) {
        match self.projection {
            Projection::Perspective => (self.position, self.ray_basis(aspect).dir(ndc_x, ndc_y)),
            Projection::Orthographic => {
                let h = self.ortho_size * 0.5;
                let [x, y] = self.shift;
                let (ndc_x, ndc_y) =
                    if self.shift == [0.0; 2] { (ndc_x, ndc_y) } else { (ndc_x + 2.0 * x, ndc_y + 2.0 * y) };
                let at = self.position + self.right() * (ndc_x * h * aspect) + self.up() * (ndc_y * h);
                (at, self.forward())
            }
        }
    }

    /// Distance along the view axis of a depth-buffer value (0 = near, 1 = far).
    pub fn depth_distance(&self, depth: f32) -> f32 {
        let z_ndc = depth * 2.0 - 1.0;
        match self.projection {
            Projection::Perspective => {
                2.0 * self.far * self.near / (self.far + self.near - z_ndc * (self.far - self.near))
            }
            Projection::Orthographic => self.near + depth * (self.far - self.near),
        }
    }

    /// Everything needed to find the view direction through any pixel.
    pub fn ray_basis(&self, aspect: f32) -> RayBasis {
        let (tx, ty) = self.half_tangents(aspect);
        let (right, up) = (self.right() * tx, self.up() * ty);
        // Shifted, the middle pixel looks where 2 * shift across used to.
        let [x, y] = self.shift;
        let forward =
            if self.shift == [0.0; 2] { self.forward() } else { self.forward() + right * (2.0 * x) + up * (2.0 * y) };
        RayBasis { forward, right, up }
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
    fn orthographic_rays_are_parallel_and_match_the_projection() {
        let mut cam = Camera::new(Vec3::new(1.0, 8.0, 3.0)).looking_at(Vec3::new(0.0, 0.0, 2.0));
        (cam.projection, cam.ortho_size) = (Projection::Orthographic, 6.0);
        let aspect = 2.0;
        let (from, dir) = cam.ray(aspect, 0.5, -0.25);
        assert!((dir - cam.forward()).length() < 1e-6, "every ray looks along forward");
        let clip = (cam.projection(aspect) * cam.view()).transform(Vec4::point(from + dir * 4.0));
        assert!((clip.x / clip.w - 0.5).abs() < 1e-4 && (clip.y / clip.w + 0.25).abs() < 1e-4, "{clip:?}");
        // The picture is ortho_size high whatever the distance.
        let top = cam.position + cam.up() * 3.0 + cam.forward() * 50.0;
        let clip = (cam.projection(aspect) * cam.view()).transform(Vec4::point(top));
        assert!((clip.y - 1.0).abs() < 1e-4 && (clip.w - 1.0).abs() < 1e-6, "{clip:?}");
        // Depth is linear between near and far, and eye_of is on the camera's plane.
        assert!((cam.depth_distance(0.5) - (cam.near + cam.far) * 0.5).abs() < 1e-3);
        let world = Vec3::new(0.3, 0.0, 1.0);
        assert!((cam.eye_of(world) - cam.position).dot(cam.forward()).abs() < 1e-4);
        assert_eq!(Camera::new(Vec3::ZERO).eye_of(world), Vec3::ZERO, "perspective: the position");
    }

    #[test]
    fn a_shifted_or_width_fitted_lens_projects_where_its_rays_look() {
        let aspect = 16.0 / 9.0;
        let mut cam = Camera::new(Vec3::new(1.0, 2.0, 3.0)).looking_at(Vec3::new(0.0, 1.0, -4.0));
        (cam.shift, cam.fit_width) = ([0.1, -0.2], true);
        let m = cam.projection(aspect) * cam.view();
        for (x, y) in [(0.0, 0.0), (0.5, -0.25), (-0.9, 0.8)] {
            let dir = cam.ray_basis(aspect).dir(x, y);
            let clip = m.transform(Vec4::point(cam.position + dir * 7.0));
            assert!((clip.x / clip.w - x).abs() < 1e-4 && (clip.y / clip.w - y).abs() < 1e-4, "{x} {y}: {clip:?}");
        }
        // The middle pixel looks right of and below the view's axis.
        let middle = cam.ray_basis(aspect).dir(0.0, 0.0);
        assert!(middle.dot(cam.right()) > 0.0 && middle.dot(cam.up()) < 0.0);
        // fit_width: fov_y spans the width; the height's angle follows the aspect.
        let (tx, ty) = cam.half_tangents(aspect);
        assert!((tx - (cam.fov_y * 0.5).tan()).abs() < 1e-6 && (ty - tx / aspect).abs() < 1e-6);
        let (cx, cy) = cam.covering_tangents(aspect);
        assert!((cx - tx * 1.2).abs() < 1e-6 && (cy - ty * 1.4).abs() < 1e-6, "covers the shifted picture");
        // Orthographic: shifted rays still land where the projection puts them.
        (cam.projection, cam.ortho_size) = (Projection::Orthographic, 6.0);
        let (from, dir) = cam.ray(aspect, 0.5, -0.25);
        let clip = (cam.projection(aspect) * cam.view()).transform(Vec4::point(from + dir * 4.0));
        assert!((clip.x / clip.w - 0.5).abs() < 1e-4 && (clip.y / clip.w + 0.25).abs() < 1e-4, "{clip:?}");
    }

    #[test]
    fn viewports_round_to_whole_pixels_inside_the_window() {
        assert_eq!(Viewport::FULL.pixels(1280, 720), Some([0, 0, 1280, 720]));
        let corner = Viewport { x: 0.75, y: 0.05, width: 0.2, height: 0.3 };
        assert_eq!(corner.pixels(1280, 720), Some([960, 36, 256, 216]));
        let past = Viewport { x: 0.9, y: 0.9, width: 0.5, height: 0.5 };
        assert_eq!(past.pixels(100, 100), Some([90, 90, 10, 10]), "kept inside the window");
        assert_eq!(Viewport { x: 0.5, y: 0.5, width: 0.001, height: 0.5 }.pixels(100, 100), None);
    }

    #[test]
    fn pixel_rays_match_the_projection() {
        let cam = Camera::new(Vec3::new(1.0, 2.0, 3.0)).looking_at(Vec3::new(0.0, 0.0, -5.0));
        let aspect = 16.0 / 9.0;
        let point = cam.position + cam.ray_basis(aspect).dir(0.5, -0.25) * 7.0;
        let clip = (cam.projection(aspect) * cam.view()).transform(Vec4::point(point));
        assert!((clip.x / clip.w - 0.5).abs() < 1e-4 && (clip.y / clip.w + 0.25).abs() < 1e-4, "{clip:?}");
    }

    #[test]
    fn roll_banks_the_view_and_rays_still_match_the_projection() {
        let level = Camera::new(Vec3::new(1.0, 2.0, 3.0)).looking_at(Vec3::new(0.0, 0.0, -5.0));
        let banked = Camera { roll: std::f32::consts::FRAC_PI_2, ..level };
        assert!((banked.up() - level.right()).length() < 1e-5, "a quarter turn right: up is the old right");
        assert!((banked.right() + level.up()).length() < 1e-5);
        assert_eq!(banked.forward(), level.forward(), "roll never changes where it looks");
        let aspect = 16.0 / 9.0;
        let tilted = Camera { roll: 0.3, ..level };
        let point = tilted.position + tilted.ray_basis(aspect).dir(0.5, -0.25) * 7.0;
        let clip = (tilted.projection(aspect) * tilted.view()).transform(Vec4::point(point));
        assert!((clip.x / clip.w - 0.5).abs() < 1e-4 && (clip.y / clip.w + 0.25).abs() < 1e-4, "{clip:?}");
        let unrolled = Camera { roll: 0.0, ..level };
        assert_eq!(unrolled.view(), Mat4::look_at(level.position, level.position + level.forward(), Vec3::UP));
    }
}
