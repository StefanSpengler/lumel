//! Pixel fill: [`fill`] covers the pixels of one band that a screen triangle
//! (made by `geometry`) touches, with a depth test, and asks the shader for
//! each visible pixel's color. World position and normal are interpolated
//! with perspective correction.
//!
//! Watertight: two triangles sharing an edge test each pixel against that
//! edge with bit-identical math ([`EdgeFn`]), and a pixel exactly on the edge
//! goes to exactly one of them. So no pixel is drawn twice or left as a hole.

use super::target::Band;
use crate::math::Vec3;

/// A vertex in pixel coordinates (y points down).
#[derive(Clone, Copy, Debug)]
pub struct ScreenVertex {
    pub x: f32,
    pub y: f32,
    /// Depth: 0 = near plane, 1 = far plane.
    pub z: f32,
    /// 1 / clip w, for perspective-correct interpolation.
    pub inv_w: f32,
    pub world: Vec3,
    pub normal: Vec3,
}

/// The inside test for one edge of a triangle. Both triangles that share the
/// edge store the same start point and direction (whichever endpoint sorts
/// first by y, then x), so they compute the same raw value for every pixel;
/// only `forward` differs, which also decides who owns pixels exactly on it.
#[derive(Clone, Copy, Debug)]
pub struct EdgeFn {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    /// True if the triangle walks the edge from the stored start point.
    forward: bool,
}

impl EdgeFn {
    /// The edge `from -> to` of a triangle whose inside is on its left (positive [`edge`]).
    pub fn new(from: &ScreenVertex, to: &ScreenVertex) -> Self {
        let forward = (from.y, from.x) < (to.y, to.x);
        let (p, q) = if forward { (from, to) } else { (to, from) };
        Self { x: p.x, y: p.y, dx: q.x - p.x, dy: q.y - p.y, forward }
    }

    /// The edge value at (`px`, `py`) if the pixel is on this triangle's side
    /// of the edge (never negative), or `None` if it is not.
    fn weight(&self, px: f32, py: f32) -> Option<f32> {
        let raw = self.dx * (py - self.y) - self.dy * (px - self.x);
        match self.forward {
            true if raw >= 0.0 => Some(raw),
            false if raw < 0.0 => Some(-raw),
            _ => None,
        }
    }
}

/// A triangle ready to fill.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTriangle {
    /// Corners ordered so the signed area (see [`edge`]) is positive.
    pub v: [ScreenVertex; 3],
    /// Edges opposite each corner: `v[1] -> v[2]`, `v[2] -> v[0]`, `v[0] -> v[1]`.
    pub edges: [EdgeFn; 3],
    pub inv_area: f32,
    /// Pixels whose centre may be inside, half-open: columns x0..x1, rows y0..y1.
    pub x0: usize,
    pub x1: usize,
    pub y0: usize,
    pub y1: usize,
    /// Index into `Scene::objects` (to look up the material).
    pub object: usize,
}

/// What the shader gets for one pixel.
pub struct Fragment {
    pub world: Vec3,
    /// Interpolated, not normalized.
    pub normal: Vec3,
}

/// Fills the part of `t` inside `band`. Pixels that pass the depth test get
/// their depth written and, if the band has color, `shade`'s result.
/// Returns the number of pixels written (0 right away if `t` misses the band).
pub fn fill(band: &mut Band, t: &ScreenTriangle, mut shade: impl FnMut(&Fragment) -> u32) -> usize {
    let (y_start, y_end) = (t.y0.max(band.y0), t.y1.min(band.y1));
    if y_start >= y_end {
        return 0;
    }
    let [a, b, c] = &t.v;
    let [e0, e1, e2] = &t.edges;
    let mut written = 0;
    for py in y_start..y_end {
        let fy = py as f32 + 0.5;
        let row = (py - band.y0) * band.width;
        for px in t.x0..t.x1 {
            // Each edge is evaluated directly (not stepped along the row), so no error builds up.
            let fx = px as f32 + 0.5;
            let (Some(w0), Some(w1), Some(w2)) = (e0.weight(fx, fy), e1.weight(fx, fy), e2.weight(fx, fy)) else {
                continue;
            };
            let (b0, b1, b2) = (w0 * t.inv_area, w1 * t.inv_area, w2 * t.inv_area);
            let z = b0 * a.z + b1 * b.z + b2 * c.z;
            let i = row + px;
            if !(0.0..=1.0).contains(&z) || z >= band.depth[i] {
                continue;
            }
            band.depth[i] = z;
            if let Some(color) = band.color.as_deref_mut() {
                // Perspective-correct weights.
                let (q0, q1, q2) = (b0 * a.inv_w, b1 * b.inv_w, b2 * c.inv_w);
                let s = 1.0 / (q0 + q1 + q2);
                let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
                let frag = Fragment {
                    world: a.world * q0 + b.world * q1 + c.world * q2,
                    normal: a.normal * q0 + b.normal * q1 + c.normal * q2,
                };
                color[i] = shade(&frag);
            }
            written += 1;
        }
    }
    written
}

