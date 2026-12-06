//! Axis-aligned boxes: the smallest box, lined up with the world axes, that
//! holds a mesh or a placed object. Debug overlays, visibility reports,
//! collisions and camera framing all work with these.

use super::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// The 12 edges as pairs of indices into [`Aabb::corners`].
    pub const EDGES: [(usize, usize); 12] =
        [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    /// The box around all `points`, or `None` if there are none.
    pub fn around(points: impl IntoIterator<Item = Vec3>) -> Option<Aabb> {
        let mut points = points.into_iter();
        let first = points.next()?;
        Some(points.fold(Aabb::new(first, first), |b, p| Aabb::new(b.min.min(p), b.max.max(p))))
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }

    /// Radius of the sphere around [`Aabb::center`] that touches every corner.
    pub fn radius(&self) -> f32 {
        self.size().length() * 0.5
    }

    /// The 8 corners. Bit 0 of the index picks x, bit 1 y, bit 2 z (0 = min, 1 = max).
    pub fn corners(&self) -> [Vec3; 8] {
        let pick = |i: usize, bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        std::array::from_fn(|i| {
            Vec3::new(
                pick(i, 1, self.min.x, self.max.x),
                pick(i, 2, self.min.y, self.max.y),
                pick(i, 4, self.min.z, self.max.z),
            )
        })
    }

    /// The box around this box after `m` has moved, turned and scaled it.
    pub fn transformed(&self, m: &Mat4) -> Aabb {
        let corners = self.corners().map(|c| m.transform_point(c));
        Aabb::around(corners).expect("a box has 8 corners")
    }

    /// True if `p` is inside or on the surface.
    pub fn contains(&self, p: Vec3) -> bool {
        (self.min.x..=self.max.x).contains(&p.x)
            && (self.min.y..=self.max.y).contains(&p.y)
            && (self.min.z..=self.max.z).contains(&p.z)
    }

    /// The point of the box nearest to `p` (`p` itself when inside).
    pub fn closest_point(&self, p: Vec3) -> Vec3 {
        p.max(self.min).min(self.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> Aabb {
        Aabb::new(Vec3::splat(-1.0), Vec3::ONE)
    }

    #[test]
    fn box_around_points() {
        let b = Aabb::around([Vec3::new(1.0, -2.0, 0.0), Vec3::new(-3.0, 4.0, 5.0)]).unwrap();
        assert_eq!(b, Aabb::new(Vec3::new(-3.0, -2.0, 0.0), Vec3::new(1.0, 4.0, 5.0)));
        assert_eq!(b.center(), Vec3::new(-1.0, 1.0, 2.5));
        assert!(Aabb::around(std::iter::empty()).is_none());
    }

    #[test]
    fn every_edge_joins_corners_that_differ_in_one_axis() {
        let c = unit().corners();
        for (a, b) in Aabb::EDGES {
            let d = c[b] - c[a];
            let axes = [d.x, d.y, d.z].iter().filter(|v| v.abs() > 0.0).count();
            assert_eq!(axes, 1, "edge {a}-{b}");
        }
    }

    #[test]
    fn turning_a_box_45_degrees_makes_it_wider() {
        let turned = unit().transformed(&Mat4::rotation_y(std::f32::consts::FRAC_PI_4));
        assert!((turned.max.x - 2f32.sqrt()).abs() < 1e-5, "{turned:?}");
        assert!((turned.max.y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn contains_and_closest_point() {
        let b = unit();
        assert!(b.contains(Vec3::ZERO) && !b.contains(Vec3::new(0.0, 2.0, 0.0)));
        assert_eq!(b.closest_point(Vec3::new(0.0, 5.0, -3.0)), Vec3::new(0.0, 1.0, -1.0));
        assert!((b.radius() - 3f32.sqrt()).abs() < 1e-6);
    }
}
