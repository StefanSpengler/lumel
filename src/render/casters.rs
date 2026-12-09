//! Which shadow casters each sun zone needs: only those that can shade a
//! point the camera can see in that zone. Both renderers draw exactly
//! these into their maps ([`Zones::casts`](super::cascades::Zones::casts),
//! with the sphere [`sphere`] gives), so the CPU and the card cull alike.
//!
//! A zone is read by the points of its slice of the camera's view: the side
//! planes of the view, from where the zone before it starts blending in
//! (the eye for the first) to where this zone ends ([`Slice`]). A caster
//! can only darken points under it along the sun, so its bounding sphere is
//! swept away from the sun down to the slice's lowest corner (a capsule);
//! when that capsule is wholly outside one of the slice's planes, no
//! lookup of the zone can read a texel the caster writes, and it is left
//! out. The capsule is widened first, so no read texel is ever missed:
//! - the filter: a lookup reads texels up to half its width plus one texel
//!   from the point, in x and in y (so times the square root of 2);
//! - the normal offset: the point looked up is moved that far off the surface;
//! - 1.5 texels more, for rounding on either renderer.
//!
//! The planes test is conservative (it may keep a caster near a corner),
//! never the other way, so culling changes no pixel; `casters_tests.rs`
//! checks that over many cameras, suns and casters.
//!
//! Two opt-in scene properties change this, and pixels with it: a zone
//! with `shadow-min-caster` leaves out casters smaller across than that
//! many of its texels, and a zone that keeps its map for later steps
//! (`shadow-zone-refresh`, `zone_keep`) culls only against its map, as the
//! map then serves views the camera has not reached yet.

use super::cascades::{Cascade, Zones, BOX};
use crate::camera::{Camera, Projection};
use crate::math::Vec3;
use crate::scene::Scene;

/// Room for rounding: a share of the widened radius, plus metres.
const MARGIN: f32 = 1e-3;

/// The part of a camera's view whose points read one zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    /// Inside when `n . p + d >= 0` (`n` a unit vector, so it is a distance):
    /// the four sides of the view, then its near and far end.
    planes: [[f32; 4]; 6],
    /// The lowest of its corners along the sun (`p . sun`).
    lowest: f32,
    /// How far, in metres, a caster can be from a point and still change its lookup.
    pad: f32,
}

/// A slice that keeps every caster (no zone, or a zone not planned yet).
pub const EVERYWHERE: Slice = Slice { planes: [[0.0, 0.0, 0.0, 1.0]; 6], lowest: f32::NEG_INFINITY, pad: 0.0 };

