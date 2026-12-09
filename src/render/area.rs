//! Area lights: a light with a size and a shape (`light-shape`, `light-size`)
//! adds light as the shape it is, not as a point. Both renderers run these
//! operations (`area_shine` in `shaders.hlsl`).
//!
//! # The method
//! Linearly transformed cosines (Heitz et al., SIGGRAPH 2016, table in
//! `ltc`): the light's outline is a convex polygon (a rect's four corners; a
//! disk's eight, with the radius that keeps its area; a sphere is the disk
//! that faces the lit point, as wide as the sphere looks from there; a tube
//! is the quad that faces it, as long as the tube and as wide as it is
//! thick). The polygon is cut at the surface's horizon, and the sum of its
//! edges' angles (Baum et al.) is the clamped cosine's integral over it in
//! closed form: that is the diffuse light. For the highlight the same sum
//! is taken after the polygon goes through the matrix the table holds for
//! this view and roughness, and it is multiplied by the lobe's weight and
//! Fresnel. No sampling, no noise, so the picture is a pure function of the
//! scene, and the cost is a small fixed amount per lit pixel and light.
//!
//! # Units
//! `brightness` stays the candela a surface facing the light sees from far
//! away, so a small area light looks like the point light it replaces at a
//! distance: its radiance is `brightness` over the area it shows head-on.
//! Light is `radiance * form factor`, as `lights` has it (`brightness` over
//! distance squared is what a white matte surface sends back). A disk or rect
//! shines along its aim only (both ways with `light-two-sided`), cosine
//! weighted; a sphere or tube all round.
//! The range's window and a spot's cone act as on a point, at the light's centre.

use super::lights::{falloff_window, spot, Lamp};
use super::ltc;
use super::shading::Spec;
use super::spot_shadows::SpotShadows;
use crate::math::Vec3;
use crate::scene::{Light, LightShape};

/// The most corners a light's polygon has after the horizon cut.
const MAX_CORNERS: usize = 10;
/// A disk's corners, and the radius that gives them the circle's area.
const DISK_CORNERS: usize = 8;
const DISK_RADIUS: f32 = 1.054_018_8;
/// A square's circumradius for the circle's area, and how small (radius over
/// distance, squared) a round light must look to be drawn as one.
const SQUARE_RADIUS: f32 = 1.253_314_1;
const SMALL: f32 = 0.0625;

/// What a lamp with a size is, as `lights::place` works it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub shape: LightShape,
    /// Half of each size: radius, or half width and half height (a tube: half length, radius).
    pub half: [f32; 2],
    /// The unit sideways direction (a rect's width, a tube's axis), square to the aim.
    pub right: Vec3,
    pub two_sided: bool,
}

impl Area {
    /// The area of `light` aiming along the unit `dir`; `None` for a size of 0
    /// (a plain point or spot).
    pub fn of(light: &Light, dir: Vec3) -> Option<Area> {
        let [a, b] = light.size.map(|s| if s.is_finite() { s.max(0.0) } else { 0.0 });
        let real = match light.shape {
            LightShape::Sphere | LightShape::Disk => a > 0.0,
            LightShape::Rect | LightShape::Tube => a > 0.0 && b > 0.0,
        };
        if !real {
            return None;
        }
        let up = if dir.y.abs() > 0.99 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::UP };
        let side = up.cross(dir).normalize();
        let roll = (light.roll as f64).to_radians();
        let (s, c) = (roll.sin() as f32, roll.cos() as f32);
        let right = side * c + dir.cross(side) * s;
        let half = match light.shape {
            LightShape::Sphere | LightShape::Disk => [a, a],
            LightShape::Rect => [a * 0.5, b * 0.5],
            // The tube's second number is its radius, which is already half its width.
            LightShape::Tube => [a * 0.5, b],
        };
        Some(Area { shape: light.shape, half, right, two_sided: light.two_sided })
    }

    /// The shape's number on the card: 1 sphere, 2 disk, 3 rect, 4 tube.
    pub fn code(&self) -> f32 {
        match self.shape {
            LightShape::Sphere => 1.0,
            LightShape::Disk => 2.0,
            LightShape::Rect => 3.0,
            LightShape::Tube => 4.0,
        }
    }

    /// The area seen head on: what the brightness spreads over.
    pub fn area(&self) -> f32 {
        match self.shape {
            LightShape::Sphere | LightShape::Disk => std::f32::consts::PI * self.half[0] * self.half[0],
            LightShape::Rect | LightShape::Tube => 4.0 * self.half[0] * self.half[1],
        }
    }

    /// The light's half size across a shadow's penumbra, in metres.
    pub fn soft(&self) -> f32 {
        match self.shape {
            LightShape::Sphere | LightShape::Disk => self.half[0],
            LightShape::Rect | LightShape::Tube => 0.5 * (self.half[0] + self.half[1]),
        }
    }

    /// Shines out of one face only.
    fn one_sided(&self) -> bool {
        matches!(self.shape, LightShape::Disk | LightShape::Rect) && !self.two_sided
    }
}

