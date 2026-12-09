//! Which cameras a frame draws and where ([`Pane`]s): the live one,
//! plus every other camera with `show on`, each in its viewport with its
//! lens and hidden layers, in draw order (`order`, higher on top; ties: the
//! live camera first, then file order). A shown camera that isn't live is
//! placed every step like the live one (`Cameras::place_rig`: it follows
//! its target, pulls in for walls), from step state only, and frames
//! between steps blend its last two places. Without `show` and `viewport`
//! lines the frame is the live camera alone over the whole window, exactly
//! as before.

use super::view::Pose;
use super::{Cameras, Game};
use crate::camera::Camera;
use crate::control::Player;
use crate::render::Pane;

/// A shown camera that isn't live: its place after the last two steps.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub index: usize,
    pub before: Pose,
    pub now: Pose,
}

impl Cameras {
    /// Places every shown camera that isn't live (see the module doc);
    /// `cut`: no blend from where they were.
    pub(super) fn place_shown(&mut self, game: &Game, player: &Player, cut: bool) {
        let live = self.live_index();
        let wanted: Vec<usize> =
            (0..self.setup().rigs.len()).filter(|&i| i != live && self.setup().rigs[i].show).collect();
        let old = std::mem::take(&mut self.shown);
        for index in wanted {
            let placed = self.place_rig(index, game, player);
            let now = self.shaken(index, placed, game);
            let before = old.iter().find(|s| s.index == index && !cut).map_or(now, |s| s.now);
            self.shown.push(Shown { index, before, now });
        }
    }

    /// The live camera seen from `pose`, with its lens (projection, near, far).
    pub fn camera(&self, pose: &Pose) -> Camera {
        self.live().lens(pose.camera())
    }

    /// The frame's panes in draw order: the live camera's view is `live`
    /// (from [`Cameras::camera`]), the shown ones are `t` of the way from
    /// their place before the last step to after it.
    pub fn panes(&self, live: Camera, t: f32) -> Vec<Pane> {
        let rigs = &self.setup().rigs;
        let pane = |i: usize, camera: Camera| Pane { camera, viewport: rigs[i].viewport, hide: rigs[i].hide_bits };
        let mut panes = vec![(rigs[self.live_index()].order, 0, self.live_index(), pane(self.live_index(), live))];
        for s in &self.shown {
            let camera = rigs[s.index].lens(Pose::blend(&s.before, &s.now, t).camera());
            panes.push((rigs[s.index].order, 1, s.index, pane(s.index, camera)));
        }
        panes.sort_by_key(|&(order, shown, index, _)| (order, shown, index));
        panes.into_iter().map(|(_, _, _, p)| p).collect()
    }

    /// The names of the cameras the frame draws, in draw order (as [`Cameras::panes`]).
    pub fn pane_names(&self) -> Vec<&str> {
        let rigs = &self.setup().rigs;
        let live = self.live_index();
        let mut order: Vec<(i32, u8, usize)> = vec![(rigs[live].order, 0, live)];
        order.extend(self.shown.iter().map(|s| (rigs[s.index].order, 1, s.index)));
        order.sort();
        order.into_iter().map(|(_, _, i)| rigs[i].name.as_str()).collect()
    }
}

impl Game {
    /// The panes of a frame whose live view is `live` (see [`Cameras::panes`];
    /// before the first step, as [`Game::view`] does, as if started); a world
    /// without cameras is `live` over the whole window.
    pub fn panes(&self, player: &Player, live: Camera, t: f32) -> Vec<Pane> {
        match self.cameras() {
            Some(c) if c.begun() => c.panes(live, t),
            Some(c) => {
                let (mut c, mut player) = (c.clone(), *player);
                c.begin(self, &mut player);
                c.panes(live, t)
            }
            None => vec![Pane::full(live)],
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::camera::{Projection, Viewport};
    use crate::control::{Input, Key, Player};
    use crate::game::{advance, Game};
    use crate::render::RenderSettings;

    const SCENE: &str = "\
lumel scene 1
start 0 1.6 5 0 0
player walk
camera follow
  mode orbit
  priority 5
camera map
  mode top-down
  projection orthographic
  viewport 0.75 0 0.25 0.25
  show on
  order 1
  hide roof
camera under
  mode fixed
  at 0 5 5
  look 0 0 0
  far 40
  show on
  order -1
camera idle
  mode fixed
  at 1 1 1
  look 0 0 0
object floor
  shape box
  at 0 -0.5 0
  size 40 1 40
object roof
  shape box
  at 0 3 0
  layer roof
";

    fn start() -> (Game, Player) {
        let scene_file = crate::scene_file::parse(SCENE).0;
        let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        player.set_mode(game.mode());
        (game, player)
    }

    #[test]
    fn the_frame_draws_the_live_camera_and_every_shown_one_in_order() {
        let (mut game, mut player) = start();
        let mut settings = RenderSettings::default();
        advance(&mut player, &mut game, &Input::default(), &mut settings);
        let cameras = game.cameras().unwrap();
        assert_eq!(cameras.pane_names(), ["under", "follow", "map"], "order -1, the live one at 0, then 1");
        let live = game.view(&player);
        let panes = game.panes(&player, live, 1.0);
        assert_eq!(panes.len(), 3);
        assert_eq!((panes[1].camera, panes[1].viewport, panes[1].hide), (live, Viewport::FULL, 0));
        assert_eq!(panes[2].viewport, Viewport { x: 0.75, y: 0.0, width: 0.25, height: 0.25 });
        assert_eq!((panes[2].camera.projection, panes[2].hide), (Projection::Orthographic, 1));
        assert_eq!(panes[0].camera.far, 40.0);
        assert!((panes[0].camera.position.y - 5.0).abs() < 1e-5, "{:?}", panes[0].camera);
    }

    #[test]
    fn a_shown_camera_follows_its_target_each_step_and_frames_blend_it() {
        let (mut game, mut player) = start();
        let mut settings = RenderSettings::default();
        advance(&mut player, &mut game, &Input::default(), &mut settings);
        let map_at = |game: &Game, player: &Player, t: f32| {
            let panes = game.panes(player, game.view(player), t);
            panes[2].camera.position
        };
        let first = map_at(&game, &player, 1.0);
        for _ in 0..30 {
            advance(&mut player, &mut game, &Input::default().hold(Key::W), &mut settings);
        }
        let (before, now) = (map_at(&game, &player, 0.0), map_at(&game, &player, 1.0));
        assert!(now.z < first.z - 1.0, "the map moved on with the player: {first:?} -> {now:?}");
        let half = map_at(&game, &player, 0.5);
        assert!((half - before.lerp(now, 0.5)).length() < 1e-3, "a frame between steps blends it");
        // Asking for the map makes it live: then it is drawn once, as the live camera.
        game.use_camera("map").unwrap();
        advance(&mut player, &mut game, &Input::default(), &mut settings);
        assert_eq!(game.cameras().unwrap().pane_names(), ["under", "map"]);
    }
}
