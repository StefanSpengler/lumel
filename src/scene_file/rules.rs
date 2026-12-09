//! Rules in scene files: `on EVENT COMMAND` lines (inside an object block,
//! about that object; above the first object, about the scene) and `timer`
//! lines. This file owns their text: reading (every problem with its line
//! and fix), writing back the same bytes, and the checks across the file
//! (names, timers, `self` and `other`). The commands are the shared ones of
//! `control::command` (the same lines bindings, UI actions and play scripts
//! run); what they do while the game runs is `game::rules`.
//!
//! ```text
//! timer NAME SECONDS [repeat]          fires SECONDS after the start (and every SECONDS with repeat)
//! on EVENT [NARROW] COMMAND            when the engine event EVENT comes (the table: `game::events`)
//! on event NAME COMMAND                when an `emit NAME` command (or a script, or the Rust API) sends NAME
//! ```
//!
//! The events, what each is about, and the word that narrows one (`on
//! timer drop`, `on finished at`, `on track_finished intro`) are the one
//! event table scripts use too (`game::events`): an object's event goes in
//! its block. In a command, NAME may be `self` (the object the line is in,
//! or the copy that was just spawned) or `other` (the object that caused
//! the event: the spawner of a spawned copy, the object whose command
//! destroyed this one, the one it hit, the sender of an event).

use super::values::{bad, Bad};
use super::{Property, SceneFile};
use crate::control::command::{Command, ObjectValue, SceneValue, KEYWORDS};
use crate::game::events::{self, About};

/// Longest timer, in seconds.
pub const MAX_SECONDS: f32 = 3600.0;

/// What a rule waits for: an engine event (`game::events`), narrowed where
/// the table says it can be, or the game's own event.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    Start,
    Step,
    Touched,
    Left,
    Collected,
    Spawned,
    Destroyed,
    /// A blend or a track ended (of this property only, if given).
    Finished(Option<ObjectValue>),
    Timer(String),
    Event(String),
    /// It started touching another object (physics): `other` is that one.
    Hit,
    Leaving,
    SceneLoaded,
    SaveLoaded,
    Respawned,
    /// A track ended (this one only, if named).
    TrackFinished(Option<String>),
    /// A clip ended (this one only, if named).
    ClipFinished(Option<String>),
    /// A blend or a track of a scene property ended (of this one only, if given).
    SceneFinished(Option<SceneValue>),
}

/// `on WHEN COMMAND`.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub when: When,
    pub command: Command,
}

/// `timer NAME SECONDS [repeat]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    pub name: String,
    pub seconds: f32,
    pub repeat: bool,
}

impl Timer {
    /// Steps from the start to its first firing, and between firings (at least 1).
    pub fn steps(&self) -> u64 {
        ((self.seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64).max(1)
    }
}

fn wrong(keyword: &str, form: &str) -> Bad {
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {form}"))
}

/// Reads the words after `on`: the event, then the command.
pub fn rule(args: &[&str]) -> Result<Rule, Bad> {
    let form = "on EVENT COMMAND";
    let Some((event, rest)) = args.split_first() else { return Err(wrong("on", form)) };
    let named = |what: &str| match rest {
        [name, rest @ ..] => Ok((name.to_string(), rest)),
        [] => Err(wrong("on", &format!("on {what} NAME COMMAND"))),
    };
    // A narrowing word, when the next one is not a command.
    let narrowed = match rest {
        [w, after @ ..] if !KEYWORDS.iter().any(|c| c.eq_ignore_ascii_case(w)) => Some((*w, after)),
        _ => None,
    };
    let name = event.to_ascii_lowercase();
    let (when, rest) = match name.as_str() {
        "event" => named("event").map(|(n, rest)| (When::Event(n), rest))?,
        "timer" => named("timer").map(|(n, rest)| (When::Timer(n), rest))?,
        "finished" => match narrowed {
            Some((p, rest)) => {
                let prop = ObjectValue::from_name(p).ok_or_else(|| {
                    bad("unknown_property", format!("objects have no property '{p}'"), ObjectValue::did_you_mean(p))
                })?;
                (When::Finished(Some(prop)), rest)
            }
            None => (When::Finished(None), rest),
        },
        "scene_finished" => match narrowed {
            Some((p, rest)) => {
                let prop = SceneValue::from_name(p).ok_or_else(|| {
                    let names: Vec<&str> = SceneValue::ALL.iter().map(|p| p.name()).collect();
                    let what = format!("the scene has no property '{p}'");
                    bad("unknown_property", what, format!("use one of: {}", names.join(", ")))
                })?;
                (When::SceneFinished(Some(prop)), rest)
            }
            None => (When::SceneFinished(None), rest),
        },
        "track_finished" => match narrowed {
            Some((t, rest)) => (When::TrackFinished(Some(t.to_string())), rest),
            None => (When::TrackFinished(None), rest),
        },
        "clip_finished" => match narrowed {
            Some((c, rest)) => (When::ClipFinished(Some(c.to_string())), rest),
            None => (When::ClipFinished(None), rest),
        },
        other => match When::plain(other) {
            Some(when) => (when, rest),
            None => {
                let what = format!("'{other}' is not an event an on line can wait for");
                let names: Vec<String> = events::EVENTS
                    .iter()
                    .filter(|e| e.line)
                    .map(|e| if e.narrow.is_empty() { e.name.into() } else { format!("{} {}", e.name, e.narrow) })
                    .collect();
                let fix = format!("use {} or event NAME (ui and value_changed: scripts only)", names.join(", "));
                return Err(bad("syntax", what, fix));
            }
        },
    };
    let Some((keyword, args)) = rest.split_first() else {
        return Err(bad(
            "syntax",
            "this on line has no command",
            "write a command after the event, like on touched destroy self",
        ));
    };
    Ok(Rule { when, command: Command::parse(keyword, args)? })
}

/// Reads the words after `timer`.
pub fn timer(args: &[&str]) -> Result<Timer, Bad> {
    let form = "timer NAME SECONDS [repeat]";
    let (name, s, repeat) = match args {
        [name, s] => (name, s, false),
        [name, s, r] if r.eq_ignore_ascii_case("repeat") => (name, s, true),
        _ => return Err(wrong("timer", form)),
    };
    let v = super::values::number(s)?;
    let seconds = super::values::limit(v, v > 0.0 && v <= MAX_SECONDS, "a timer", "above 0 and at most 3600")?;
    Ok(Timer { name: name.to_string(), seconds, repeat })
}

impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            When::Finished(Some(p)) => write!(f, "finished {}", p.name()),
            When::SceneFinished(Some(p)) => write!(f, "scene_finished {}", p.name()),
            When::TrackFinished(Some(n)) | When::ClipFinished(Some(n)) | When::Timer(n) | When::Event(n) => {
                write!(f, "{} {n}", self.name())
            }
            _ => write!(f, "{}", self.name()),
        }
    }
}