/// The corners of the light's outline, relative to the lit point (`to` is the
/// way to the light's centre, `d` its length), and how many.
fn outline(lamp: &Lamp, a: &Area, to: Vec3, d: f32) -> ([Vec3; DISK_CORNERS], usize) {
    let mut p = [Vec3::ZERO; DISK_CORNERS];
    let up = lamp.dir.cross(a.right);
    let [hw, hh] = a.half;
    match a.shape {
        LightShape::Rect => {
            let (x, y) = (a.right * hw, up * hh);
            p[0] = to - x - y;
            p[1] = to + x - y;
            p[2] = to + x + y;
            p[3] = to - x + y;
            (p, 4)
        }
        LightShape::Disk => ring(to, (a.right, up), hw, d),
        LightShape::Sphere => {
            // The disk facing the point that the ball covers as much of the sky as.
            let w = to * (1.0 / d.max(1e-6));
            let wide = hw * (1.0 / (1.0 - (hw * hw) / (d * d).max(1e-6)).max(0.04).sqrt());
            ring(to, across(w), wide.min(hw * 5.0), d)
        }
        LightShape::Tube => {
            let w = to * (1.0 / d.max(1e-6));
            let mut side = a.right.cross(w);
            if side.dot(side) < 1e-8 {
                side = across(w).0;
            }
            let side = side.normalize() * hh;
            let axis = a.right * hw;
            p[0] = to - axis - side;
            p[1] = to + axis - side;
            p[2] = to + axis + side;
            p[3] = to - axis + side;
            (p, 4)
        }
    }
}

/// Two unit vectors square to `w` and each other.
fn across(w: Vec3) -> (Vec3, Vec3) {
    let up = if w.y.abs() > 0.99 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::UP };
    let e1 = up.cross(w).normalize();
    (e1, w.cross(e1))
}

/// The outline of a round light of radius `r` (`d` away) round `c` in the plane
/// of `e1`, `e2`, with the area of the circle: a regular octagon, or when it
/// looks small (under about 14 degrees across) a square, which costs half as much
/// and shows no difference at that size.
fn ring(c: Vec3, (e1, e2): (Vec3, Vec3), r: f32, d: f32) -> ([Vec3; DISK_CORNERS], usize) {
    const CS: [(f32, f32); DISK_CORNERS] = [
        (1.0, 0.0),
        (0.707_106_8, 0.707_106_8),
        (0.0, 1.0),
        (-0.707_106_8, 0.707_106_8),
        (-1.0, 0.0),
        (-0.707_106_8, -0.707_106_8),
        (0.0, -1.0),
        (0.707_106_8, -0.707_106_8),
    ];
    let mut p = [Vec3::ZERO; DISK_CORNERS];
    if r * r < SMALL * d * d {
        for k in 0..4 {
            let (c1, s1) = CS[k * 2 + 1];
            p[k] = c + e1 * (c1 * r * SQUARE_RADIUS) + e2 * (s1 * r * SQUARE_RADIUS);
        }
        return (p, 4);
    }
    (CS.map(|(c1, s1)| c + e1 * (c1 * r * DISK_RADIUS) + e2 * (s1 * r * DISK_RADIUS)), DISK_CORNERS)
}

