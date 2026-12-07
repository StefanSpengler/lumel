//! Rules in level files: `on EVENT COMMAND` lines (inside an object block,
//! about that object; above the first object, about the level), `timer`
//! lines, and the commands both run. This file owns their text: reading
//! (every problem with its line and fix), writing back the same bytes, and
//! the checks across the file (names, timers, `self` and `other`). What a
//! command does while the game runs is `game::rules`; the property names
//! and values come from the one table, `game::props`.
//!
//! ```text
//! timer NAME SECONDS [repeat]          fires SECONDS after the start (and every SECONDS with repeat)
//! on start COMMAND                     when the level begins (its first step)
//! on timer NAME COMMAND                when the timer NAME fires
//! on event NAME COMMAND                when an `emit NAME` command (or the Rust API) sends NAME
//! (inside an object, also:)
//! on touched|left|collected|spawned|destroyed COMMAND
//! on finished [PROPERTY] COMMAND       a tween of its PROPERTY (any, without one) ended
//!
//! set object NAME PROPERTY VALUE [SECONDS [EASE]]   EASE: linear (default), smooth, in, out
//! spawn TEMPLATE [at X Y Z | at NAME]  destroy NAME   remove NAME
//! attach NAME to PARENT   detach NAME   start NAME   stop NAME   camera CAMERA   emit NAME
//! ```
//!
//! NAME may be `self` (the object the line is in, or the copy that was just
//! spawned) or `other` (the object that caused the event: the spawner of a
//! spawned copy, the object whose command destroyed this one, the sender of
//! an event). A `set object` name ends at the first word that is a property
//! name, so object names that commands use can't contain one (`check` says
//! when a name then finds no object).

use super::values::{bad, Bad};
use super::{Level, Property};
use crate::game::props::{self, Value, PROPS};
use crate::game::Ease;
use crate::math::Vec3;

/// Longest tween and longest timer, in seconds.
pub const MAX_SECONDS: f32 = 3600.0;

/// An object a command names.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// `self`: the object the rule belongs to (the event is about it).
    This,
    /// `other`: the object that caused the event.
    Other,
    Named(String),
}

impl Target {
    fn read(words: &[&str]) -> Target {
        match words {
            [w] if w.eq_ignore_ascii_case("self") => Target::This,
            [w] if w.eq_ignore_ascii_case("other") => Target::Other,
            _ => Target::Named(words.join(" ")),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Target::This => "self",
            Target::Other => "other",
            Target::Named(name) => name,
        }
    }
}

/// Where `spawn` puts a copy.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Point(Vec3),
    /// Where that object is now.
    Object(Target),
}

/// One command: what a rule does when its event comes.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `prop` is an index into [`PROPS`]; `seconds` and `ease` as written.
    Set {
        target: Target,
        prop: usize,
        value: Value,
        seconds: Option<f32>,
        ease: Option<Ease>,
    },
    Spawn {
        template: Target,
        at: Option<Place>,
    },
    Destroy(Target),
    /// The same as destroy (the trigger's old word).
    Remove(Target),
    Start(Target),
    Stop(Target),
    Attach {
        child: Target,
        parent: Target,
    },
    Detach(Target),
    Camera(String),
    Emit(String),
}

/// What a rule waits for.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    Start,
    Touched,
    Left,
    Collected,
    Spawned,
    Destroyed,
    /// A tween ended (of this property only, if given).
    Finished(Option<usize>),
    Timer(String),
    Event(String),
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

/// The words that start a command.
pub const COMMANDS: [&str; 10] =
    ["set", "spawn", "destroy", "remove", "attach", "detach", "start", "stop", "camera", "emit"];

fn wrong(keyword: &str, form: &str) -> Bad {
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {form}"))
}

fn seconds(s: &str, what: &str) -> Result<f32, Bad> {
    let v = super::values::number(s)?;
    super::values::limit(v, (0.0..=MAX_SECONDS).contains(&v), what, &format!("from 0 to {MAX_SECONDS}"))
}