impl Slice {
    /// The slice of `camera`'s view (a picture `aspect` wide) from view
    /// depth `from` to `to`, read through `cascade`, under a sun in unit direction `sun`.
    pub fn new(camera: &Camera, aspect: f32, (from, to): (f32, f32), sun: Vec3, cascade: &Cascade) -> Slice {
        let (eye, f, r, u) = (camera.position, camera.forward(), camera.right(), camera.up());
        // Half the view's width and height at depth d: (sx * d + ox, sy * d + oy).
        let (sx, sy, ox, oy) = match camera.projection {
            Projection::Perspective => {
                // Wide enough for a lens's fit and shift (`Camera::covering_tangents`).
                let (tx, ty) = camera.covering_tangents(aspect);
                (tx, ty, 0.0, 0.0)
            }
            Projection::Orthographic => {
                let [sx, sy] = camera.shift.map(|s| 1.0 + 2.0 * s.abs());
                let (hx, hy) = (camera.ortho_size * 0.5 * aspect, camera.ortho_size * 0.5);
                if camera.shift == [0.0; 2] {
                    (0.0, 0.0, hx, hy)
                } else {
                    (0.0, 0.0, hx * sx, hy * sy)
                }
            }
        };
        // A side: (p - eye) . side + s * (p - eye) . f + o >= 0, made a unit plane.
        let side = |side: Vec3, s: f32, o: f32| {
            let n = side + f * s;
            let length = n.length();
            let n = n * (1.0 / length);
            [n.x, n.y, n.z, (o / length) - n.dot(eye)]
        };
        let planes = [
            side(r, sx, ox),
            side(r * -1.0, sx, ox),
            side(u, sy, oy),
            side(u * -1.0, sy, oy),
            [f.x, f.y, f.z, -f.dot(eye) - from],
            [-f.x, -f.y, -f.z, f.dot(eye) + to],
        ];
        let mut lowest = f32::INFINITY;
        for d in [from, to] {
            let (w, h) = (sx * d + ox, sy * d + oy);
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = eye + f * d + r * (w * a) + u * (h * b);
                lowest = lowest.min(corner.dot(sun));
            }
        }
        let half = (BOX + cascade.widen) * 0.5;
        let pad = std::f32::consts::SQRT_2 * (half + 1.0) * cascade.texel + cascade.normal_offset + 1.5 * cascade.texel;
        Slice { planes, lowest, pad }
    }

    /// Its planes, its lowest corner along the sun and its pad: what
    /// [`Slice::reaches`] tests, for the card's copy of it (`gpu/culling.rs`).
    pub fn parts(&self) -> (&[[f32; 4]; 6], f32, f32) {
        (&self.planes, self.lowest, self.pad)
    }

    /// Whether a caster inside the sphere (`center`, `radius`) can change a
    /// lookup of a point in the slice, the sun in unit direction `sun`.
    pub fn reaches(&self, sun: Vec3, center: Vec3, radius: f32) -> bool {
        let r = (radius + self.pad) * (1.0 + MARGIN) + MARGIN;
        let bottom = center - sun * (center.dot(sun) - self.lowest).max(0.0);
        let distance = |p: &[f32; 4], q: Vec3| p[0] * q.x + p[1] * q.y + p[2] * q.z + p[3];
        // Distance along a plane's normal changes linearly along the capsule's axis.
        self.planes.iter().all(|p| distance(p, center).max(distance(p, bottom)) >= -r)
    }
}

impl Zones {
    /// Whether a caster inside the sphere (`center`, `radius`) goes into
    /// zone `i`'s map: it reaches the map, can shade a point the camera sees
    /// in the zone, and is at least the zone's smallest caster across
    /// (`shadow-min-caster`). Both renderers draw exactly these.
    pub fn casts(&self, i: usize, center: Vec3, radius: f32) -> bool {
        self.big_enough(i, radius)
            && self.touches(i, center, radius)
            && self.slices[i].reaches(self.sun, center, radius)
    }

    /// Whether a caster of this `radius` is at least zone `i`'s smallest caster across.
    pub fn big_enough(&self, i: usize, radius: f32) -> bool {
        2.0 * radius >= self.cascades[i].min_caster
    }

    /// Whether a sphere (centre, radius) reaches into zone `i`'s map at all
    /// (across it, and its whole depth range: `sun_grid`); the rest would be clipped away.
    pub fn touches(&self, i: usize, center: Vec3, radius: f32) -> bool {
        let c = &self.cascades[i];
        let q = self.sun_view.transform_point(center);
        let reach = c.radius + radius * 1.001 + 1e-3;
        let pad = radius * 1.001 + 1e-3 + c.grid.depth * 1e-6;
        (q.x - c.center[0]).abs() <= reach
            && (q.y - c.center[1]).abs() <= reach
            && q.z >= c.grid.bottom() - pad
            && q.z <= c.grid.top + pad
    }
}

/// The sphere that holds object `index` of `scene` at `time` however it is
/// turned: centred where its origin lands, as big as its mesh's farthest
/// vertex times its largest scale. `None` when it casts no shadow.
pub fn sphere(scene: &Scene, index: usize, time: f32) -> Option<(Vec3, f32)> {
    let o = &scene.objects[index];
    let scale = o.scale.x.abs().max(o.scale.y.abs()).max(o.scale.z.abs());
    (o.shadow_cells() > 0).then(|| (o.position_at(time), scene.mesh_radius(o.mesh) * scale))
}

#[cfg(test)]
#[path = "casters_tests.rs"]
mod tests;
