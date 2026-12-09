//! The commands about the player itself (`command.rs` lists every form):
//!
//! ```text
//! set player at X Y Z              the eyes go there (a teleport; walking, its feet follow)
//! set player turn YAW PITCH        faces that way, degrees, as a start line writes it
//! set player turn YAW PITCH S [EASE] ... turning there over S seconds the short way round
//!                                  (EASE linear, in, out or in-out); turning it stops the blend
//! set player velocity X Y Z        the walking body's speed, metres a second (a launch;
//!                                  upwards it leaves the ground); flying has none
//! set player mode walk|fly         walks or flies from now on (G in the window)
//! set player start X Y Z YAW PITCH where a kill or a fall sends it back (a checkpoint)
//! set player start here            ... where it is now, facing its way
//! add player at|turn|velocity N... adds to them (add player velocity 0 8 0: a jump pad)
//! ```
//!
//! They act at once, never blended (but a turn may take seconds): a player
//! is moved by its own step, not by tweens. The game queues them and the player takes them at the edges
//! of its step (`game::player`), so a bind, a UI button, a rule, a touch or
//! a script's `run` moves it the same way. How the player feels to move
//! (speeds, jump, size) is the scene's `player-*` properties instead
//! (`set scene player-jump-height 3`).

use super::command::{Ease, Wrong, MAX_SECONDS};
use super::walking::Mode;

/// Longest distance a place may be from the origin, in metres (as a start line).
const MAX_DISTANCE: f32 = 1_000_000.0;
/// Fastest speed a velocity may have on an axis, metres a second (as a walk-state line).
const MAX_SPEED: f32 = 1000.0;

/// What a `set player` or `add player` changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerValue {
    At,
    Turn,
    Velocity,
    Mode,
    Start,
}

/// What a `set player` sets it to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayerSet {
    /// The numbers as written (degrees for turns), as many as the property takes.
    Numbers([f32; 5]),
    Mode(Mode),
    /// Where the player is now (`start here`).
    Here,
    /// Turning to yaw and pitch (degrees) over `seconds`, the short way round.
    TurnOver {
        turn: [f32; 2],
        seconds: f32,
        ease: Ease,
    },
}

impl PlayerValue {
    pub const ALL: [PlayerValue; 5] =
        [PlayerValue::At, PlayerValue::Turn, PlayerValue::Velocity, PlayerValue::Mode, PlayerValue::Start];