/// Twice the signed area of triangle (a, b, p); positive when p is left of a->b
/// on screen. Positive for all three edges means p is inside.
pub fn edge(a: &ScreenVertex, b: &ScreenVertex, px: f32, py: f32) -> f32 {
    (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec4;
    use crate::render::geometry::{setup_triangle, ClipVertex, Cull};
    use crate::render::target::Framebuffer;

    /// A vertex already in clip space (w = 1 means no perspective).
    fn cv(x: f32, y: f32, z: f32) -> ClipVertex {
        ClipVertex { clip: Vec4::new(x, y, z, 1.0), world: Vec3::ZERO, normal: Vec3::UP }
    }

    fn front_triangle(z: f32) -> [ClipVertex; 3] {
        [cv(-0.8, -0.8, z), cv(0.8, -0.8, z), cv(0.0, 0.8, z)]
    }

    /// One band covering the whole framebuffer.
    fn whole(fb: &mut Framebuffer) -> Band<'_> {
        let (width, image_height) = (fb.width, fb.height);
        Band { width, image_height, y0: 0, y1: image_height, color: Some(&mut fb.color), depth: &mut fb.depth }
    }

    /// Sets up and fills one triangle into a whole framebuffer.
    fn draw(fb: &mut Framebuffer, tri: [ClipVertex; 3], color: u32) -> usize {
        let mut list = Vec::new();
        setup_triangle(&tri, (fb.width, fb.height), Cull::Back, 0, &mut list);
        let mut band = whole(fb);
        list.iter().map(|t| fill(&mut band, t, |_| color)).sum()
    }

    #[test]
    fn fills_the_centre_but_not_the_corner() {
        let mut fb = Framebuffer::new(32, 32);
        assert!(draw(&mut fb, front_triangle(0.0), 0xff0000) > 0);
        assert_eq!(fb.color[16 * 32 + 16], 0xff0000);
        assert_eq!(fb.color[0], 0);
    }

    #[test]
    fn nearer_triangle_wins_in_any_order() {
        for order in [[(-0.5, 0x00ff00), (0.5, 0x0000ff)], [(0.5, 0x0000ff), (-0.5, 0x00ff00)]] {
            let mut fb = Framebuffer::new(32, 32);
            for (z, color) in order {
                draw(&mut fb, front_triangle(z), color);
            }
            assert_eq!(fb.color[16 * 32 + 16], 0x00ff00);
        }
    }

    #[test]
    fn neighbouring_triangles_leave_no_gaps() {
        // Two triangles sharing a diagonal must cover the whole screen.
        let mut fb = Framebuffer::new(16, 16);
        let (a, b, c, d) = (cv(-1.0, -1.0, 0.0), cv(1.0, -1.0, 0.0), cv(1.0, 1.0, 0.0), cv(-1.0, 1.0, 0.0));
        draw(&mut fb, [a, b, c], 1);
        draw(&mut fb, [a, c, d], 1);
        assert!(fb.color.iter().all(|&p| p == 1));
    }

    #[test]
    fn filling_in_bands_matches_filling_at_once() {
        let (mut single, mut banded) = (Framebuffer::new(20, 20), Framebuffer::new(20, 20));
        let mut list = Vec::new();
        setup_triangle(&front_triangle(0.0), (20, 20), Cull::Back, 0, &mut list);
        fill(&mut whole(&mut single), &list[0], |_| 5);
        let bands = banded.bands(6);
        assert!(bands.len() > 1);
        for mut band in bands {
            fill(&mut band, &list[0], |_| 5);
        }
        assert_eq!(single.color, banded.color);
    }

    #[test]
    fn depth_only_bands_write_depth_and_never_shade() {
        let mut depth = vec![f32::INFINITY; 32 * 32];
        let mut list = Vec::new();
        setup_triangle(&front_triangle(0.0), (32, 32), Cull::Back, 0, &mut list);
        let mut written = 0;
        for mut band in crate::render::target::split_bands(32, 32, None, &mut depth, 1) {
            written += fill(&mut band, &list[0], |_| panic!("depth-only pass must not shade"));
        }
        assert!(written > 0);
        assert!((depth[16 * 32 + 16] - 0.5).abs() < 1e-5, "clip z 0 is depth 0.5");
    }
}