/// Reads a command: its keyword (any case) and the words after it.
pub fn command(keyword: &str, args: &[&str]) -> Result<Command, Bad> {
    let named = |form: &str| if args.is_empty() { Err(wrong(keyword, form)) } else { Ok(Target::read(args)) };
    let one = |form: &str| match args {
        [name] => Ok(name.to_string()),
        _ => Err(wrong(keyword, form)),
    };
    Ok(match keyword.to_ascii_lowercase().as_str() {
        "set" => set(args)?,
        "spawn" => {
            let form = "spawn TEMPLATE, spawn TEMPLATE at X Y Z or spawn TEMPLATE at NAME";
            let at = args.iter().rposition(|w| w.eq_ignore_ascii_case("at"));
            let (template, place) = match at {
                Some(i) => (&args[..i], Some(&args[i + 1..])),
                None => (args, None),
            };
            if template.is_empty() || place.is_some_and(|p| p.is_empty()) {
                return Err(wrong(keyword, form));
            }
            let at = place.map(|p| match p {
                [x, y, z] if [x, y, z].iter().all(|w| w.parse::<f32>().is_ok()) => {
                    let n = |s: &str| super::values::number(s);
                    Ok::<_, Bad>(Place::Point(Vec3::new(n(x)?, n(y)?, n(z)?)))
                }
                words => Ok(Place::Object(Target::read(words))),
            });
            Command::Spawn { template: Target::read(template), at: at.transpose()? }
        }
        "destroy" => Command::Destroy(named("destroy NAME")?),
        "remove" => Command::Remove(named("remove NAME")?),
        "start" => Command::Start(named("start NAME")?),
        "stop" => Command::Stop(named("stop NAME")?),
        "detach" => Command::Detach(named("detach NAME")?),
        "attach" => {
            let to = args.iter().position(|w| w.eq_ignore_ascii_case("to"));
            match to {
                Some(i) if i > 0 && i + 1 < args.len() => {
                    Command::Attach { child: Target::read(&args[..i]), parent: Target::read(&args[i + 1..]) }
                }
                _ => return Err(wrong(keyword, "attach NAME to PARENT")),
            }
        }
        "camera" => Command::Camera(one("camera CAMERA")?),
        "emit" => Command::Emit(one("emit NAME (one word)")?),
        other => {
            let what = format!("'{other}' is not a command");
            return Err(bad("syntax", what, format!("start the command with one of: {}", COMMANDS.join(", "))));
        }
    })
}

/// The words after `set`.
fn set(args: &[&str]) -> Result<Command, Bad> {
    let form = "set object NAME PROPERTY VALUE [SECONDS [EASE]]";
    let Some((kind, rest)) = args.split_first() else { return Err(wrong("set", form)) };
    if !kind.eq_ignore_ascii_case("object") {
        let what = format!("set can change an object, not '{kind}'");
        return Err(bad("syntax", what, format!("write it as {form}")));
    }
    let Some(at) = rest.iter().skip(1).position(|w| props::find(w).is_some()).map(|i| i + 1) else {
        // No property word: name the closest one to a word that is not a number.
        let guess = rest.iter().rev().find(|w| w.parse::<f32>().is_err() && props::closest(w).is_some());
        let what = match guess {
            Some(w) => format!("objects have no property '{w}'"),
            None => "this set line names no property".to_string(),
        };
        return Err(bad("unknown_property", what, props::did_you_mean(guess.unwrap_or(&""))));
    };
    let prop = props::find(rest[at]).expect("found above");
    let p = &PROPS[prop];
    if !p.settable() {
        let what = format!("{} is read-only", p.name);
        return Err(bad("syntax", what, format!("set one of: {}", settable_names())));
    }
    let count = p.kind.words().expect("settable properties have a fixed size");
    let after = &rest[at + 1..];
    if after.len() < count {
        return Err(bad("syntax", format!("{} needs other values", p.name), format!("write {}", p.form)));
    }
    let value = p.read(&after[..count])?;
    let (seconds, ease) = match &after[count..] {
        [] => (None, None),
        [s] => (Some(self::seconds(s, "a set's time")?), None),
        [s, e] => {
            let ease = Ease::from_name(e)
                .ok_or_else(|| bad("syntax", format!("'{e}' is not an ease"), "use linear, smooth, in or out"))?;
            (Some(self::seconds(s, "a set's time")?), Some(ease))
        }
        _ => return Err(wrong("set", form)),
    };
    if seconds.is_some_and(|s| s > 0.0) && !p.kind.blends() {
        let what = format!("{} is on or off, so it can't change over time", p.name);
        return Err(bad("syntax", what, "drop the seconds (it switches at once)"));
    }
    Ok(Command::Set { target: Target::read(&rest[..at]), prop, value, seconds, ease })
}

