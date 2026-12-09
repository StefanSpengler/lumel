//! The world's one clock and what an agent asks of it: stepping to a time,
//! what each step changed, and checks every step must pass.
//!
//! - **One clock.** The world's time is its step count (60 a second). A
//!   picture, `inspect` or `doctor` at `--time T` runs the real step
//!   ([`Game::run_to`]: scripts, rules, channels, tracks, physics, clips) for
//!   `round(T * 60)` steps from the start with no input, then looks; nothing
//!   poses or places the world from a second time source.
//! - **What changed.** With [`Game::trace_changes`] on, every property a
//!   step set (an object's or the scene's, by a channel, a rule, a script or
//!   a command) is noted once per step, at most [`MAX_CHANGES`] (then how
//!   many more sets), and [`Game::changes`] names them ("lift at", "scene
//!   sun-angle"); `play --trace` writes them beside the step's events. Off,
//!   it costs one flag test per set. What moves itself (physics bodies,
//!   movers, spinners) is not a set, so it is not listed.
//! - **Every-step checks.** [`Game::broken`] says what is wrong with the
//!   world now, if anything: a live object with a number that is not a
//!   number, a channel list out of order or holding a key twice, a channel
//!   or a playing track whose object is gone. `play` checks it after every
//!   step (and `always` lines in a run file add the game's own), `run_to`
//!   names the first step it fails at, and tests run every example scene
//!   through it.

use super::channels::{Source, Target};
use super::Game;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

/// Most properties one step's trace lists (then a count of the rest).
pub const MAX_CHANGES: usize = 64;

impl Game {
    /// Steps the world from where it is to `time` seconds from its start
    /// (whole steps, no input), checking [`Game::broken`] after each: the
    /// first step that broke it, and what, if one did.
    pub fn run_to(&mut self, player: &mut Player, time: f32) -> Option<(u64, String)> {
        let steps = (time.max(0.0) * crate::control::STEPS_PER_SECOND as f32).round() as u64;
        let mut settings = RenderSettings::default();
        let mut first = None;
        self.start(player);
        while self.steps < self.born() + steps {
            super::advance(player, self, &Input::default(), &mut settings);
            if first.is_none() {
                first = self.broken().map(|what| (self.steps, what));
            }
        }
        first
    }

    /// Notes the properties each step sets from now on (`on`), or stops.
    pub fn trace_changes(&mut self, on: bool) {
        self.rules.tracing = on;
        self.rules.changes.clear();
    }

    /// A set of `what` in this step, for the trace.
    pub(super) fn note_change(&mut self, what: Target) {
        let r = &mut self.rules;
        if !r.tracing || r.changes.contains(&what) {
            return;
        }
        match r.changes.len() < MAX_CHANGES {
            true => r.changes.push(what),
            false => r.more_changes += 1,
        }
    }

    /// A new step's trace starts empty.
    pub(super) fn clear_changes(&mut self) {
        if self.rules.tracing {
            self.rules.changes.clear();
            self.rules.more_changes = 0;
        }
    }

    /// What the last step set ("lift at", "scene sun-angle", "+3 more"), in the order it set them.
    pub fn changes(&self) -> Vec<String> {
        let name = |slot: u32| self.slot_name(slot).unwrap_or("(gone)");
        let mut out: Vec<String> = self
            .rules
            .changes
            .iter()
            .map(|c| match *c {
                Target::Object(slot, p) => format!("{} {}", name(slot), p.name()),
                Target::Scene(p) => format!("scene {}", p.name()),
                Target::Clip(slot, clip, which) => {
                    format!("{} clip {clip} {}", name(slot), if which == 0 { "weight" } else { "speed" })
                }
            })
            .collect();
        if self.rules.more_changes > 0 {
            // Sets past the cap, not checked for repeats (a property set twice counts twice).
            out.push(format!("+{} more sets", self.rules.more_changes));
        }
        out
    }

    /// What is wrong with the world now, if anything (the module notes list the checks).
    pub fn broken(&self) -> Option<String> {
        for (_, t) in self.things() {
            let Some(o) = &t.object else { continue };
            let finite = |v: crate::math::Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
            if ![o.position, o.rotation, o.scale, o.spin, o.material.color].into_iter().all(finite) {
                return Some(format!("'{}' has a number that is not a number (NaN or infinite)", t.name));
            }
        }
        let channels = &self.rules.channels;
        if let Some(w) = channels.windows(2).find(|w| w[0].target >= w[1].target) {
            return Some(format!("two channels move {:?} (or they are out of order)", w[1].target));
        }
        for c in channels {
            if c.owner.is_some_and(|id| self.get(id).is_none()) {
                return Some(format!("a channel moves {:?} of an object that is gone", c.target));
            }
            if let Source::Track { track, .. } = c.source {
                if !self.rules.tracks.get(track as usize).is_some_and(|t| t.start.is_some()) {
                    return Some(format!("a channel follows track {track}, which isn't playing"));
                }
            }
        }
        None
    }

