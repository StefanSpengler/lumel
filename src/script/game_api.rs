//! The built-ins for the game around the world. Every kind of thing in it is a
//! [`Table`] with one shape: `get_T(WHICH, PROPERTY)`, `set_T(WHICH,
//! PROPERTY, VALUE[, SECONDS[, EASE]])` and `T_names()` for sounds (WHICH:
//! a handle from `play_sound`), buses, UI elements (WHICH: a path), timers
//! and tracks. Which thing first, then the property, the value, the seconds
//! (0 to `builtins::MAX_SECONDS`; only properties that blend take more than
//! 0) and the ease (one list: linear, in, out, in-out). The verbs that start
//! and stop things are the command words that do the same (`play_track` is
//! `play-track`, `start_timer` is `start-timer`); `ui(ACTION)` runs any UI
//! action. Each built-in asks the [`Host`](super::host::Host) with one
//! [`Ask`] or [`Query`]. [`GAME`] is their table (after `routes::ROUTES` in
//! `builtins::all`), [`HELP`] their help.

use super::builtins::{num, seconds_ease, text, wrong, Builtin, Ctx};
use super::host::{Ask, Query, SoundOptions, Table, Type};
use super::types::did_you_mean;
use super::value::{Key, Value};
use crate::help::{line, Section};

fn ask(c: &mut Ctx, ask: Ask) -> Result<Value, String> {
    c.host.act(ask).map(|_| Value::Nil)
}

/// The WHICH argument of `table`'s built-in `f`: a sound's handle, else a name.
fn which<'v>(a: &'v [Value], table: Table, f: &str) -> Result<&'v Value, String> {
    match (table, a.first()) {
        (Table::Sound, Some(v @ Value::Num(_))) => Ok(v),
        (Table::Sound, other) => {
            Err(wrong(f, 0, "a sound's handle (play_sound gives it)", other.unwrap_or(&Value::Nil)))
        }
        (_, Some(v @ Value::Str(_))) => Ok(v),
        (_, other) => Err(wrong(f, 0, "a text", other.unwrap_or(&Value::Nil))),
    }
}

/// Property `name` of `table` checked for `f` (the UI's lines are the host's to check).
fn prop(table: Table, name: &str, f: &str) -> Result<Option<&'static super::host::TableProp>, String> {
    match table.prop(name) {
        Some(p) => Ok(Some(p)),
        None if table == Table::Ui => Ok(None),
        None => {
            let names: Vec<&str> = table.props().iter().map(|p| p.name).collect();
            let hint = did_you_mean(name, names.iter().copied());
            Err(format!("{f}: a {} has no property {name}{hint} (its properties: {})", table.noun(), names.join(", ")))
        }
    }
}

fn get(c: &mut Ctx, a: &[Value], table: Table, f: &str) -> Result<Value, String> {
    let which = which(a, table, f)?;
    let name = text(a, 1, f)?;
    prop(table, name, f)?;
    c.host.query(Query::Get { table, which, prop: name })
}

fn set(c: &mut Ctx, a: &[Value], table: Table, f: &str) -> Result<Value, String> {
    let which = which(a, table, f)?;
    let name = text(a, 1, f)?;
    let value = a.get(2).unwrap_or(&Value::Nil);
    let (seconds, ease) = seconds_ease(a, 3, f)?;
    if let Some(p) = prop(table, name, f)? {
        if !p.set {
            return Err(format!("{f}: a {}'s {name} is read-only", table.noun()));
        }
        if seconds > 0.0 && !p.blends {
            let blends: Vec<&str> = table.props().iter().filter(|p| p.blends).map(|p| p.name).collect();
            let which =
                if blends.is_empty() { "none do".to_string() } else { format!("only {} does", blends.join(", ")) };
            return Err(format!("{f}: {name} changes at once, it doesn't blend over seconds ({which})"));
        }
        let fits = match p.ty {
            Type::Number => matches!(value, Value::Num(_)),
            Type::Bool => matches!(value, Value::Bool(_)),
            Type::Text => matches!(value, Value::Str(_)),
            _ => true,
        };
        if !fits {
            return Err(wrong(f, 2, &format!("a {} ({name})", p.ty.name()), value));
        }
    } else if seconds > 0.0 {
        return Err(format!("{f}: UI lines change at once; an element's transition line blends them"));
    }
    ask(c, Ask::Set { table, which, prop: name, value, seconds, ease: &ease })
}