/// Names of every property `set` can change.
pub fn settable_names() -> String {
    PROPS.iter().filter(|p| p.settable()).map(|p| p.name).collect::<Vec<_>>().join(", ")
}

/// Reads the words after `on`: the event, then the command.
pub fn rule(args: &[&str]) -> Result<Rule, Bad> {
    let form = "on EVENT COMMAND";
    let Some((event, rest)) = args.split_first() else { return Err(wrong("on", form)) };
    let named = |what: &str| match rest {
        [name, rest @ ..] => Ok((name.to_string(), rest)),
        [] => Err(wrong("on", &format!("on {what} NAME COMMAND"))),
    };
    let (when, rest) = match event.to_ascii_lowercase().as_str() {
        "start" => (When::Start, rest),
        "touched" => (When::Touched, rest),
        "left" => (When::Left, rest),
        "collected" => (When::Collected, rest),
        "spawned" => (When::Spawned, rest),
        "destroyed" => (When::Destroyed, rest),
        "finished" => match rest {
            [p, rest @ ..] if !COMMANDS.iter().any(|c| c.eq_ignore_ascii_case(p)) => {
                let prop = props::find(p).ok_or_else(|| {
                    bad("unknown_property", format!("objects have no property '{p}'"), props::did_you_mean(p))
                })?;
                (When::Finished(Some(prop)), rest)
            }
            rest => (When::Finished(None), rest),
        },
        "timer" => named("timer").map(|(n, rest)| (When::Timer(n), rest))?,
        "event" => named("event").map(|(n, rest)| (When::Event(n), rest))?,
        other => {
            let what = format!("'{other}' is not an event");
            let fix = "use start, touched, left, collected, spawned, destroyed, finished, timer NAME or event NAME";
            return Err(bad("syntax", what, fix));
        }
    };
    let Some((keyword, args)) = rest.split_first() else {
        return Err(bad(
            "syntax",
            "this on line has no command",
            "write a command after the event, like on touched destroy self",
        ));
    };
    Ok(Rule { when, command: command(keyword, args)? })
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

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Command::Set { target, prop, value, seconds, ease } => {
                let p = &PROPS[*prop];
                write!(f, "set object {} {} {}", target.text(), p.name, p.text(value))?;
                if let Some(s) = seconds {
                    write!(f, " {}", super::write::number(*s))?;
                }
                if let Some(e) = ease {
                    write!(f, " {}", e.name())?;
                }
                Ok(())
            }
            Command::Spawn { template, at } => {
                write!(f, "spawn {}", template.text())?;
                match at {
                    Some(Place::Point(v)) => write!(
                        f,
                        " at {} {} {}",
                        super::write::number(v.x),
                        super::write::number(v.y),
                        super::write::number(v.z)
                    ),
                    Some(Place::Object(t)) => write!(f, " at {}", t.text()),
                    None => Ok(()),
                }
            }
            Command::Destroy(t) => write!(f, "destroy {}", t.text()),
            Command::Remove(t) => write!(f, "remove {}", t.text()),
            Command::Start(t) => write!(f, "start {}", t.text()),
            Command::Stop(t) => write!(f, "stop {}", t.text()),
            Command::Attach { child, parent } => write!(f, "attach {} to {}", child.text(), parent.text()),
            Command::Detach(t) => write!(f, "detach {}", t.text()),
            Command::Camera(c) => write!(f, "camera {c}"),
            Command::Emit(e) => write!(f, "emit {e}"),
        }
    }
}

impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            When::Start => write!(f, "start"),
            When::Touched => write!(f, "touched"),
            When::Left => write!(f, "left"),
            When::Collected => write!(f, "collected"),
            When::Spawned => write!(f, "spawned"),
            When::Destroyed => write!(f, "destroyed"),
            When::Finished(None) => write!(f, "finished"),
            When::Finished(Some(p)) => write!(f, "finished {}", PROPS[*p].name),
            When::Timer(n) => write!(f, "timer {n}"),
            When::Event(n) => write!(f, "event {n}"),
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
    /// Whether it needs the player's touches watched (touched, left).
    pub fn touches(&self) -> bool {
        matches!(self, When::Touched | When::Left)
    }

    /// Whether the event can have an `other` (an object that caused it).
    fn has_other(&self) -> bool {
        matches!(self, When::Spawned | When::Destroyed | When::Event(_))
    }

    /// Whether it can be about one object (so `self` means something at the level's own lines).
    fn about_an_object(&self) -> bool {
        !matches!(self, When::Start | When::Timer(_) | When::Event(_))
    }
}