    /// Whether a track keying its light, a rule, a script or a binding may
    /// change object `name`'s light while the game runs (so its light at the
    /// start is not the last word).
    pub fn may_change_light(&self, name: &str) -> bool {
        use crate::scene_file::track::TrackProp;
        let named = |n: &str| n.eq_ignore_ascii_case(name);
        let light = |p: TrackProp| matches!(p, TrackProp::Object(p) if matches!(super::props::row(p).set, super::props::Setter::Light(_)));
        let tracked = self
            .rules
            .tracks
            .iter()
            .any(|t| t.rig.object.as_deref().is_some_and(named) && t.rig.curves.iter().any(|c| light(c.prop)));
        let ruled = self.moved_by_rules().iter().any(|n| named(n));
        let scripted = self.find(name).and_then(|id| self.get(id)).is_some_and(|t| t.script.is_some());
        // A scene's script may change any object it names.
        let quoted = format!("\"{name}\"");
        let scene_script = self.script_files().iter().any(|(_, path)| {
            std::fs::read_to_string(path)
                .is_ok_and(|text| text.to_ascii_lowercase().contains(&quoted.to_ascii_lowercase()))
        });
        tracked || ruled || scripted || scene_script
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::Vec3;
    use std::path::Path;

    fn scene(path: &Path) -> Option<Game> {
        let text = std::fs::read_to_string(path).ok()?;
        let (scene_file, problems) = crate::scene_file::parse(&text);
        if problems.iter().any(|p| p.error) {
            return None;
        }
        Game::from_scene_file(&scene_file, path.parent()?).ok()
    }

    #[test]
    fn every_example_scene_runs_three_seconds_without_breaking_a_check() {
        let mut ran = 0;
        for entry in std::fs::read_dir("scenes").unwrap() {
            let path = entry.unwrap().path();
            if !path.extension().is_some_and(|e| e == "scene") {
                continue;
            }
            let Some(mut game) = scene(&path) else { continue };
            let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.6, 8.0)), 0.0, false);
            let broke = game.run_to(&mut player, 3.0);
            assert_eq!(broke, None, "{}", path.display());
            assert_eq!(game.steps(), 180, "{}", path.display());
            ran += 1;
        }
        assert!(ran > 20, "{ran} scenes");
    }

    #[test]
    fn a_broken_number_is_named_at_the_first_step_it_breaks() {
        let text = "lumel scene 1\nstart 0 1 50 0 0\nobject a\n  shape box\n";
        let (scene_file, _) = crate::scene_file::parse(text);
        let mut game = Game::from_scene_file(&scene_file, Path::new(".")).unwrap();
        let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
        assert_eq!(game.run_to(&mut player, 0.5), None);
        let a = game.find("a").unwrap();
        game.get_mut(a).unwrap().object.as_mut().unwrap().position.x = f32::NAN;
        let (step, what) = game.run_to(&mut player, 1.0).expect("it broke");
        assert_eq!(step, 31, "the first step after");
        assert!(what.contains("'a'"), "{what}");
    }

    #[test]
    fn the_trace_names_what_each_step_set_and_stays_capped() {
        let mut lines = String::from("lumel scene 1\nstart 0 1 50 0 0\n");
        for i in 0..100 {
            lines += &format!("object b{i}\n  shape box\n  on start set object self at 0 {i} 0 1\n");
        }
        let (scene_file, _) = crate::scene_file::parse(&lines);
        let mut game = Game::from_scene_file(&scene_file, Path::new(".")).unwrap();
        game.trace_changes(true);
        let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
        game.run_to(&mut player, 2.0 / 60.0);
        let changes = game.changes();
        assert_eq!(changes.len(), MAX_CHANGES + 1, "{changes:?}");
        assert_eq!(changes[0], "b0 at");
        assert_eq!(changes[MAX_CHANGES], format!("+{} more sets", 100 - MAX_CHANGES));
        game.run_to(&mut player, 3.0);
        assert!(game.changes().is_empty(), "nothing set once every blend ended");
        assert!(game.rules.changes.capacity() <= MAX_CHANGES);
    }
}
