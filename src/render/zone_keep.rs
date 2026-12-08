//! Zones that keep their map for later steps (`shadow-zone-refresh`): which
//! zones a frame draws, and for the others the zone exactly as it was when
//! its map was drawn (matrix and numbers), which lookups then read it with.
//! Both renderers hold a [`Kept`] and ask it before drawing, so they keep
//! and redraw the same zones on the same steps.
//!
//! A zone with refresh N draws on world steps that are a multiple of N
//! (`Environment::step`, never the clock). It also draws when it has no map
//! yet, when its map is N or more steps old (or from a later step: a replay
//! went back), when anything but its place changed (size, softness, lens,
//! sun, the other properties), and when the camera moved it so far that
//! the kept map no longer holds the zone (more than one 3x3 block of
//! texels; so a paused world with a flying camera still gets shadows). Between, shadows in the zone
//! stay where they were drawn, up to N - 1 steps late.

use super::cascades::{Cascade, Zones, BOX, MAX_CASCADES};
use crate::math::Mat4;

/// What each zone's kept map was drawn as.
#[derive(Clone, Copy, Debug, Default)]
pub struct Kept {
    /// Per zone: the step its map was drawn at, the zone then, and the sun's view then.
    drawn: [Option<(u64, Cascade, Mat4)>; MAX_CASCADES],
}

impl Kept {
    /// Which of `zones` to draw this frame at world `step`. Each of the
    /// others goes back to the zone its kept map was drawn as.
    pub fn plan(&mut self, zones: &mut Zones, step: u64) -> [bool; MAX_CASCADES] {
        // A zone whose map size changed gets a new map (on the card, maybe a new
        // array for every zone): then no zone keeps anything, on both renderers.
        let resized =
            self.drawn.iter().zip(&zones.cascades[..zones.count]).any(|(d, c)| d.is_some_and(|d| d.1.size != c.size));
        if resized {
            self.forget();
        }
        let mut draw = [false; MAX_CASCADES];
        for (i, slot) in self.drawn.iter_mut().enumerate() {
            if i >= zones.count {
                *slot = None;
                continue;
            }
            let now = zones.cascades[i];
            let n = now.refresh.max(1) as u64;
            match *slot {
                Some((at, then, sun_view))
                    if n > 1
                        && step % n != 0
                        && (at..at + n).contains(&step)
                        && sun_view == zones.sun_view
                        && same_shape(&then, &now) =>
                {
                    zones.cascades[i] = then;
                }
                _ => {
                    draw[i] = true;
                    *slot = Some((step, now, zones.sun_view));
                }
            }
        }
        draw
    }

    /// Forgets every kept map, so the next frame draws every zone (another
    /// camera's zones were drawn in between, or the maps were made anew).
    pub fn forget(&mut self) {
        *self = Kept::default();
    }
}

/// Whether a map drawn as zone `then` still serves zone `now`: the same in
/// all but its place (up to rounding: the bias comes from depths that move
/// with it), and moved by at most one 3x3 block of texels, which the room
/// `cascades::fit` leaves around the zone for the snap and the filter covers.
fn same_shape(then: &Cascade, now: &Cascade) -> bool {
    let fields = |c: &Cascade| {
        [c.bias, c.normal_offset, c.widen, c.texel, c.blend_from, c.end, c.radius, c.min_caster, c.high - c.low]
    };
    let close = fields(then).iter().zip(fields(now)).all(|(a, b)| (a - b).abs() <= 1e-4 * a.abs().max(b.abs()));
    // Across the sun (x, y) and along it (the depth range's place, `low`).
    let moved = (now.center[0] - then.center[0]).abs().max((now.center[1] - then.center[1]).abs());
    let moved = moved.max((now.low - then.low).abs());
    close && (then.size, then.refresh) == (now.size, now.refresh) && moved <= BOX * now.texel * 1.001
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::Vec3;
    use crate::scene::Environment;

    fn plan(env: &Environment, camera: &Camera) -> Zones {
        Zones::plan(env, camera, 16.0 / 9.0)
    }

    #[test]
    fn a_zone_draws_on_multiples_of_its_refresh_and_keeps_its_map_between() {
        let env = Environment { shadow_zone_refresh: [1, 2, 3, 4], ..Environment::default() };
        let mut kept = Kept::default();
        let mut drawn = Vec::new();
        for step in 10..22u64 {
            // The camera creeps forward: the zones move a little, not out of their maps.
            let camera = Camera::new(Vec3::new(0.0, 2.0, -0.001 * step as f32));
            let mut zones = plan(&env, &camera);
            let fresh = zones;
            let draw = kept.plan(&mut zones, step);
            for (i, _) in draw.iter().enumerate().filter(|(_, d)| **d) {
                assert_eq!(zones.cascades[i], fresh.cascades[i], "a drawn zone is this frame's");
            }
            drawn.push(draw);
        }
        // Step 10 draws all (nothing kept yet); after that zone i draws on multiples of i + 1.
        assert_eq!(drawn[0], [true; 4]);
        for (k, draw) in drawn.iter().enumerate().skip(1) {
            let step = 10 + k as u64;
            assert_eq!(*draw, [true, step % 2 == 0, step % 3 == 0, step % 4 == 0], "step {step}");
        }
    }

    #[test]
    fn a_kept_zone_draws_again_when_its_map_no_longer_serves() {
        let env = Environment { shadow_zone_refresh: [8; 4], ..Environment::default() };
        let camera = Camera::new(Vec3::new(0.0, 2.0, 0.0));
        let mut kept = Kept::default();
        assert_eq!(kept.plan(&mut plan(&env, &camera), 9), [true; 4], "nothing kept yet");
        assert_eq!(kept.plan(&mut plan(&env, &camera), 10), [false; 4], "kept");
        let far = Camera::new(Vec3::new(40.0, 2.0, 0.0));
        assert_eq!(kept.plan(&mut plan(&env, &far), 11), [true; 4], "moved out of its maps");
        assert_eq!(kept.plan(&mut plan(&env, &far), 5), [true; 4], "a step before the map was drawn");
        assert_eq!(kept.plan(&mut plan(&env, &far), 13), [true; 4], "8 steps old");
        let softer = Environment { shadow_softness: 1.0, ..env };
        assert_eq!(kept.plan(&mut plan(&softer, &far), 14), [true; 4], "another softness");
        kept.forget();
        assert_eq!(kept.plan(&mut plan(&softer, &far), 15), [true; 4], "forgotten");
        // Straight away from the sun: the same place across it, another depth range.
        let mut kept = Kept::default();
        kept.plan(&mut plan(&env, &camera), 9);
        let down = Camera::new(camera.position - env.sun_dir * 30.0);
        assert_eq!(kept.plan(&mut plan(&env, &down), 10), [true; 4], "moved along the sun");
        // One zone's map changes size: every zone draws again (the card makes a new array).
        let smaller = Environment { shadow_zone_scale: [1.0, 1.0, 1.0, 0.5], ..env };
        assert_eq!(kept.plan(&mut plan(&smaller, &down), 11), [true; 4], "a zone resized");
        let default = Environment::default();
        assert_eq!(kept.plan(&mut plan(&default, &far), 17), [true; 4], "refresh 1 draws every frame");
    }
}