impl std::fmt::Display for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} {}", self.when, self.command)
    }
}

impl Timer {
    /// The words after `timer`.
    pub fn text(&self) -> String {
        format!("{} {}{}", self.name, super::write::number(self.seconds), if self.repeat { " repeat" } else { "" })
    }
}

impl When {
    /// The event of a name the table lists that takes no narrowing word.
    fn plain(name: &str) -> Option<When> {
        Some(match name {
            "start" => When::Start,
            "step" => When::Step,
            "touched" => When::Touched,
            "left" => When::Left,
            "collected" => When::Collected,
            "spawned" => When::Spawned,
            "destroyed" => When::Destroyed,
            "hit" => When::Hit,
            "leaving" => When::Leaving,
            "scene_loaded" => When::SceneLoaded,
            "save_loaded" => When::SaveLoaded,
            "respawned" => When::Respawned,
            _ => return None,
        })
    }

    /// The event's name, as the table (`game::events`) and scripts write it
    /// (`event` for the game's own events).
    pub fn name(&self) -> &'static str {
        match self {
            When::Start => "start",
            When::Step => "step",
            When::Touched => "touched",
            When::Left => "left",
            When::Collected => "collected",
            When::Spawned => "spawned",
            When::Destroyed => "destroyed",
            When::Finished(_) => "finished",
            When::Timer(_) => "timer",
            When::Event(_) => "event",
            When::Hit => "hit",
            When::Leaving => "leaving",
            When::SceneLoaded => "scene_loaded",
            When::SaveLoaded => "save_loaded",
            When::Respawned => "respawned",
            When::TrackFinished(_) => "track_finished",
            When::ClipFinished(_) => "clip_finished",
            When::SceneFinished(_) => "scene_finished",
        }
    }

    /// Whether it needs the player's touches watched (touched, left).
    pub fn touches(&self) -> bool {
        matches!(self, When::Touched | When::Left)
    }

    /// Whether the event can have an `other` (an object that caused it).
    fn has_other(&self) -> bool {
        matches!(self, When::Event(_)) || events::info(self.name()).is_some_and(|e| e.other)
    }

    /// Whether it is about one object (so the line goes in that object's block).
    fn about_an_object(&self) -> bool {
        events::info(self.name()).is_some_and(|e| e.about == About::Object)
    }
}

/// Every rule of the scene: (the object whose block it is in, its line, the rule), file order.
fn all(scene_file: &SceneFile) -> impl Iterator<Item = (Option<&str>, usize, &Rule)> {
    let file = scene_file.rules.iter().map(|r| (None, r.line, &r.value));
    file.chain(scene_file.objects.iter().flat_map(|o| {
        o.properties.iter().filter_map(move |p| match &p.value {
            Property::On(rule) => Some((Some(o.name.as_str()), p.line, rule)),
            _ => None,
        })
    }))
}

