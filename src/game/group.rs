//! Group framing: a camera with a `group` line looks at several objects at
//! once. Their weighted centre stands in for its target (an orbit's pivot,
//! a fixed camera's look point), and the sphere around all their boxes is
//! kept at `framing-size` of the picture's height by moving the camera in
//! or out along its view (`dolly`, within `dolly-range`), widening or
//! narrowing the fov (`fov`, within `fov-range`), or both (`dolly-fov`:
//! distance first, the fov makes up what the range leaves). The idea is
//! Cinemachine's Group Framing; the sums here are plain trigonometry: a
//! sphere of radius r fills share s of a picture with vertical fov f at
//! distance r / (s tan(f/2)).

use super::target::box_of;
use super::{Game, ObjectId};
use crate::math::{Aabb, Vec3};
use crate::scene_file::{FramingAdjust, Tuning};

/// Members whose objects are found once and kept; any past these are looked up by name each step.
pub const KEPT: usize = 8;

/// The group of `tune` where its members are at `time` (`ids` keeps the
/// objects found); `None` without a group or with none of it found.
pub fn framed(game: &Game, tune: &Tuning, ids: &mut [Option<ObjectId>; KEPT], time: f32) -> Option<Framed> {
    tune.group.as_ref()?;
    let mut boxes = Vec::new();
    for (i, name) in tune.members().enumerate() {
        let mut spare = None;
        let id = ids.get_mut(i).unwrap_or(&mut spare);
        if let Some(b) = box_of(game, name, id, time) {
            boxes.push((b, tune.group_weights.get(i).copied().unwrap_or(1.0)));
        }
    }
    bounds(&boxes)
}

/// The group's middle and the radius around all of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framed {
    pub centre: Vec3,
    pub radius: f32,
}

/// The weighted centre of `boxes` and the radius from it that holds every
/// box whole; `None` when no member was found or every weight is 0.
pub fn bounds(boxes: &[(Aabb, f32)]) -> Option<Framed> {
    let total: f32 = boxes.iter().map(|(_, w)| w).sum();
    if boxes.is_empty() || total <= 0.0 {
        return None;
    }
    let centre = boxes.iter().fold(Vec3::ZERO, |sum, (b, w)| sum + b.center() * *w) * (1.0 / total);
    let radius =
        boxes.iter().fold(0.0f32, |r, (b, _)| r.max((b.center() - centre).length() + (b.max - b.min).length() * 0.5));
    Some(Framed { centre, radius })
}

/// The distance and fov (radians) that make a sphere of `radius` fill
/// `size` of the picture's height, from a camera now at `distance` with `fov`.
pub fn fit(
    radius: f32,
    size: f32,
    adjust: FramingAdjust,
    (distance, fov): (f32, f32),
    dolly: [f32; 2],
    fovs: [f32; 2],
) -> (f32, f32) {
    let want = radius / size.max(1e-3);
    let dollied = |fov: f32| (want / (fov * 0.5).tan()).clamp(dolly[0], dolly[1]);
    let zoomed = |distance: f32| (2.0 * (want / distance.max(1e-3)).atan()).clamp(fovs[0], fovs[1]);
    match adjust {
        FramingAdjust::Dolly => (dollied(fov), fov),
        FramingAdjust::Fov => (distance, zoomed(distance)),
        FramingAdjust::DollyFov => {
            let d = dollied(fov);
            (d, zoomed(d))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(at: Vec3) -> Aabb {
        let half = Vec3::new(0.5, 0.5, 0.5);
        Aabb { min: at - half, max: at + half }
    }

    #[test]
    fn the_centre_leans_to_the_heavy_member_and_the_radius_holds_every_box() {
        let boxes = [(unit(Vec3::ZERO), 1.0), (unit(Vec3::new(9.0, 0.0, 0.0)), 2.0)];
        let f = bounds(&boxes).unwrap();
        assert!((f.centre - Vec3::new(6.0, 0.0, 0.0)).length() < 1e-5, "{:?}", f.centre);
        assert!((f.radius - (6.0 + 3f32.sqrt() * 0.5)).abs() < 1e-4, "{}", f.radius);
        assert_eq!(bounds(&[]), None);
        assert_eq!(bounds(&[(unit(Vec3::ZERO), 0.0)]), None);
    }

    #[test]
    fn fit_frames_the_sphere_by_distance_by_fov_or_both_within_their_ranges() {
        let fov = 60f32.to_radians();
        let (d, f) = fit(2.0, 0.5, FramingAdjust::Dolly, (10.0, fov), [0.5, 100.0], [0.1, 3.0]);
        // Radius 2 as half the picture: 4 / tan(30 degrees).
        assert!((d - 4.0 / (30f32.to_radians()).tan()).abs() < 1e-4 && f == fov);
        let (d, f) = fit(2.0, 0.5, FramingAdjust::Fov, (10.0, fov), [0.5, 100.0], [0.1, 3.0]);
        assert!(d == 10.0 && (f - 2.0 * 0.4f32.atan()).abs() < 1e-5);
        // The dolly stops at 5 m; the fov widens to make up the rest.
        let (d, f) = fit(2.0, 0.5, FramingAdjust::DollyFov, (10.0, fov), [0.5, 5.0], [0.1, 3.0]);
        assert!(d == 5.0 && (f - 2.0 * 0.8f32.atan()).abs() < 1e-5, "{d} {f}");
    }
}