fn names(c: &mut Ctx, table: Table) -> Result<Value, String> {
    c.host.query(Query::Names(table))
}

/// `play_sound`'s OPTIONS map.
fn options(c: &mut Ctx, a: &[Value], f: &str) -> Result<SoundOptions, String> {
    let mut o = SoundOptions::default();
    let map = match a.get(1) {
        None | Some(Value::Nil) => return Ok(o),
        Some(Value::Map(m)) => m,
        Some(other) => return Err(wrong(f, 1, "a map of options ({at = self, loop = true})", other)),
    };
    let keys = ["at", "bus", "loop", "volume", "pitch", "fade", "start"];
    for (key, v) in map.0.borrow().entries.iter() {
        let Key::Str(k) = key else { return Err(format!("{f}'s options are named ({})", keys.join(", "))) };
        let number = |lo: f64, hi: f64| match v {
            Value::Num(n) if (lo..=hi).contains(n) => Ok(*n),
            _ => Err(format!("{f}'s {k} takes a number from {lo} to {hi}")),
        };
        match &**k {
            "at" => {
                o.at = match v {
                    Value::Vec(p) => Some(*p),
                    Value::Obj(id) => match c.host.get(*id, "at")? {
                        Value::Vec(p) => Some(p),
                        _ => None,
                    },
                    _ => return Err(format!("{f}'s at takes a vec or an object")),
                }
            }
            "loop" => match v {
                Value::Bool(b) => o.looping = Some(*b),
                _ => return Err(format!("{f}'s loop takes true or false")),
            },
            "volume" => o.volume = number(0.0, 4.0)?,
            "pitch" => o.pitch = number(0.01, 16.0)?,
            "fade" => o.fade = number(0.0, super::builtins::MAX_SECONDS)?,
            "start" => o.start = number(0.0, super::builtins::MAX_SECONDS)?,
            "bus" => match v {
                Value::Str(b) => o.bus = Some(b.clone()),
                _ => return Err(format!("{f}'s bus takes a bus's name")),
            },
            other => {
                let hint = did_you_mean(other, keys);
                return Err(format!("{f} has no option {other}{hint} (options: {})", keys.join(", ")));
            }
        }
    }
    Ok(o)
}

use Type::{Any, Bool, List as L, Nil, Number as N};

