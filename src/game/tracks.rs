//! Object tracks: `track` blocks with a `moves NAME` line (`scene_file::track`),
//! keyframes on an object's number properties, played from the world's step
//! count the way camera tracks are (`camera_set.rs`). Each step, right after
//! the tweens, every playing track puts each curve's value at
//! `(step - start) / 60` seconds into its object through the property table
//! (as `set object` at once would; a playing track wins over a tween of the
//! same property). A `loop` track wraps around; another ends on its last
//! keys and sends `finished` for each property it moved. `play-track`
//! starts one from its beginning (a `playing` line: from step 0),
//! `stop-track` leaves its values where they are. Frames between steps show
//! the in-between values (`Game::blend_frame`). An object that is gone
//! stops its track. A `scene` track plays the same way into the scene's
//! own properties (`scene_props.rs`; at steps only, and without `finished`).
//! Any track that ends (not a stopped one) sends `track_finished(NAME)` while
//! a script handles it; a camera track's end is heard at the next step's start.

use super::props::{row, Value};
use super::rules::EventKind;
use super::{Game, ObjectId};
use crate::control::STEPS_PER_SECOND;
use crate::scene_file::track::TrackProp;
use crate::scene_file::TrackRig;

/// One object track and the world step it started at, while it plays.
#[derive(Clone, Debug)]
pub(super) struct ObjectTrack {
    rig: TrackRig,
    start: Option<u64>,
}

impl ObjectTrack {
    /// Seconds into the track at world step `step` (plus `fraction` of the
    /// next), and whether it has ended there.
    fn seconds(&self, start: u64, step: f32) -> (f32, bool) {
        let seconds = (step - start as f32).max(0.0) / STEPS_PER_SECOND as f32;
        let length = self.rig.length;
        if self.rig.looping && length > 0.0 {
            (seconds.rem_euclid(length), false)
        } else {
            (seconds.min(length), seconds >= length)
        }
    }
}

/// The object tracks of `tracks` (a scene's, in file order).
pub(super) fn object_tracks(tracks: &[crate::scene_file::SceneFileTrack]) -> Vec<ObjectTrack> {
    let rigs = tracks.iter().map(|t| t.rig()).filter(|r| r.object.is_some() || r.scene);
    rigs.map(|rig| ObjectTrack { start: rig.playing.then_some(0), rig }).collect()
}

impl Game {
    /// Starts (`play`) or stops the object track `name`; false if the scene has no object track so called.
    pub(super) fn run_object_track(&mut self, name: &str, play: bool) -> bool {
        let steps = self.steps;
        match self.rules.tracks.iter_mut().find(|t| t.rig.name.eq_ignore_ascii_case(name)) {
            Some(t) => {
                t.start = play.then_some(steps);
                true
            }
            None => false,
        }
    }

    /// Whether the object or scene track `name` plays now (`None`: the scene has no such track).
    pub(super) fn object_track_playing(&self, name: &str) -> Option<bool> {
        self.rules.tracks.iter().find(|t| t.rig.name.eq_ignore_ascii_case(name)).map(|t| t.start.is_some())
    }

    /// A track played to its end: `track_finished` for the scripts that hear it.
    fn track_ended(&mut self, i: usize) {
        self.rules.tracks[i].start = None;
        if self.rules.wants.track_finished {
            let name = self.rules.tracks[i].rig.name.clone();
            self.emit(EventKind::TrackFinished(name), None, None);
        }
    }

    /// A scene that begins at world step `born` (after a switch): its `playing` tracks start there, not at 0.
    pub(super) fn tracks_begin_at(&mut self, born: u64) {
        for t in &mut self.rules.tracks {
            t.start = t.start.map(|s| s + born);
        }
        if let Some(cameras) = &mut self.cameras {
            cameras.moves.begin_at(born);
        }
    }

    /// Whether an object track plays now.
    pub(super) fn tracks_playing(&self) -> bool {
        self.rules.tracks.iter().any(|t| t.start.is_some())
    }

    /// Puts every playing track's values into its object (the step, after the tweens).
    pub(super) fn play_tracks(&mut self) {
        for i in 0..self.rules.tracks.len() {
            let Some(start) = self.rules.tracks[i].start else { continue };
            let track = &self.rules.tracks[i];
            if track.rig.scene {
                let (seconds, ended) = track.seconds(start, self.steps as f32);
                let values: Vec<_> = track
                    .rig
                    .curves
                    .iter()
                    .filter_map(|c| match c.prop {
                        TrackProp::Scene(p) => Some((p, c.at(seconds))),
                        _ => None,
                    })
                    .collect();
                for (p, v) in values {
                    self.put_scene(p, &Value::Numbers(v));
                }
                if ended {
                    self.track_ended(i);
                }
                continue;
            }
            let Some(id) = track.rig.object.as_deref().and_then(|name| self.find(name)) else {
                self.rules.tracks[i].start = None;
                continue;
            };
            let (seconds, ended) = track.seconds(start, self.steps as f32);
            let values: Vec<_> = track
                .rig
                .curves
                .iter()
                .filter_map(|c| match c.prop {
                    TrackProp::Object(p) => Some((p, c.at(seconds))),
                    _ => None,
                })
                .collect();
            for (p, v) in values {
                // The check read the keys in range; an object that lost the property (no shape) skips it.
                if self.put(id, p, &Value::Numbers(v)).is_ok() && ended {
                    self.emit(EventKind::Finished(p), Some(id), None);
                }
            }
            if ended {
                self.track_ended(i);
            }
        }
    }

