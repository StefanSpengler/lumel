//! Cameras riding paths: a fixed camera with a `path` line sits on that
//! path (`scene_file::path`) `path-at` metres from its start instead of at
//! its `at`, rolled by the path's roll there, and still looks where its look
//! lines say. `path-follow` decides who moves it: `none` leaves `path-at` to
//! `set`, tracks and scripts (a dolly a game drives), `speed` moves it
//! `path-speed` metres a second while it is placed (live or shown in a
//! viewport; stopping at the ends), `nearest` keeps it at
//! the place on the path closest to what it looks at (a rail that tracks
//! the action; it can jump where the path curves around that point).
//! `path-at` is written back each step, so `get_camera` and `expect` read
//! where it is.

use super::cameras::Cameras;
use super::target::box_of;
use super::{Game, Player};
use crate::math::Vec3;
use crate::scene_file::{Look, PathFollow};

impl Cameras {
    /// Moves camera `i` along its path for this step; where on its path it
    /// is now and the roll there (radians), or `None` without a path.
    pub(super) fn ride(&mut self, i: usize, game: &Game, player: &Player) -> Option<(Vec3, f32)> {
        let name = self.setup.rigs[i].tune.path.as_deref()?;
        let path = self.setup.paths.iter().find(|p| p.name.eq_ignore_ascii_case(name))?;
        let rig = &self.setup.rigs[i];
        let at = match rig.tune.path_follow {
            PathFollow::None => rig.tune.path_at,
            // It starts where it is when it goes live.
            PathFollow::Speed if self.states[i].fresh => rig.tune.path_at,
            PathFollow::Speed => rig.tune.path_at + rig.tune.path_speed * crate::control::STEP,
            PathFollow::Nearest => {
                let seen = match &rig.look {
                    Look::Point(p) => *p,
                    Look::Object(name) => {
                        let st = &mut self.states[i];
                        box_of(game, name, &mut st.looked, player.time()).map_or(rig.at, |b| b.center())
                    }
                    Look::Ahead => player.camera.position,
                };
                path.nearest(seen)
            }
        }
        .clamp(0.0, path.length());
        let place = path.at(at);
        self.setup.rigs[i].tune.path_at = at;
        Some(place)
    }
}
