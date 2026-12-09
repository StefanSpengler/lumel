//! Culling: telling which objects can't show up in a pass. Each object is
//! wrapped in a sphere, and the sphere is tested against the six planes of
//! the pass's view volume (the camera's for the scene; the sun's zones cull
//! with `cascades::Zones::casts`, as the CPU does). Only objects that can't
//! change a pixel are skipped, so culling never changes the picture.

use crate::math::{Mat4, Vec3};

/// Extra room on every sphere, so rounding can never cull something that touches the edge.
const MARGIN: f32 = 1e-3;

/// The six planes of a view volume. A point `p` is inside a plane when
/// `n . p + d >= 0`; each `n` has length 1, so that value is a distance.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [[f32; 4]; 6],
}

impl Frustum {
    /// The volume that `view_proj` maps into the engine's clip space, where
    /// x, y and z each run from -w to w (left, right, bottom, top, near, far).
    pub fn new(view_proj: &Mat4) -> Self {
        let m = &view_proj.m;
        let planes = std::array::from_fn(|k| {
            let (axis, sign) = (m[k / 2], if k % 2 == 0 { 1.0 } else { -1.0 });
            let p: [f32; 4] = std::array::from_fn(|c| m[3][c] + sign * axis[c]);
            let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            // A flat volume (a broken camera) culls nothing rather than everything.
            if length > 0.0 {
                p.map(|v| v / length)
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        });
        Frustum { planes }
    }

    /// The six unit planes, inside where `n . p + d >= 0` (for culling on the card).
    pub fn planes(&self) -> &[[f32; 4]; 6] {
        &self.planes
    }

    /// False only when the sphere lies wholly outside the volume.
    pub fn touches(&self, center: Vec3, radius: f32) -> bool {
        let r = radius + MARGIN + radius * MARGIN;
        self.planes.iter().all(|p| p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] >= -r)
    }
}

/// A sphere around `mesh_radius` (the farthest vertex from the mesh's own
/// origin) after scaling, centred where the object's origin lands. It holds
/// the object however it is turned, so spinning objects need no new sphere.
pub fn object_radius(mesh_radius: f32, scale: Vec3) -> f32 {
    mesh_radius * scale.x.abs().max(scale.y.abs()).max(scale.z.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::scene::Environment;

    #[test]
    fn the_camera_volume_keeps_what_is_in_front_and_skips_what_is_behind_or_beside() {
        let camera = Camera::new(Vec3::ZERO); // looks down -z, 60 degrees high, near 0.1, far 500
        let f = Frustum::new(&(camera.projection(16.0 / 9.0) * camera.view()));
        assert!(f.touches(Vec3::new(0.0, 0.0, -10.0), 1.0));
        assert!(!f.touches(Vec3::new(0.0, 0.0, 10.0), 1.0), "behind");
        assert!(!f.touches(Vec3::new(0.0, 0.0, -600.0), 1.0), "past the far limit");
        // The top edge is at 30 degrees: at 10 m ahead it is 5.77 m up.
        let top = 10.0 * 30f32.to_radians().tan();
        assert!(f.touches(Vec3::new(0.0, top + 0.9, -10.0), 1.0), "pokes in over the top edge");
        assert!(!f.touches(Vec3::new(0.0, top + 1.2, -10.0), 1.0), "just clear of the top edge");
        assert!(f.touches(Vec3::new(0.0, 0.0, 0.5), 1.0), "reaches past the near plane");
    }

    #[test]
    fn a_sun_zone_keeps_what_its_volume_keeps() {
        // `Zones::touches` (what the shadow passes cull with) against the
        // planes of each zone's own matrix: no sphere the volume holds is culled.
        let env = Environment::default();
        let camera = Camera::new(Vec3::new(5.0, 3.0, 2.0)).looking_at(Vec3::new(-20.0, 0.0, -30.0));
        let zones = crate::render::cascades::Zones::plan(&env, &camera, 16.0 / 9.0);
        let mut kept = 0;
        for (i, c) in zones.cascades[..zones.count].iter().enumerate() {
            let f = Frustum::new(&c.light_vp);
            for k in 0..4000 {
                let t = k as f32;
                let p = Vec3::new((t * 0.37).sin() * 160.0, (t * 0.11).cos() * 60.0, (t * 0.23).sin() * 160.0);
                if f.touches(p, 1.5) {
                    assert!(zones.touches(i, p, 1.5), "zone {i} culls {p:?}, which its volume holds");
                    kept += 1;
                }
            }
        }
        assert!(kept > 500, "{kept}");
    }

    #[test]
    fn a_broken_camera_culls_nothing() {
        let f = Frustum::new(&Mat4 { m: [[0.0; 4]; 4] });
        assert!(f.touches(Vec3::new(1e6, -1e6, 3.0), 0.0));
    }

    #[test]
    fn the_sphere_holds_the_object_however_it_is_turned() {
        assert_eq!(object_radius(2.0, Vec3::new(0.5, -3.0, 1.0)), 6.0);
    }
}
