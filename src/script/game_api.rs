//! The built-ins for the game around the world: sound and music, the UI's
//! screens and focus, timers, tracks, the score, values that carry over,
//! player settings and quitting. Each asks the [`Host`](super::host::Host)
//! with one [`Ask`] or [`Query`], and each mirrors a command word or a UI
//! action that does the same (`play_track` is `play-track`, `start_timer`
//! is `start-timer`, `show("pause")` is the UI action `show pause`), so a
//! script, a UI button and a `bind` line share one path. [`GAME`] is their
//! table (after `routes::ROUTES` in `builtins::all`), [`HELP`] their help.
//!
//! The shape every table follows: `get_T(WHICH, PROPERTY)`,
//! `set_T(WHICH, PROPERTY, VALUE[, SECONDS[, EASE]])`, `T_names()`; which
//! thing first, then the property, the value, the seconds (0 to
//! `builtins::MAX_SECONDS`) and the ease (one list: linear, in, out, in-out).

use super::builtins::{num, seconds_ease, text, wrong, Builtin, Ctx};
use super::host::{Ask, Query, Type};
use super::value::Value;
use crate::help::{line, Section};

fn ask(c: &mut Ctx, ask: Ask) -> Result<Value, String> {
    c.host.act(ask).map(|_| Value::Nil)
}

/// The UI action `verb SCREEN` (`show`, `hide`, `toggle`).
fn screen(c: &mut Ctx, a: &[Value], verb: &str) -> Result<Value, String> {
    let name = text(a, 0, verb)?;
    if name.trim().is_empty() || name.contains(char::is_whitespace) {
        return Err(format!("{verb} needs a screen's name (one word), got \"{name}\""));
    }
    ask(c, Ask::Ui(&format!("{verb} {name}")))
}

/// A whole number of points from 0 up.
fn points(a: &[Value], f: &str) -> Result<f64, String> {
    let n = num(a, 0, f)?;
    if n != n.trunc() || !(0.0..=4_294_967_295.0).contains(&n) {
        return Err(format!("{f} needs a whole number from 0, got {n}"));
    }
    Ok(n)
}

use Type::{Any, Bool, List as L, Nil, Number as N, Text as T};