/// `θ / sin θ` times `v1 × v2`, over 2 pi: one edge's share of the polygon's
/// form factor (Heitz's fit of the angle, as the card's `edge_sum`).
fn edge(v1: Vec3, v2: Vec3) -> Vec3 {
    let x = v1.dot(v2);
    let y = x.abs();
    let a = 0.854_398_5 + (0.496_515_5 + 0.014_520_6 * y) * y;
    let b = 3.417_594 + (4.161_672_4 + y) * y;
    let v = a / b;
    let t = if x > 0.0 { v } else { 0.5 / (1.0 - x * x).max(1e-7).sqrt() - v };
    v1.cross(v2) * t
}

/// The part of the polygon above the horizon (`z > 0`) and how many corners
/// it has (under 3: nothing).
fn clip(corners: &[Vec3], n: usize) -> ([Vec3; MAX_CORNERS], usize) {
    let mut cut = [Vec3::ZERO; MAX_CORNERS];
    let mut m = 0;
    for i in 0..n {
        let (a, b) = (corners[i], corners[(i + 1) % n]);
        if a.z >= 0.0 {
            cut[m] = a;
            m += 1;
        }
        if (a.z >= 0.0) != (b.z >= 0.0) {
            cut[m] = a + (b - a) * (a.z / (a.z - b.z));
            m += 1;
        }
    }
    (cut, m)
}

/// The form factor of a polygon already above the horizon: the clamped
/// cosine's integral over it, over pi.
fn form(cut: &[Vec3; MAX_CORNERS], m: usize) -> f32 {
    let unit = |v: Vec3| v * (1.0 / v.length().max(1e-12));
    let mut sum = Vec3::ZERO;
    let mut prev = unit(cut[m - 1]);
    for c in cut.iter().take(m) {
        let next = unit(*c);
        sum += edge(prev, next);
        prev = next;
    }
    sum.z.abs()
}

/// What an area `lamp` adds at `world` (unit normal `n`, unit `v` to the eye):
/// the light for the diffuse part and the highlight (before energy
/// compensation), as `lights::shine`; `None` when it adds nothing.
pub fn shine(
    (lamp, a): (&Lamp, &Area),
    world: Vec3,
    (n, v): (Vec3, Vec3),
    spec: &Spec,
    spots: &SpotShadows,
) -> Option<(Vec3, Vec3)> {
    let to = lamp.at - world;
    let d2 = to.dot(to);
    if d2 * lamp.inv_range2 >= 1.0 {
        return None;
    }
    let d = d2.sqrt();
    let l = to * (1.0 / d.max(1e-6));
    if a.one_sided() && to.dot(lamp.dir) >= 0.0 {
        return None;
    }
    let mut k = falloff_window(d2, lamp.inv_range2) * spot(-l.dot(lamp.dir), lamp.scale, lamp.offset);
    if k <= 0.0 {
        return None;
    }
    if let Some(tile) = lamp.shadow {
        k *= spots.lit_soft(tile, world, n, l, d, a.soft());
        if k <= 0.0 {
            return None;
        }
    }
    let (corners, count) = outline(lamp, a, to, d);
    // Into the frame of the surface seen along `v`: x towards the eye's side, z the normal.
    let mut t1 = v - n * v.dot(n);
    if t1.dot(t1) < 1e-8 {
        t1 = across(n).0;
    }
    let t1 = t1.normalize();
    let t2 = n.cross(t1);
    let local = corners.map(|c| Vec3::new(c.dot(t1), c.dot(t2), c.dot(n)));
    let (cut, m) = clip(&local, count);
    if m < 3 {
        return None;
    }
    let diffuse = form(&cut, m);
    if diffuse <= 0.0 {
        return None;
    }
    // The highlight: the cut corners through the table's matrix for this view and roughness
    // (it keeps z's sign, so the horizon is where it was).
    let fit = ltc::lookup(spec.nov, spec.a.sqrt());
    let turned = cut.map(|c| Vec3::new(fit.a * c.x + fit.b * c.z, c.y, fit.d * c.z));
    let shiny = form(&turned, m);
    // Radiance is pi * brightness / area, and the sums are form factors (the integral over pi).
    let scale = k * std::f32::consts::PI * (1.0 / a.area());
    let lit = lamp.color * (scale * diffuse);
    let weight = spec.f0 * fit.mag + (Vec3::ONE - spec.f0) * fit.fres;
    Some((lit, weight * (lamp.color * (scale * shiny))))
}

#[cfg(test)]
#[path = "area_tests.rs"]
mod tests;