    pub fn name(self) -> &'static str {
        ["at", "turn", "velocity", "mode", "start"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<PlayerValue> {
        PlayerValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// How `set player` writes it.
    pub fn form(self) -> &'static str {
        [
            "set player at X Y Z",
            "set player turn YAW PITCH [SECONDS [EASE]]",
            "set player velocity X Y Z",
            "set player mode walk|fly",
            "set player start X Y Z YAW PITCH, or set player start here",
        ][self as usize]
    }

    /// How many numbers `add` takes (0: it can't be added to).
    pub fn count(self) -> usize {
        [3, 2, 3, 0, 0][self as usize]
    }
}

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

/// Reads numbers, each within `most` of 0 (a pitch within 85 degrees).
fn numbers(p: PlayerValue, words: &[&str], ranged: bool) -> Result<[f32; 5], Wrong> {
    let usage = || wrong("syntax", format!("player {} needs other values", p.name()), format!("write {}", p.form()));
    let mut v = [0.0; 5];
    for (i, (slot, w)) in v.iter_mut().zip(words).enumerate() {
        let n = w.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(usage)?;
        let (most, unit) = match (p, i) {
            // As far as the player can look (MAX_PITCH, about 85.94), so player_turn()'s pitch reads back.
            (PlayerValue::Turn, 1) => (super::MAX_PITCH.to_degrees(), "degrees"),
            (PlayerValue::Start, 4) => (85.0, "degrees"),
            (PlayerValue::Turn, _) | (PlayerValue::Start, 3) => (36000.0, "degrees"),
            (PlayerValue::Velocity, _) => (MAX_SPEED, "metres a second"),
            _ => (MAX_DISTANCE, "metres"),
        };
        if ranged && n.abs() > most {
            let what = format!("player {} {w} is out of range", p.name());
            return Err(wrong("out_of_range", what, format!("use -{most} to {most} {unit}")));
        }
        *slot = n;
    }
    Ok(v)
}

/// The words after `set player` or `add player` (keyword lowercase): the property and its value.
pub(super) fn read(keyword: &str, args: &[&str]) -> Result<(PlayerValue, PlayerSet), Wrong> {
    let names = PlayerValue::ALL.map(PlayerValue::name).join(", ");
    let Some((prop, rest)) = args.split_first() else {
        let what = format!("this {keyword} player line names no property");
        return Err(wrong("syntax", what, format!("use one of: {names}")));
    };
    let p = PlayerValue::from_name(prop).ok_or_else(|| {
        wrong("unknown_property", format!("the player has no property '{prop}'"), format!("use one of: {names}"))
    })?;
    let usage = || wrong("syntax", format!("player {} needs other values", p.name()), format!("write {}", p.form()));
    if keyword == "add" {
        if p.count() == 0 || rest.len() != p.count() {
            let fix = "write add player at|turn|velocity and their numbers, or set for mode and start";
            return Err(wrong("syntax", format!("add player {} doesn't read", p.name()), fix));
        }
        return Ok((p, PlayerSet::Numbers(numbers(p, rest, false)?)));
    }
    match (p, rest) {
        (PlayerValue::Mode, [m]) => Mode::from_name(m).map(|m| (p, PlayerSet::Mode(m))).ok_or_else(usage),
        (PlayerValue::Start, [here]) if here.eq_ignore_ascii_case("here") => Ok((p, PlayerSet::Here)),
        (PlayerValue::Start, w) if w.len() == 5 => Ok((p, PlayerSet::Numbers(numbers(p, w, true)?))),
        (PlayerValue::Turn, [yaw, pitch, s, ease @ ..]) if ease.len() <= 1 => {
            let n = numbers(p, &[yaw, pitch], true)?;
            let seconds = s.parse::<f32>().ok().filter(|s| (0.0..=MAX_SECONDS).contains(s)).ok_or_else(|| {
                wrong("out_of_range", format!("'{s}' is not a blend time"), format!("use 0 to {MAX_SECONDS} seconds"))
            })?;
            let ease = match ease {
                [e] => Ease::from_name(e)
                    .ok_or_else(|| wrong("syntax", format!("'{e}' is not an ease"), "use linear, in, out or in-out"))?,
                _ => Ease::Linear,
            };
            Ok((p, PlayerSet::TurnOver { turn: [n[0], n[1]], seconds, ease }))
        }
        (PlayerValue::At | PlayerValue::Turn | PlayerValue::Velocity, w) if w.len() == p.count() => {
            Ok((p, PlayerSet::Numbers(numbers(p, w, true)?)))
        }
        _ => Err(usage()),
    }
}

/// The words after `set player` or `add player`, as [`read`] reads them.
pub(super) fn text(p: PlayerValue, value: &PlayerSet) -> String {
    match value {
        PlayerSet::Mode(m) => format!("{} {}", p.name(), m.name()),
        PlayerSet::Here => format!("{} here", p.name()),
        PlayerSet::TurnOver { turn, seconds, ease } => {
            let ease = if *ease == Ease::Linear { String::new() } else { format!(" {}", ease.name()) };
            format!("{} {} {} {seconds}{ease}", p.name(), turn[0], turn[1])
        }
        PlayerSet::Numbers(n) => {
            let count = if p == PlayerValue::Start { 5 } else { p.count() };
            let words: Vec<String> = n[..count].iter().map(|v| format!("{v}")).collect();
            format!("{} {}", p.name(), words.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::command::Command;

    #[test]
    fn player_commands_read_and_write_back() {
        for line in [
            "set player at 1 2.5 -3",
            "set player turn 90 -10",
            "set player velocity 0 12 0",
            "set player mode walk",
            "set player mode fly",
            "set player start 0 1.6 5 180 0",
            "set player start here",
            "add player at 0 0 -2",
            "add player turn 45 0",
            "set player turn 0 -10 0.5",
            "set player turn 180 0 1.5 in-out",
            "add player velocity 0 8 0",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
    }

    #[test]
    fn bad_player_commands_say_what_and_how_to_fix_it() {
        for (line, kind) in [
            ("set player", "syntax"),
            ("set player height 2", "unknown_property"),
            ("set player at 1 2", "syntax"),
            ("set player at 1 2 x", "syntax"),
            ("set player turn 0 90", "out_of_range"),
            ("set player turn 0 0 -1", "out_of_range"),
            ("set player turn 0 0 1 bouncy", "syntax"),
            ("add player turn 0 0 1", "syntax"),
            ("set player velocity 0 5000 0", "out_of_range"),
            ("set player mode swim", "syntax"),
            ("set player start there", "syntax"),
            ("add player mode walk", "syntax"),
            ("add player start 0 0 0 0 0", "syntax"),
            ("add player velocity 1", "syntax"),
        ] {
            let (k, what, fix) = Command::parse_line(line).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!fix.is_empty(), "{line}");
        }
    }
}