    /// A frame `blend` of the way to the next step: playing tracks' drawn
    /// properties at that fraction, from the last step's values.
    /// The objects playing tracks move between steps ([`Game::blend_tracks`]).
    pub(super) fn tracked_objects(&self) -> Vec<ObjectId> {
        let tracks = self.rules.tracks.iter().filter(|t| t.start.is_some());
        tracks.filter_map(|t| t.rig.object.as_deref().and_then(|name| self.find(name))).collect()
    }

    pub(super) fn blend_tracks(&mut self, blend: f32, time: f32) {
        if self.dirty {
            return;
        }
        let mut looks = Vec::new();
        for t in &self.rules.tracks {
            let Some(start) = t.start else { continue };
            let Some(id) = t.rig.object.as_deref().and_then(|name| self.find(name)) else { continue };
            let Some(&i) = self.drawn.get(id.index as usize).filter(|&&i| i != super::rules::NOT_DRAWN) else {
                continue;
            };
            let (seconds, _) = t.seconds(start, self.steps.saturating_sub(1) as f32 + blend);
            for c in &t.rig.curves {
                if let TrackProp::Object(p) = c.prop {
                    looks.extend(row(p).blend.map(|look| (i as usize, look, Value::Numbers(c.at(seconds)))));
                }
            }
        }
        for (i, look, value) in looks {
            if let Some(o) = self.scene.objects.get_mut(i) {
                look(o, &value, time);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::control::command::{Command, ObjectValue};
    use crate::control::{Input, Player};
    use crate::render::RenderSettings;

    fn world(lines: &str) -> Game {
        let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
    }

    fn y(game: &Game) -> f32 {
        match game.property(game.find("lift").unwrap(), ObjectValue::At).unwrap() {
            crate::control::command::Value::Numbers(n) => n[1],
            v => panic!("{v:?}"),
        }
    }

    fn steps(game: &mut Game, player: &mut Player, n: usize) -> Vec<String> {
        let mut events = Vec::new();
        for _ in 0..n {
            advance(player, game, &Input::default(), &mut RenderSettings::default());
            events.extend(game.event_lines().iter().cloned());
        }
        events
    }

    #[test]
    fn an_object_track_moves_its_object_at_exact_steps_without_cameras() {
        let mut game = world(
            "track up\n  moves lift\n  key 0 at 0 1 0\n  key 1 at 0 3 0\n\
             object lift\n  shape box\n  on finished at emit up_done\n",
        );
        let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
        steps(&mut game, &mut p, 5);
        assert_eq!(y(&game), 0.0, "it waits for play-track");
        game.run(&Command::parse_line("play-track up").unwrap()).unwrap();
        steps(&mut game, &mut p, 30);
        assert_eq!(y(&game), 2.0, "half way at 0.5 s: linear");
        // A frame between two steps shows the in-between place, the world stays.
        game.blend_frame(0.5, p.time());
        let drawn = game.scene().objects.iter().find(|o| &*o.name == "lift").unwrap().position.y;
        assert!((drawn - 1.0 - 2.0 * 29.5 / 60.0).abs() < 1e-4, "{drawn}");
        assert_eq!(y(&game), 2.0);
        let events = steps(&mut game, &mut p, 40);
        assert_eq!(y(&game), 3.0, "it ends on its last key");
        assert!(events.iter().any(|e| e == "event up_done"), "{events:?}");
        game.run(&Command::parse_line("set object lift at 0 9 0").unwrap()).unwrap();
        steps(&mut game, &mut p, 2);
        assert_eq!(y(&game), 9.0, "an ended track leaves the object alone");
    }

    #[test]
    fn a_looping_playing_track_wraps_and_stops_where_it_is() {
        let mut game =
            world("track bob\n  moves lift\n  loop\n  playing\n  key 0 at 0 0 0\n  key 1 at 0 6 0\nobject lift\n  shape box\n");
        let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
        steps(&mut game, &mut p, 70);
        let at = y(&game);
        assert!((at - 1.0).abs() < 1e-5, "70 steps: 10 into its second round: {at}");
        game.run(&Command::parse_line("stop-track bob").unwrap()).unwrap();
        steps(&mut game, &mut p, 10);
        assert_eq!(y(&game), at, "stopped where it was");
    }
}
