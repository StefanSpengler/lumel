//! A pane's pixels and depths as points in view space and back, for the
//! passes that work from the depth of what shows (ambient occlusion
//! `ao`, contact shadows `contact`). The card's shaders (`shaders.hlsl`,
//! "gpu/ao.rs") hold the same numbers in the same order, so both renderers
//! reach the same points.
//!
//! View space is the camera's: x right, y up, the camera looking down -z.
//! A depth is the stored one (0 near plane, 1 far plane; 1 or more:
//! nothing drawn). Points come from the projection's own numbers, so
//! orthographic cameras and shifted lenses work the same way.
//!
//! The fixed noise both passes turn their samples by is a 4x4 Bayer
//! pattern over the pane's pixels: the same at every frame (no clock, no
//! frame number), and a 4x4 average sees all 16 of its values.

use crate::math::{Mat4, Vec3};

/// The 4x4 Bayer pattern, row by row.
const BAYER: [u32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

/// Pixel `(x, y)`'s two noise values in 0..1: the pattern's, and the
/// pattern's with its high and low bits swapped (so the two don't follow each other).
pub fn noise(x: usize, y: usize) -> (f32, f32) {
    let b = BAYER[(y & 3) * 4 + (x & 3)];
    let swapped = (b & 3) * 4 + (b >> 2);
    ((b as f32 + 0.5) / 16.0, (swapped as f32 + 0.5) / 16.0)
}

/// The projection as the passes read it: clip x = `sx X + cx Z + tx`, clip
/// y = `sy Y + cy Z + ty`, clip z = `a Z + b`, clip w = `c Z + d`, and the
/// pane's size in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenSpace {
    /// sx, sy, cx, cy
    pub p0: [f32; 4],
    /// tx, ty, a, b
    pub p1: [f32; 4],
    /// c, d, width, height
    pub p2: [f32; 4],
}

impl ScreenSpace {
    /// From a camera's projection matrix (`Camera::projection`) and the pane's size.
    pub fn new(projection: &Mat4, (width, height): (usize, usize)) -> ScreenSpace {
        let m = &projection.m;
        ScreenSpace {
            p0: [m[0][0], m[1][1], m[0][2], m[1][2]],
            p1: [m[0][3], m[1][3], m[2][2], m[2][3]],
            p2: [m[3][2], m[3][3], width as f32, height as f32],
        }
    }

    pub fn width(&self) -> usize {
        self.p2[2] as usize
    }

    pub fn height(&self) -> usize {
        self.p2[3] as usize
    }

    /// Whether the camera is orthographic (clip w does not depend on z).
    pub fn parallel(&self) -> bool {
        self.p2[0] == 0.0
    }

    /// The view-space z of a stored depth.
    pub fn z_of(&self, depth: f32) -> f32 {
        let ([_, _, a, b], [c, d, _, _]) = (self.p1, self.p2);
        let zn = depth * 2.0 - 1.0;
        (b - d * zn) / (c * zn - a)
    }

    /// The view-space point pixel `(x, y)`'s centre shows at `depth`.
    pub fn point(&self, x: usize, y: usize, depth: f32) -> Vec3 {
        self.point_at(x as f32 + 0.5, y as f32 + 0.5, depth)
    }

    /// The view-space point at `depth` under the screen position `(fx, fy)` (pixels from the corner).
    pub fn point_at(&self, fx: f32, fy: f32, depth: f32) -> Vec3 {
        let ([sx, sy, cx, cy], [tx, ty, _, _], [c, d, w, h]) = (self.p0, self.p1, self.p2);
        let z = self.z_of(depth);
        let cw = c * z + d;
        let nx = fx * 2.0 / w - 1.0;
        let ny = 1.0 - fy * 2.0 / h;
        Vec3::new((nx * cw - cx * z - tx) / sx, (ny * cw - cy * z - ty) / sy, z)
    }

    /// Where view-space `p` lands, in pixels from the pane's corner, and its clip w.
    pub fn pixel(&self, p: Vec3) -> (f32, f32, f32) {
        let ([sx, sy, cx, cy], [tx, ty, _, _], [c, d, w, h]) = (self.p0, self.p1, self.p2);
        let cw = c * p.z + d;
        let nx = (sx * p.x + cx * p.z + tx) / cw;
        let ny = (sy * p.y + cy * p.z + ty) / cw;
        ((nx + 1.0) * 0.5 * w, (1.0 - ny) * 0.5 * h, cw)
    }