/// The game's built-ins, in help order.
pub const GAME: [Builtin; 28] = [
    Builtin {
        name: "play_sound",
        params: "sm?",
        ret: N,
        run: |c, a| {
            let f = "play_sound";
            let cue = text(a, 0, f)?;
            let options = options(c, a, f)?;
            let handle = c.host.query(Query::NewSound)?;
            let Value::Num(h) = handle else { return Err("the game gave no sound handle".into()) };
            c.host.act(Ask::Sound { handle: h, cue, options })?;
            Ok(handle)
        },
    },
    Builtin {
        name: "stop_sound",
        params: "nn?",
        ret: Nil,
        run: |c, a| {
            let f = "stop_sound";
            let Value::Num(handle) = which(a, Table::Sound, f)? else { unreachable!("a handle is a number") };
            let (seconds, _) = seconds_ease(a, 1, f)?;
            ask(c, Ask::StopSound { handle: *handle, seconds })
        },
    },
    Builtin {
        name: "playing",
        params: "n",
        ret: Bool,
        run: |c, a| {
            let Value::Num(handle) = which(a, Table::Sound, "playing")? else { unreachable!("a handle is a number") };
            c.host.query(Query::Playing(*handle))
        },
    },
    Builtin { name: "get_sound", params: "ns", ret: Any, run: |c, a| get(c, a, Table::Sound, "get_sound") },
    Builtin { name: "set_sound", params: "nsan?s?", ret: Nil, run: |c, a| set(c, a, Table::Sound, "set_sound") },
    Builtin { name: "sound_names", params: "", ret: L, run: |c, _| names(c, Table::Sound) },
    Builtin { name: "get_bus", params: "ss", ret: Any, run: |c, a| get(c, a, Table::Bus, "get_bus") },
    Builtin { name: "set_bus", params: "ssan?s?", ret: Nil, run: |c, a| set(c, a, Table::Bus, "set_bus") },
    Builtin { name: "bus_names", params: "", ret: L, run: |c, _| names(c, Table::Bus) },
    Builtin { name: "get_ui", params: "ss", ret: Any, run: |c, a| get(c, a, Table::Ui, "get_ui") },
    Builtin { name: "set_ui", params: "ssan?s?", ret: Nil, run: |c, a| set(c, a, Table::Ui, "set_ui") },
    Builtin { name: "ui_names", params: "", ret: L, run: |c, _| names(c, Table::Ui) },
    Builtin { name: "ui", params: "s", ret: Nil, run: |c, a| ask(c, Ask::Ui(text(a, 0, "ui")?)) },
    Builtin {
        name: "start_timer",
        params: "sna?",
        ret: Nil,
        run: |c, a| {
            let f = "start_timer";
            let seconds = num(a, 1, f)?;
            if !(seconds > 0.0 && seconds <= super::builtins::MAX_SECONDS) {
                return Err(format!("start_timer takes more than 0 and at most 3600 seconds, got {seconds}"));
            }
            let repeat = match a.get(2) {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(other) => return Err(wrong(f, 2, "a bool (repeat)", other)),
            };
            ask(c, Ask::Timer { name: text(a, 0, f)?, seconds, repeat })
        },
    },
    Builtin {
        name: "stop_timer",
        params: "s",
        ret: Nil,
        run: |c, a| ask(c, Ask::StopTimer(text(a, 0, "stop_timer")?)),
    },
    Builtin { name: "get_timer", params: "ss", ret: Any, run: |c, a| get(c, a, Table::Timer, "get_timer") },
    Builtin { name: "set_timer", params: "ssan?s?", ret: Nil, run: |c, a| set(c, a, Table::Timer, "set_timer") },
    Builtin { name: "timer_names", params: "", ret: L, run: |c, _| names(c, Table::Timer) },
    Builtin {
        name: "play_track",
        params: "s",
        ret: Nil,
        run: |c, a| ask(c, Ask::Track { name: text(a, 0, "play_track")?, play: true }),
    },
    Builtin {
        name: "stop_track",
        params: "s",
        ret: Nil,
        run: |c, a| ask(c, Ask::Track { name: text(a, 0, "stop_track")?, play: false }),
    },
    Builtin { name: "get_track", params: "ss", ret: Any, run: |c, a| get(c, a, Table::Track, "get_track") },
    Builtin { name: "set_track", params: "ssan?s?", ret: Nil, run: |c, a| set(c, a, Table::Track, "set_track") },
    Builtin { name: "track_names", params: "", ret: L, run: |c, _| names(c, Table::Track) },
    Builtin { name: "keep", params: "s", ret: Nil, run: |c, a| ask(c, Ask::Keep(text(a, 0, "keep")?)) },
    Builtin {
        name: "get_setting",
        params: "s",
        ret: Any,
        run: |c, a| c.host.query(Query::Setting(text(a, 0, "get_setting")?)),
    },
    Builtin {
        name: "set_setting",
        params: "sa",
        ret: Nil,
        run: |c, a| ask(c, Ask::Setting { name: text(a, 0, "set_setting")?, value: &a[1] }),
    },
    Builtin {
        name: "setting_names",
        params: "",
        ret: L,
        run: |_, _| {
            use super::host::Schema;
            Ok(Value::list(super::host::SCHEMA.settings().into_iter().map(Value::text).collect()))
        },
    },
    Builtin { name: "quit", params: "", ret: Nil, run: |c, _| ask(c, Ask::Quit) },
];

