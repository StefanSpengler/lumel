//! The one event table: every engine event the world sends, with the same
//! name and data for scene-file rules (`on EVENT COMMAND`) and script
//! handlers (`function on_EVENT(...)`). `scene_file::rules` reads it to
//! parse `on` lines, `game::schema` hands it to the script checker,
//! `lumel help scene` and `lumel help script` print it, and tests fail when
//! [`super::EventKind`], the rule parser or the help leave a row out.
//!
//! An event is about the scene or about one object ([`About`]); an `on`
//! line for an object event goes in that object's block. A few take a word
//! after their name that narrows them (`on finished at`, `on timer drop`,
//! `on track_finished intro`, `on scene_finished fog-density`). Two carry data
//! only code can use (`ui`, `value_changed`), so only scripts hear them.
//! Your own events (`emit NAME`) are not rows: a rule waits with
//! `on event NAME`, a script with `function on_NAME(...)`.
//!
//! Events that cost something to watch (`step`, `hit`, the `*_finished`
//! ones, `ui`) are sent only while a line or a handler waits for them
//! ([`Game::waits_for`]), so scenes without them pay nothing.

use super::Game;
use crate::script::host::Type;

/// Whom an event is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The scene: an `on` line anywhere; scripts: the scene's and every object's.
    Scene,
    /// One object: an `on` line in its block; scripts: its own, then the scene's.
    Object,
}

/// One engine event.
#[derive(Clone, Copy, Debug)]
pub struct EventInfo {
    pub name: &'static str,
    /// What a handler gets, in order (object events: the object, then the cause).
    pub args: &'static [(&'static str, Type)],
    pub about: About,
    /// The word an `on` line may write after the name to narrow it ("" none;
    /// `NAME` is required, `[...]` may be left out).
    pub narrow: &'static str,
    /// An `on` line may wait for it (else only scripts hear it).
    pub line: bool,
    /// An `on` line's command may name `other` (something caused it).
    pub other: bool,
    pub meaning: &'static str,
    /// An `on` line using it (or a handler, for script-only events).
    pub example: &'static str,
}

const OBJ: Type = Type::Object;

const fn event(
    name: &'static str,
    args: &'static [(&'static str, Type)],
    about: About,
    narrow: &'static str,
    meaning: &'static str,
    example: &'static str,
) -> EventInfo {
    EventInfo { name, args, about, narrow, line: true, other: false, meaning, example }
}

/// Every engine event, in help order.
pub const EVENTS: [EventInfo; 19] = [
    event("start", &[], About::Scene, "", "the scene began (its first step)", "on start start door"),
    event(
        "step",
        &[],
        About::Scene,
        "",
        "every step, 60 a second, before the timers (sent only while a line or a script waits for it)",
        "on step add scene sun-angle 0.1 0",
    ),
    event(
        "timer",
        &[("name", Type::Text)],
        About::Scene,
        "NAME",
        "the scene's timer NAME fired",
        "on timer clock destroy door",
    ),
    event(
        "touched",
        &[("object", OBJ), ("other", OBJ)],
        About::Object,
        "",
        "the player came into its box (again only after leaving it; other: nil, the player)",
        "on touched destroy door",
    ),
    event(
        "left",
        &[("object", OBJ), ("other", OBJ)],
        About::Object,
        "",
        "the player left its box (other: nil, the player)",
        "on left set object self visible on",
    ),
    event(
        "collected",
        &[("object", OBJ), ("other", OBJ)],
        About::Object,
        "",
        "the player collected it (it goes at the end of the step; other: nil, the player)",
        "on collected destroy door",
    ),
    EventInfo {
        other: true,
        ..event(
            "spawned",
            &[("object", OBJ), ("other", OBJ)],
            About::Object,
            "",
            "it was just made (other: the spawner, or the object whose rule or script made it)",
            "on spawned set object self spin 0 2 0",
        )
    },
    EventInfo {
        other: true,
        ..event(
            "destroyed",
            &[("object", OBJ), ("other", OBJ)],
            About::Object,
            "",
            "it goes at the end of this step (collected, removed or destroyed; other: who destroyed it)",
            "on destroyed spawn door at self",
        )
    },
    event(
        "finished",
        &[("object", OBJ), ("property", Type::Text)],
        About::Object,
        "[PROPERTY]",
        "a blend or a track of its PROPERTY (any, without one) ended",
        "on finished at set object self color 0 1 0",
    ),
    EventInfo {
        other: true,
        ..event(
            "hit",
            // Not `impulse`: that is a built-in, and a handler copied from the help must check.
            &[("object", OBJ), ("other", OBJ), ("strength", Type::Number)],
            About::Object,
            "",
            "it started touching another object (physics; sent to both; other: that one; strength: the impact's \
             impulse, newton seconds)",
            "on hit set object self color 1 0 0",
        )
    },
    event(
        "leaving",
        &[("to", Type::Text)],
        About::Scene,
        "",
        "this scene is about to go: the scene `to` replaces it at the end of this step (save here)",
        "on leaving set value left 1",
    ),
    event(
        "scene_loaded",
        &[("from", Type::Text)],
        About::Scene,
        "",
        "this scene was loaded by a switch from the scene `from` (after start)",
        "on scene_loaded set value arrived 1",
    ),
    event(
        "save_loaded",
        &[("version", Type::Number)],
        About::Scene,
        "",
        "a save of this version was loaded (after scene_loaded; upgrade old values here)",
        "on save_loaded emit restored",
    ),
    event(
        "respawned",
        &[("why", Type::Text)],
        About::Scene,
        "",
        "the player went back to its start (set player start moves it): why is \"killed\" (sent in the step \
         after the kill) or \"fell\" (below player-fall-limit)",
        "on respawned set scene fog-density 0.2",
    ),
    event(
        "track_finished",
        &[("track", Type::Text)],
        About::Scene,
        "[TRACK]",
        "a track (an object's, the scene's or a camera's) played to its end (a camera's: next step)",
        "on track_finished emit intro_done",
    ),
    event(
        "clip_finished",
        &[("object", OBJ), ("clip", Type::Text)],
        About::Object,
        "[CLIP]",
        "a clip that doesn't loop reached its end (heard at the next step's start)",
        "on clip_finished emit landed",
    ),
    event(
        "scene_finished",
        &[("property", Type::Text)],
        About::Scene,
        "[PROPERTY]",
        "a blend or a track of a scene property ended",
        "on scene_finished fog-density emit dark",
    ),
    EventInfo {
        line: false,
        ..event(
            "ui",
            &[("what", Type::Text), ("path", Type::Text), ("data", Type::Any)],
            About::Scene,
            "",
            "the UI did something: what is pressed, click, right-click, enter, leave, drag, drop, change, submit, \
             show, hide or focus; path the element (or screen); data a field's text, a drag's vec(dx, dy, 0), else \
             nil (scripts only)",
            "function on_ui(what, path, data)",
        )
    },
    EventInfo {
        line: false,
        ..event(
            "value_changed",
            &[("name", Type::Text), ("text", Type::Text), ("path", Type::Text)],
            About::Scene,
            "",
            "a text field changed the named value it edits (heard at the next step's start; scripts only)",
            "function on_value_changed(name, text, path)",
        )
    },
];