    /// The unit way from view-space `p` towards the eye.
    pub fn eye_way(&self, p: Vec3) -> Vec3 {
        match self.parallel() {
            true => Vec3::new(0.0, 0.0, 1.0),
            false => (-p).normalize(),
        }
    }

    /// The point at pixel `(x, y)` of `depth` (a pane's, row by row), or
    /// `None` outside the pane or where nothing was drawn.
    pub fn at(&self, depth: &[f32], x: i64, y: i64) -> Option<Vec3> {
        let (w, h) = (self.width() as i64, self.height() as i64);
        if x < 0 || y < 0 || x >= w || y >= h {
            return None;
        }
        let d = depth[(y * w + x) as usize];
        (d < 1.0).then(|| self.point(x as usize, y as usize, d))
    }

    /// The surface's unit normal at pixel `(x, y)` showing view-space `p`,
    /// from the depth of its neighbours: across and down, each from the side
    /// whose depth is nearer `p`'s (so an edge doesn't bend it), facing the eye.
    pub fn normal(&self, depth: &[f32], x: usize, y: usize, p: Vec3) -> Vec3 {
        let (x, y) = (x as i64, y as i64);
        let pick = |before: Option<Vec3>, after: Option<Vec3>| match (before, after) {
            (Some(b), Some(a)) if (p.z - b.z).abs() <= (a.z - p.z).abs() => Some(p - b),
            (_, Some(a)) => Some(a - p),
            (Some(b), None) => Some(p - b),
            (None, None) => None,
        };
        let across = pick(self.at(depth, x - 1, y), self.at(depth, x + 1, y));
        let down = pick(self.at(depth, x, y - 1), self.at(depth, x, y + 1));
        let eye = self.eye_way(p);
        let (Some(across), Some(down)) = (across, down) else { return eye };
        let n = down.cross(across);
        let len = n.length();
        if len <= 0.0 {
            return eye;
        }
        let n = n * (1.0 / len);
        if n.dot(eye) < 0.0 {
            -n
        } else {
            n
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{Camera, Projection};

    fn spaces() -> Vec<ScreenSpace> {
        let mut cams = vec![Camera::new(Vec3::new(0.0, 2.0, 5.0))];
        let mut ortho = Camera::new(Vec3::new(0.0, 2.0, 5.0));
        (ortho.projection, ortho.ortho_size) = (Projection::Orthographic, 8.0);
        cams.push(ortho);
        let mut shifted = Camera::new(Vec3::ZERO);
        shifted.shift = [0.2, -0.1];
        cams.push(shifted);
        cams.iter().map(|c| ScreenSpace::new(&c.projection(1.6), (160, 100))).collect()
    }

    #[test]
    fn a_pixel_and_depth_go_to_a_point_and_back() {
        for s in spaces() {
            for (x, y, d) in [(3, 4, 0.2), (80, 50, 0.9), (159, 99, 0.999)] {
                let p = s.point(x, y, d);
                let (px, py, w) = s.pixel(p);
                assert!(w > 0.0);
                assert!((px - (x as f32 + 0.5)).abs() < 1e-2 && (py - (y as f32 + 0.5)).abs() < 1e-2, "{px} {py}");
            }
        }
    }

    #[test]
    fn a_flat_wall_facing_the_camera_has_the_normal_towards_it() {
        for s in spaces() {
            let depth = vec![0.6; 160 * 100];
            let p = s.point(40, 30, 0.6);
            let n = s.normal(&depth, 40, 30, p);
            // Constant depth is a plane at one z: its normal is +z.
            assert!((n.z - 1.0).abs() < 1e-3, "{n:?}");
        }
    }

    #[test]
    fn the_noise_covers_every_value_in_a_4x4_block() {
        let mut seen: Vec<_> = (0..16).map(|i| noise(i % 4 + 1, i / 4 + 2).0).collect();
        seen.sort_by(f32::total_cmp);
        let want: Vec<f32> = (0..16).map(|b| (b as f32 + 0.5) / 16.0).collect();
        assert_eq!(seen, want);
    }
}