/// The game's built-ins, in help order.
pub const GAME: [Builtin; 25] = [
    Builtin {
        name: "play_sound",
        params: "sa?",
        ret: Nil,
        run: |c, a| {
            let at = match a.get(1) {
                None | Some(Value::Nil) => None,
                Some(Value::Vec(v)) => Some(*v),
                Some(Value::Obj(o)) => match c.host.get(*o, "at")? {
                    Value::Vec(v) => Some(v),
                    _ => None,
                },
                Some(other) => return Err(wrong("play_sound", 1, "a vec or an object", other)),
            };
            ask(c, Ask::Sound { cue: text(a, 0, "play_sound")?, at })
        },
    },
    Builtin {
        name: "stop_sound",
        params: "s",
        ret: Nil,
        run: |c, a| ask(c, Ask::StopSound(text(a, 0, "stop_sound")?)),
    },
    Builtin { name: "set_music", params: "s", ret: Nil, run: |c, a| ask(c, Ask::Music(text(a, 0, "set_music")?)) },
    Builtin { name: "music", params: "", ret: T, run: |c, _| c.host.query(Query::Music) },
    Builtin {
        name: "get_volume",
        params: "s",
        ret: N,
        run: |c, a| c.host.query(Query::Volume(text(a, 0, "get_volume")?)),
    },
    Builtin {
        name: "set_volume",
        params: "snn?s?",
        ret: Nil,
        run: |c, a| {
            let f = "set_volume";
            let percent = num(a, 1, f)?;
            if !(0.0..=100.0).contains(&percent) {
                return Err(format!("set_volume takes 0 to 100 percent, got {percent}"));
            }
            let (seconds, ease) = seconds_ease(a, 2, f)?;
            ask(c, Ask::Volume { bus: text(a, 0, f)?, percent, seconds, ease: &ease })
        },
    },
    Builtin { name: "ui", params: "s", ret: Nil, run: |c, a| ask(c, Ask::Ui(text(a, 0, "ui")?)) },
    Builtin { name: "show", params: "s", ret: Nil, run: |c, a| screen(c, a, "show") },
    Builtin { name: "hide", params: "s", ret: Nil, run: |c, a| screen(c, a, "hide") },
    Builtin { name: "toggle", params: "s", ret: Nil, run: |c, a| screen(c, a, "toggle") },
    Builtin { name: "shown", params: "s", ret: Bool, run: |c, a| c.host.query(Query::Shown(text(a, 0, "shown")?)) },
    Builtin {
        name: "focus",
        params: "s?",
        ret: Any,
        run: |c, a| match a.is_empty() {
            true => c.host.query(Query::Focus),
            false => ask(c, Ask::Focus(text(a, 0, "focus")?)),
        },
    },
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
    Builtin {
        name: "timer_left",
        params: "s",
        ret: Any,
        run: |c, a| c.host.query(Query::TimerLeft(text(a, 0, "timer_left")?)),
    },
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
    Builtin {
        name: "track_playing",
        params: "s",
        ret: Bool,
        run: |c, a| c.host.query(Query::TrackPlaying(text(a, 0, "track_playing")?)),
    },
    Builtin { name: "score", params: "", ret: N, run: |c, _| c.host.query(Query::Score) },
    Builtin { name: "set_score", params: "n", ret: Nil, run: |c, a| ask(c, Ask::Score(points(a, "set_score")?)) },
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
    title: "The game around the world (sound, UI, timers, tracks, score, settings; each is also a command \
            word or a UI action)",
    lines: &[
        line(
            "play_sound",
            "play_sound(CUE[, AT])",
            "plays the scene's (or a UI file's) cue once; AT, a vec or an object, places it in the world",
            "play_sound(\"coin\", self)",
        ),
        line("stop_sound", "stop_sound(CUE)", "stops every voice of CUE a script started", "stop_sound(\"alarm\")"),
        line(
            "set_music",
            "set_music(CUE)",
            "the scene's music becomes CUE, crossfaded (\"\" for none); kept if it already plays",
            "set_music(\"boss\")",
        ),
        line("music", "music() -> TEXT", "the music's cue (\"\" for none)", "print(music())"),
        line(
            "get_volume",
            "get_volume(BUS) -> NUMBER",
            "a bus's volume in percent; BUS: master, music, effects, ui",
            "print(get_volume(\"music\"))",
        ),
        line(
            "set_volume",
            "set_volume(BUS, PERCENT[, SECONDS[, EASE]])",
            "sets a bus's volume (0 to 100), blended over SECONDS with EASE",
            "set_volume(\"music\", 40, 2, \"out\")",
        ),
        line(
            "ui",
            "ui(ACTION)",
            "runs a UI action as a UI file's on line writes it (show, hide, toggle, pause, resume, text-size, \
             ui-scale, volume, play, sensitivity, invert-y, quit...), at this step's end",
            "ui(\"text-size +25\")",
        ),
        line("show", "show(SCREEN)", "shows a UI screen on top (the UI action show SCREEN)", "show(\"pause\")"),
        line("hide", "hide(SCREEN)", "hides a UI screen", "hide(\"pause\")"),
        line("toggle", "toggle(SCREEN)", "shows a hidden screen, hides a shown one", "toggle(\"map\")"),
        line("shown", "shown(SCREEN) -> BOOL", "whether the screen is shown now", "print(shown(\"pause\"))"),
        line(
            "focus",
            "focus([PATH]) -> TEXT|nil",
            "the focused button's path (nil: none); with PATH, moves the focus there (its screen shown)",
            "print(focus())",
        ),
        line(
            "start_timer",
            "start_timer(NAME, SECONDS[, REPEAT])",
            "timer NAME sends on_timer(NAME) in SECONDS (every SECONDS if REPEAT); starts it again if it runs",
            "start_timer(\"wave\", 30, true)",
        ),
        line("stop_timer", "stop_timer(NAME)", "the timer stops (nothing if it isn't running)", "stop_timer(\"wave\")"),
        line(
            "timer_left",
            "timer_left(NAME) -> NUMBER|nil",
            "seconds until the timer fires next (nil: not running)",
            "print(timer_left(\"wave\"))",
        ),
        line("play_track", "play_track(NAME)", "starts a scene track from its beginning", "play_track(\"intro\")"),
        line("stop_track", "stop_track(NAME)", "stops it where it is (its values stay)", "stop_track(\"intro\")"),
        line(
            "track_playing",
            "track_playing(NAME) -> BOOL",
            "whether the scene track plays now",
            "print(track_playing(\"intro\"))",
        ),
        line("score", "score() -> NUMBER", "the world's score ({score} in the UI)", "print(score())"),
        line("set_score", "set_score(N)", "the score becomes N (a whole number from 0)", "set_score(score() + 10)"),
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
