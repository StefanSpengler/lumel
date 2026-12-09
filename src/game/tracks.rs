//! Object and scene tracks: `track` blocks with a `moves NAME` or `scene`
//! line (`scene_file::track`), keyframes on an object's or the scene's
//! properties, played from the world's step count. A track is a clock
//! (start step, seconds in, speed) and its curves; while it plays, each
//! curve is a channel (`channels.rs`) that reads the curve at the track's
//! seconds, so tracks, `set` with seconds and scripts move values one way:
//! one channel per property, the newest takes it over, each sends its
//! `finished` at its end. A `loop` track wraps around; another ends on its
//! last keys. `play-track` starts one from its beginning (a `playing` line:
//! from step 0) and takes its properties back, `stop-track` leaves its
//! values where they are. An object that is gone stops its track. Any track
//! that ends (not a stopped one) sends `track_finished(NAME)`; a camera
//! track's end is heard at the next step's start (camera tracks play in
//! `camera_set.rs`).

use super::channels::{Channel, Source, Target};
use super::rules::EventKind;
use super::Game;
use crate::control::STEPS_PER_SECOND;
use crate::scene_file::track::TrackProp;
use crate::scene_file::TrackRig;

/// One object or scene track and its clock.
#[derive(Clone, Debug)]
pub(super) struct ObjectTrack {
    pub(super) rig: TrackRig,
    /// The world step it started at, while it plays.
    pub(super) start: Option<u64>,
    /// Seconds into it at `start` (a script's `set_track(T, "time")` moves it), and how fast it plays.
    offset: f32,
    speed: f32,
    /// Its curves have their channels (since it last started).
    bound: bool,
    /// The object it moves, found when it started (an object's track).
    owner: Option<super::ObjectId>,
}

impl ObjectTrack {
    /// Seconds into the track at world step `step` (plus `fraction` of the
    /// next), and whether it has ended there.
    pub(super) fn seconds(&self, start: u64, step: f32) -> (f32, bool) {
        let seconds = self.offset + (step - start as f32).max(0.0) / STEPS_PER_SECOND as f32 * self.speed;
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
    let track = |rig: TrackRig| ObjectTrack {
        start: rig.playing.then_some(0),
        rig,
        offset: 0.0,
        speed: 1.0,
        bound: false,
        owner: None,
    };
    rigs.map(track).collect()
}

/// The fastest a script plays a track (`set_track(T, "speed", N)`).
pub const MAX_TRACK_SPEED: f64 = 10.0;

impl Game {
    fn track_index(&self, name: &str) -> Option<usize> {
        self.rules.tracks.iter().position(|t| t.rig.name.eq_ignore_ascii_case(name))
    }

    /// Starts (`play`) or stops the object track `name`; false if the scene has no object track so called.
    pub(super) fn run_object_track(&mut self, name: &str, play: bool) -> bool {
        let steps = self.steps;
        let Some(i) = self.track_index(name) else { return false };
        self.unbind_track(i);
        let t = &mut self.rules.tracks[i];
        // Stopped, its time stays where it stopped (`get_track`); played, it starts from 0.
        t.offset = match (play, t.start) {
            (false, Some(s)) => t.seconds(s, steps as f32).0,
            (false, None) => t.offset,
            (true, _) => 0.0,
        };
        t.start = play.then_some(steps);
        // Its properties are its from now: a later set in this step takes one back.
        self.bind_track(i);
        true
    }

    /// Object or scene track `name`'s property for `get_track` (`None`: no such track).
    pub(super) fn object_track_get(&self, name: &str, prop: &str) -> Option<crate::script::Value> {
        use crate::script::Value as V;
        let t = &self.rules.tracks[self.track_index(name)?];
        // Kept in f32: read back to a millionth, so 0.1 reads 0.1.
        let n = |x: f32| V::Num((x as f64 * 1e6).round() / 1e6);
        Some(match prop {
            "playing" => V::Bool(t.start.is_some()),
            "time" => n(t.start.map_or(t.offset, |s| t.seconds(s, self.steps as f32).0)),
            "speed" => n(t.speed),
            _ => n(t.rig.length),
        })
    }

    /// Moves object or scene track `name` to `seconds` in (it must play), or sets its speed.
    pub(super) fn object_track_set(&mut self, name: &str, prop: &str, n: f64) -> Result<(), String> {
        let steps = self.steps;
        let i = self.track_index(name).ok_or_else(|| format!("there is no track called '{name}' in this scene"))?;
        let t = &mut self.rules.tracks[i];
        let now = t.start.map(|s| t.seconds(s, steps as f32).0);
        match prop {
            "time" => {
                if !(0.0..=t.rig.length as f64).contains(&n) {
                    return Err(format!(
                        "track {name} is {} seconds long, so its time goes 0 to that, not {n}",
                        t.rig.length
                    ));
                }
                let Some(_) = now else { return Err(format!("track {name} isn't playing (play_track starts it)")) };
                (t.start, t.offset) = (Some(steps), n as f32);
            }
            _ => {
                if !(0.0..=MAX_TRACK_SPEED).contains(&n) {
                    return Err(format!("a track's speed goes 0 to {MAX_TRACK_SPEED}, not {n}"));
                }
                if let Some(seconds) = now {
                    (t.start, t.offset) = (Some(steps), seconds);
                }
                t.speed = n as f32;
            }
        }
        Ok(())
    }