/// The row of the event called `name`.
pub fn info(name: &str) -> Option<&'static EventInfo> {
    EVENTS.iter().find(|e| e.name == name)
}

/// `name`'s bit in a set of events (0 for no such event).
pub fn bit(name: &str) -> u32 {
    EVENTS.iter().position(|e| e.name == name).map_or(0, |i| 1 << i)
}

impl Game {
    /// Whether a scene-file line or a script waits for the event `name` now.
    pub(super) fn waits_for(&self, name: &str) -> bool {
        self.rules.heard & bit(name) != 0
    }

    /// Works out which events something waits for: the scene file's `on`
    /// lines (`lines`, a set of [`bit`]s) and the events the scripts handle.
    pub(super) fn listen_for(&mut self, lines: u32, handles: impl Fn(&str) -> bool) {
        let handled = EVENTS.iter().filter(|e| handles(e.name));
        self.rules.line_events = lines;
        self.rules.heard = handled.fold(lines, |set, e| set | bit(e.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::command::{ObjectValue, SceneValue};
    use crate::game::EventKind;

    #[test]
    fn every_event_the_world_sends_has_one_row_in_order() {
        let kinds = [
            EventKind::Start,
            EventKind::Step,
            EventKind::Timer("t".into()),
            EventKind::Touched,
            EventKind::Left,
            EventKind::Collected,
            EventKind::Spawned,
            EventKind::Destroyed,
            EventKind::Finished(ObjectValue::At),
            EventKind::Hit(1.0),
            EventKind::Leaving("a".into()),
            EventKind::SceneLoaded("a".into()),
            EventKind::SaveLoaded(1),
            EventKind::Respawned("fell".into()),
            EventKind::TrackFinished("t".into()),
            EventKind::ClipFinished("walk".into()),
            EventKind::SceneFinished(SceneValue::SunAngle),
            EventKind::Ui,
            EventKind::ValueChanged,
        ];
        let names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
        let rows: Vec<&str> = EVENTS.iter().map(|e| e.name).collect();
        assert_eq!(names, rows);
        assert_eq!(EventKind::Custom("open".into()).name(), "open");
        assert!(EVENTS.len() < 32, "a set of events is a u32");
    }

    #[test]
    fn rules_wait_for_exactly_the_events_the_table_lets_them() {
        for e in &EVENTS {
            let narrow = match e.narrow {
                "" => "",
                "NAME" => "clock ",
                _ => "",
            };
            let words = format!("{} {narrow}emit x", e.name);
            let words: Vec<&str> = words.split(' ').collect();
            let read = crate::scene_file::rule(&words);
            match e.line {
                true => assert_eq!(read.map(|r| r.when.name().to_string()).ok().as_deref(), Some(e.name)),
                false => assert!(read.is_err(), "{}: scripts only", e.name),
            }
        }
    }
}