impl Command {
    /// Every object it names, and whether each must be alive (the template of a spawn may be one).
    pub fn targets(&self) -> Vec<&Target> {
        match self {
            Command::Set { target, .. }
            | Command::Destroy(target)
            | Command::Remove(target)
            | Command::Start(target)
            | Command::Stop(target)
            | Command::Detach(target) => vec![target],
            Command::Spawn { template, at } => match at {
                Some(Place::Object(t)) => vec![template, t],
                _ => vec![template],
            },
            Command::Attach { child, parent } => vec![child, parent],
            Command::Camera(_) | Command::Emit(_) => vec![],
        }
    }
}

/// Every rule of the level: (the object whose block it is in, its line, the rule), file order.
fn all(level: &Level) -> impl Iterator<Item = (Option<&str>, usize, &Rule)> {
    let file = level.rules.iter().map(|r| (None, r.line, &r.value));
    file.chain(level.objects.iter().flat_map(|o| {
        o.properties.iter().filter_map(move |p| match &p.value {
            Property::On(rule) => Some((Some(o.name.as_str()), p.line, rule)),
            _ => None,
        })
    }))
}

/// Whether a `spawn` command copies the object called `name`.
pub(super) fn spawns(level: &Level, name: &str) -> bool {
    all(level).any(|(_, _, r)| {
        matches!(&r.command, Command::Spawn { template: Target::Named(t), .. } if t.eq_ignore_ascii_case(name))
    })
}

/// The checks across the file: names that find no object, timers, `self` and
/// `other` where the event has none, and templates both a spawner and a spawn copy.
pub(super) fn problems(level: &Level) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, t) in level.timers.iter().enumerate() {
        if let Some(first) = level.timers[..i].iter().find(|o| o.value.name.eq_ignore_ascii_case(&t.value.name)) {
            let what = format!("two timers are called '{}' (the other is on line {})", t.value.name, first.line);
            found.push((t.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
    }
    let mut used = Vec::new();
    for (owner, line, rule) in all(level) {
        if let When::Timer(name) = &rule.when {
            used.push(name.to_ascii_lowercase());
            if !level.timers.iter().any(|t| t.value.name.eq_ignore_ascii_case(name)) {
                let what = format!("on timer names '{name}', but no timer line has that name");
                found.push((
                    line,
                    bad("missing_timer", what, format!("add 'timer {name} SECONDS' above the first object")),
                    true,
                ));
            }
        }
        for target in rule.command.targets() {
            match target {
                Target::Named(name) if level.find(name).is_none() => {
                    let what = format!("{} names '{name}', but no object in this file has that name", rule.command);
                    let fix = "write the name of an object in this file (or self, or other)";
                    found.push((line, bad("missing_object", what, fix), true));
                }
                Target::This if owner.is_none() => {
                    let what = format!("'self' in a level line: on {} is about no object", rule.when);
                    found.push((line, bad("syntax", what, "name the object, or move the line into its block"), true));
                }
                Target::Other if !rule.when.has_other() => {
                    let what = format!("'other' in on {}: that event has no other object", rule.when);
                    let fix = "use other only with spawned, destroyed or event NAME";
                    found.push((line, bad("syntax", what, fix), true));
                }
                _ => {}
            }
        }
        if owner.is_none() && rule.when.about_an_object() {
            let what = format!("on {} is about one object, but this line is above the objects", rule.when);
            found.push((line, bad("syntax", what, "move it into the object's block"), true));
        }
        if let Command::Spawn { template: Target::Named(name), .. } = &rule.command {
            let spawner = level.objects.iter().find(|o| {
                o.properties.iter().any(
                    |p| matches!(&p.value, Property::Spawner { template, .. } if template.eq_ignore_ascii_case(name)),
                )
            });
            if let Some(s) = spawner {
                let what =
                    format!("'{}' and this spawn both copy '{name}', so their copies get the same names", s.name);
                let fix = "give the spawn its own template (copy the template object under a new name)";
                found.push((line, bad("shared_template", what, fix), false));
            }
        }
    }
    for t in &level.timers {
        if !used.contains(&t.value.name.to_ascii_lowercase()) {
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