    /// Object or scene track `i`'s name (its index in [`Source::Track`]).
    pub fn track_name(&self, i: usize) -> &str {
        self.rules.tracks.get(i).map_or("?", |t| t.rig.name.as_str())
    }

    /// Every object and scene track's name, in file order.
    pub(super) fn object_track_names(&self) -> Vec<String> {
        self.rules.tracks.iter().map(|t| t.rig.name.clone()).collect()
    }

    /// Whether the object or scene track `name` plays now (`None`: the scene has no such track).
    pub(super) fn object_track_playing(&self, name: &str) -> Option<bool> {
        self.track_index(name).map(|i| self.rules.tracks[i].start.is_some())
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

    /// Gives every track that started since the last step a channel per
    /// curve (taking those properties over); a track whose object is gone stops.
    pub(super) fn bind_tracks(&mut self) {
        for i in 0..self.rules.tracks.len() {
            self.bind_track(i);
        }
    }

    /// [`Game::bind_tracks`] for track `i`.
    fn bind_track(&mut self, i: usize) {
        {
            let t = &self.rules.tracks[i];
            if t.bound || t.start.is_none() {
                return;
            }
            let owner = match &t.rig.object {
                Some(name) => match self.find(name) {
                    Some(id) => Some(id),
                    None => {
                        self.rules.tracks[i].start = None;
                        return;
                    }
                },
                None => None,
            };
            (self.rules.tracks[i].bound, self.rules.tracks[i].owner) = (true, owner);
        }
        let owner = self.rules.tracks[i].owner;
        for c in 0..self.rules.tracks[i].rig.curves.len() {
            let target = match (self.rules.tracks[i].rig.curves[c].prop, owner) {
                (TrackProp::Object(p), Some(id)) => Target::Object(id.index, p),
                (TrackProp::Scene(p), _) => Target::Scene(p),
                _ => continue,
            };
            let source = Source::Track { track: i as u16, curve: c as u16, key: u32::MAX };
            self.put_channel(Channel { target, owner, source });
        }
    }

    /// Ends track `i`'s channels (stopped or started again).
    fn unbind_track(&mut self, i: usize) {
        let ours = |c: &Channel| matches!(c.source, Source::Track { track, .. } if track as usize == i);
        self.rules.channels.retain(|c| !ours(c));
        self.rules.tracks[i].bound = false;
    }

    /// After the channels moved: tracks played to their end stop and send
    /// `track_finished` while something handles it; one whose object is gone stops.
    pub(super) fn end_tracks(&mut self) {
        let now = self.steps as f32;
        for i in 0..self.rules.tracks.len() {
            let t = &self.rules.tracks[i];
            let Some(start) = t.start else { continue };
            let gone = t.owner.is_some_and(|id| self.get(id).is_none());
            let ended = t.seconds(start, now).1;
            if !ended && !gone {
                continue;
            }
            self.unbind_track(i);
            let t = &mut self.rules.tracks[i];
            t.start = None;
            if !ended {
                continue;
            }
            t.offset = t.rig.length;
            if self.waits_for("track_finished") {
                let name = self.rules.tracks[i].rig.name.clone();
                self.emit(EventKind::TrackFinished(name), None, None);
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

    #[test]
    fn switches_and_names_change_at_their_keys_and_a_set_takes_a_property_over() {
        let mut game = world(
            "track blink\n  moves lift\n  playing\n  key 0 visible on\n  key 0.5 visible off\n  key 1 visible on\n  \
             key 0 at 0 0 0\n  key 1 at 0 6 0 in-out\nobject lift\n  shape box\n",
        );
        let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
        let visible = |g: &Game| g.property(g.find("lift").unwrap(), ObjectValue::Visible).unwrap();
        steps(&mut game, &mut p, 29);
        assert_eq!(visible(&game), Value::Switch(true));
        steps(&mut game, &mut p, 1);
        assert_eq!(visible(&game), Value::Switch(false), "off at its key, 0.5 s");
        assert!((y(&game) - 3.0).abs() < 1e-5, "in-out: half way at half time: {}", y(&game));
        game.run(&Command::parse_line("set object lift at 0 -4 0 0.5").unwrap()).unwrap();
        steps(&mut game, &mut p, 30);
        assert_eq!(y(&game), -4.0, "the set took at over from the track");
        assert_eq!(visible(&game), Value::Switch(true), "the track still moves the rest");
    }
}