/// Their help lines.
pub const HELP: Section = Section {
    title: "The game around the world: sounds, buses, UI elements, timers and tracks are tables, each read \
            with get_T(WHICH, PROPERTY), changed with set_T(WHICH, PROPERTY, VALUE[, SECONDS[, EASE]]) and \
            listed with T_names() (properties below)",
    lines: &[
        line(
            "play_sound",
            "play_sound(CUE[, OPTIONS]) -> HANDLE",
            "starts a cue, a new sound each time; OPTIONS: at (vec or object), bus, loop, volume (0 to 4), pitch, \
             fade (seconds in), start (seconds into the sound)",
            "local h = play_sound(\"coin\", {at = self, volume = 0.5})",
        ),
        line(
            "stop_sound",
            "stop_sound(HANDLE[, SECONDS])",
            "the sound fades out over SECONDS and ends",
            "stop_sound(play_sound(\"hum\"), 2)",
        ),
        line(
            "playing",
            "playing(HANDLE) -> BOOL",
            "whether the sound still plays",
            "print(playing(play_sound(\"hum\")))",
        ),
        line(
            "get_sound",
            "get_sound(HANDLE, PROPERTY) -> VALUE",
            "a sound's property",
            "print(get_sound(play_sound(\"hum\"), \"cue\"))",
        ),
        line(
            "set_sound",
            "set_sound(HANDLE, PROPERTY, VALUE[, SECONDS[, EASE]])",
            "changes a sound's volume (blends) or where it is",
            "set_sound(play_sound(\"hum\"), \"volume\", 0.2, 1)",
        ),
        line(
            "sound_names",
            "sound_names() -> LIST",
            "every cue a sound can play (the scene's and its UI's)",
            "print(sound_names())",
        ),
        line("get_bus", "get_bus(BUS, PROPERTY) -> VALUE", "a bus's property", "print(get_bus(\"music\", \"volume\"))"),
        line(
            "set_bus",
            "set_bus(BUS, PROPERTY, VALUE[, SECONDS[, EASE]])",
            "changes a bus's volume (blends) or mutes it",
            "set_bus(\"music\", \"volume\", 0.3, 2, \"out\")",
        ),
        line("bus_names", "bus_names() -> LIST", "every bus: master, music, effects, ui", "print(bus_names())"),
        line(
            "get_ui",
            "get_ui(PATH, PROPERTY) -> VALUE",
            "a UI element's property (a line a script set reads back)",
            "print(get_ui(\"hud\", \"shown\"))",
        ),
        line(
            "set_ui",
            "set_ui(PATH, PROPERTY, VALUE)",
            "changes a UI element: shown, focused, text, value, or any line its .ui file may hold \
             (color, width, opacity...: VALUE as that line's words, or a number, list or vec)",
            "set_ui(\"hud\", \"shown\", true)",
        ),
        line("ui_names", "ui_names() -> LIST", "every UI element's path, screens first", "print(ui_names())"),
        line(
            "ui",
            "ui(ACTION)",
            "runs a UI action as a UI file's on line writes it (pause, resume, text-size, ui-scale, volume, play, \
             quit...), at this step's end",
            "ui(\"text-size +25\")",
        ),
        line(
            "start_timer",
            "start_timer(NAME, SECONDS[, REPEAT])",
            "timer NAME sends on_timer(NAME) in SECONDS (every SECONDS if REPEAT); starts it again if it runs",
            "start_timer(\"wave\", 30, true)",
        ),
        line("stop_timer", "stop_timer(NAME)", "the timer stops (nothing if it isn't running)", "stop_timer(\"wave\")"),
        line(
            "get_timer",
            "get_timer(NAME, PROPERTY) -> VALUE",
            "a timer's property",
            "print(get_timer(\"wave\", \"left\"))",
        ),
        line(
            "set_timer",
            "set_timer(NAME, PROPERTY, VALUE)",
            "changes a timer that exists",
            "set_timer(\"wave\", \"every\", 20)",
        ),
        line("timer_names", "timer_names() -> LIST", "every timer's name (stopped ones too)", "print(timer_names())"),
        line("play_track", "play_track(NAME)", "starts a scene track from its beginning", "play_track(\"intro\")"),
        line("stop_track", "stop_track(NAME)", "stops it where it is (its values stay)", "stop_track(\"intro\")"),
        line(
            "get_track",
            "get_track(NAME, PROPERTY) -> VALUE",
            "a track's property",
            "print(get_track(\"intro\", \"playing\"))",
        ),
        line(
            "set_track",
            "set_track(NAME, PROPERTY, VALUE)",
            "moves an object or scene track to a time, or changes its speed",
            "set_track(\"intro\", \"speed\", 2)",
        ),
        line("track_names", "track_names() -> LIST", "every track's name", "print(track_names())"),
        line(
            "keep",
            "keep(NAME)",
            "the named value NAME carries over to every scene loaded after this one (as a value line's keep)",
            "keep(\"coins\")",
        ),
        line(
            "get_setting",
            "get_setting(NAME) -> VALUE",
            "a player setting now (setting_names() lists them)",
            "print(get_setting(\"text_size\"))",
        ),
        line(
            "set_setting",
            "set_setting(NAME, VALUE)",
            "changes a player setting, as the UI's own actions do (at this step's end)",
            "set_setting(\"invert_y\", true)",
        ),
        line("setting_names", "setting_names() -> LIST", "every player setting's name", "print(setting_names())"),
        line("quit", "quit()", "the game ends at this step's end (the UI action quit)", "if false then quit() end"),
    ],
};