/// Every command in the file (each rule's, touch's and binding's) with its line.
fn commands(scene_file: &SceneFile) -> impl Iterator<Item = (usize, &Command)> {
    let rules = all(scene_file).map(|(_, line, r)| (line, &r.command));
    let touches = scene_file.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        Property::Do(c) => Some((p.line, c)),
        _ => None,
    });
    let binds = scene_file.binds.iter().filter_map(|b| match &b.value.action {
        crate::control::bind::BindAction::Command(c) => Some((b.line, c)),
        _ => None,
    });
    rules.chain(touches).chain(binds)
}

/// Whether a `spawn` command (a rule's, a touch's or a binding's) copies the object called `name`.
pub(super) fn spawns(scene_file: &SceneFile, name: &str) -> bool {
    commands(scene_file)
        .any(|(_, c)| matches!(c, Command::Spawn { template, .. } if template.eq_ignore_ascii_case(name)))
}

/// The checks across the file: timers, `self` and `other` where the event
/// has none, what each rule's command names (`camera::command_problems`),
/// and templates both a spawner and a spawn copy.
pub(super) fn problems(scene_file: &SceneFile, names: &super::Names) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, t) in scene_file.timers.iter().enumerate() {
        if let Some(first) = scene_file.timers[..i].iter().find(|o| o.value.name.eq_ignore_ascii_case(&t.value.name)) {
            let what = format!("two timers are called '{}' (the other is on line {})", t.value.name, first.line);
            found.push((t.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
    }
    let mut used = Vec::new();
    for (owner, line, rule) in all(scene_file) {
        if let When::Timer(name) = &rule.when {
            used.push(name.to_ascii_lowercase());
            if !scene_file.timers.iter().any(|t| t.value.name.eq_ignore_ascii_case(name)) {
                let what = format!("on timer names '{name}', but no timer line has that name");
                found.push((
                    line,
                    bad("missing_timer", what, format!("add 'timer {name} SECONDS' above the first object")),
                    true,
                ));
            }
        }
        let selves = Selves { this: owner.is_some(), other: rule.when.has_other() };
        let named = super::camera::command_problems(scene_file, names, &rule.command, selves);
        found.extend(named.into_iter().map(|(b, error)| (line, b, error)));
        if owner.is_none() && rule.when.about_an_object() {
            let what = format!("on {} is about one object, but this line is above the objects", rule.when);
            found.push((line, bad("syntax", what, "move it into the object's block"), true));
        }
    }
    for (line, command) in commands(scene_file) {
        if let Command::Spawn { template: name, .. } = command {
            if let Some(s) = names.spawners(name).first().map(|&i| &scene_file.objects[i]) {
                let what =
                    format!("'{}' and this spawn both copy '{name}', so their copies get the same names", s.name);
                let fix = "give the spawn its own template (copy the template object under a new name)";
                found.push((line, bad("shared_template", what, fix), false));
            }
        }
    }
    for t in &scene_file.timers {
        // A script's on_timer may use it.
        if !scene_file.has_scripts() && !used.contains(&t.value.name.to_ascii_lowercase()) {
            let what = format!("timer '{}' has no on timer line, so it does nothing", t.value.name);
            found.push((
                t.line,
                bad("unused_timer", what, format!("add 'on timer {} COMMAND' or remove it", t.value.name)),
                false,
            ));
        }
    }
    found
}

/// Whether a command's `self` and `other` name something where it is written.
#[derive(Clone, Copy, Debug)]
pub(super) struct Selves {
    /// `self`: in an object's block (its rules, or a command touching it runs).
    pub this: bool,
    /// `other`: in a rule whose event has a cause.
    pub other: bool,
}

impl Selves {
    /// The problem with `name` here, if it is `self` or `other` and means nothing.
    pub(super) fn problem(self, name: &str, command: &Command) -> Option<Bad> {
        if name.eq_ignore_ascii_case("self") && !self.this {
            let what = format!("'self' in '{command}' is no object here");
            Some(bad("syntax", what, "name the object, or move the line into its block"))
        } else if name.eq_ignore_ascii_case("other") && !self.other {
            let what = format!("'other' in '{command}': nothing here has another object");
            Some(bad("syntax", what, "use other only in on spawned, destroyed, hit or event NAME lines"))
        } else {
            None
        }
    }

    /// Whether `name` is `self` or `other` (checked by [`Selves::problem`], not as an object's name).
    pub(super) fn is_one(name: &str) -> bool {
        name.eq_ignore_ascii_case("self") || name.eq_ignore_ascii_case("other")
    }
}
