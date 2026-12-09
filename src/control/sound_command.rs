//! The sound commands, the same in scene rules, binds, UI actions and play
//! files (`command.rs` lists every command):
//!
//! ```text
//! play-sound CUE [at X Y Z | at NAME] [volume V] [pitch P] [bus BUS] [loop on|off]
//! stop-sound CUE [SECONDS]
//! set bus NAME volume V [SECONDS [EASE]]   set bus NAME muted on|off
//! add bus NAME volume AMOUNT
//! ```
//!
//! `play-sound` starts a cue the way a script's `play_sound` does, through
//! the same ask (`game::outside`), so it gets a handle scripts can reach
//! (`sound_names`, `get_bus(B, "sounds")`); `at NAME` sounds from where that
//! object is now (`self` and `other` in an object's own lines). `volume` 0 to
//! 4 times the cue's, `pitch` 0.25 to 4, `bus` instead of the cue's own,
//! `loop` instead of the cue's. `stop-sound` fades every playing sound of
//! that cue out over SECONDS (default 0: at once) and ends it. A bus's volume
//! is 0 to 1 as in scripts (`get_bus`); `add` keeps the sum in 0 to 1.

use super::command::{Command, Ease, Place, Wrong, MAX_SECONDS};

/// How a `play-sound` starts its cue.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundPlay {
    pub cue: String,
    pub at: Option<Place>,
    pub volume: f32,
    pub pitch: f32,
    pub bus: Option<String>,
    pub looping: Option<bool>,
    /// The UI file whose element ran it (its own cues come first); not part of the line.
    pub ui_file: Option<usize>,
}

/// A bus property a command sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BusSet {
    /// Its volume (0 to 1) blends there over `seconds` with `ease`.
    Volume {
        volume: f32,
        seconds: f32,
        ease: Ease,
    },
    Muted(bool),
}

const PLAY: &str = "write it as play-sound CUE [at X Y Z | at NAME] [volume V] [pitch P] [bus BUS] [loop on|off]";
const BUS: &str = "write it as set bus NAME volume V [SECONDS [EASE]], set bus NAME muted on|off \
                   or add bus NAME volume AMOUNT";

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

fn number(word: Option<&&str>, what: &str, lo: f32, hi: f32, fix: &str) -> Result<f32, Wrong> {
    let w = word.ok_or_else(|| wrong("syntax", format!("{what} needs a number"), fix))?;
    let v = w.parse::<f32>().ok().filter(|v| v.is_finite());
    let v = v.ok_or_else(|| wrong("syntax", format!("'{w}' is not a number"), fix))?;
    match (lo..=hi).contains(&v) {
        true => Ok(v),
        false => Err(wrong("out_of_range", format!("{what} {v} is out of range"), format!("use {lo} to {hi}"))),
    }
}

/// The words after `play-sound`.
pub fn play(args: &[&str]) -> Result<Command, Wrong> {
    let [cue, rest @ ..] = args else { return Err(wrong("syntax", "play-sound needs a cue name", PLAY)) };
    let mut s =
        SoundPlay { cue: cue.to_string(), at: None, volume: 1.0, pitch: 1.0, bus: None, looping: None, ui_file: None };
    let mut seen: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let option = rest[i].to_ascii_lowercase();
        i += 1;
        if seen.contains(&option) {
            return Err(wrong("duplicate_property", format!("{option} is set twice"), format!("keep one {option}")));
        }
        match option.as_str() {
            "at" => {
                let numbers: Vec<f32> = rest[i..].iter().take(3).map_while(|w| w.parse::<f32>().ok()).collect();
                s.at = Some(match numbers[..] {
                    [x, y, z] if [x, y, z].iter().all(|v| v.is_finite()) => {
                        i += 3;
                        Place::Point([x, y, z])
                    }
                    _ => {
                        // A name runs to the next option word (names may have spaces).
                        let words = ["volume", "pitch", "bus", "loop"];
                        let n =
                            rest[i..].iter().take_while(|w| !words.iter().any(|k| k.eq_ignore_ascii_case(w))).count();
                        if n == 0 {
                            return Err(wrong("syntax", "at needs X Y Z or an object's name", PLAY));
                        }
                        i += n;
                        Place::Object(rest[i - n..i].join(" "))
                    }
                });
            }
            "volume" => {
                s.volume = number(rest.get(i), "volume", 0.0, 4.0, PLAY)?;
                i += 1;
            }
            "pitch" => {
                s.pitch = number(rest.get(i), "pitch", 0.25, 4.0, PLAY)?;
                i += 1;
            }
            "bus" => {
                let b = rest.get(i).ok_or_else(|| wrong("syntax", "bus needs a bus name", PLAY))?;
                s.bus = Some(crate::audio::bus_name(b)?);
                i += 1;
            }
            "loop" => {
                s.looping = Some(match rest.get(i).map(|w| w.to_ascii_lowercase()).as_deref() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err(wrong("syntax", "loop needs on or off", PLAY)),
                });
                i += 1;
            }
            other => return Err(wrong("syntax", format!("play-sound has no option '{other}'"), PLAY)),
        }
        seen.push(option);
    }
    Ok(Command::PlaySound(Box::new(s)))
}

/// The words after `stop-sound`.
pub fn stop(args: &[&str]) -> Result<Command, Wrong> {
    let fix = "write it as stop-sound CUE [SECONDS]";
    match args {
        [cue] => Ok(Command::StopSound { cue: cue.to_string(), seconds: 0.0 }),
        [cue, s] => {
            let seconds = number(Some(s), "stop-sound's fade", 0.0, MAX_SECONDS, fix)?;
            Ok(Command::StopSound { cue: cue.to_string(), seconds })
        }
        _ => Err(wrong("syntax", "stop-sound needs a cue name", fix)),
    }
}

/// The words after `set bus` or `add bus`.
pub fn bus(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
    let [name, prop, rest @ ..] = args else {
        return Err(wrong("syntax", format!("this {keyword} bus line doesn't read"), BUS));
    };
    let name = crate::audio::bus_name(name)?;
    match (keyword, prop.to_ascii_lowercase().as_str(), rest) {
        ("add", "volume", [n]) => {
            let amount = number(Some(n), "add bus volume", -1.0, 1.0, BUS)?;
            Ok(Command::AddBus { name, amount })
        }
        ("set", "volume", [v, more @ ..]) if more.len() <= 2 => {
            let volume = number(Some(v), "a bus's volume", 0.0, 1.0, BUS)?;
            let seconds = match more.first() {
                Some(s) => number(Some(s), "the blend", 0.0, MAX_SECONDS, BUS)?,
                None => 0.0,
            };
            let ease = match more.get(1) {
                Some(e) => Ease::from_name(e)
                    .ok_or_else(|| wrong("syntax", format!("'{e}' is not an ease"), "use linear, in, out or in-out"))?,
                None => Ease::Linear,
            };
            Ok(Command::SetBus { name, set: BusSet::Volume { volume, seconds, ease } })
        }
        ("set", "muted", [on]) if on.eq_ignore_ascii_case("on") => {
            Ok(Command::SetBus { name, set: BusSet::Muted(true) })
        }
        ("set", "muted", [off]) if off.eq_ignore_ascii_case("off") => {
            Ok(Command::SetBus { name, set: BusSet::Muted(false) })
        }
        (_, "volume" | "muted", _) => Err(wrong("syntax", format!("this {keyword} bus line doesn't read"), BUS)),
        (_, other, _) => {
            Err(wrong("unknown_property", format!("a bus has no property '{other}'"), "use volume or muted"))
        }
    }
}

/// A sound command written back (as read).
pub fn write(command: &Command, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    match command {
        Command::PlaySound(s) => {
            write!(f, "play-sound {}", s.cue)?;
            match &s.at {
                Some(Place::Point([x, y, z])) => write!(f, " at {x} {y} {z}")?,
                Some(Place::Object(name)) => write!(f, " at {name}")?,
                None => {}
            }
            if s.volume != 1.0 {
                write!(f, " volume {}", s.volume)?;
            }
            if s.pitch != 1.0 {
                write!(f, " pitch {}", s.pitch)?;
            }
            if let Some(bus) = &s.bus {
                write!(f, " bus {bus}")?;
            }
            match s.looping {
                Some(on) => write!(f, " loop {}", if on { "on" } else { "off" }),
                None => Ok(()),
            }
        }
        Command::StopSound { cue, seconds } if *seconds == 0.0 => write!(f, "stop-sound {cue}"),
        Command::StopSound { cue, seconds } => write!(f, "stop-sound {cue} {seconds}"),
        Command::SetBus { name, set: BusSet::Volume { volume, seconds, ease } } => {
            write!(f, "set bus {name} volume {volume}")?;
            match (*seconds, ease) {
                (0.0, Ease::Linear) => Ok(()),
                (s, Ease::Linear) => write!(f, " {s}"),
                (s, e) => write!(f, " {s} {}", e.name()),
            }
        }
        Command::SetBus { name, set: BusSet::Muted(on) } => {
            write!(f, "set bus {name} muted {}", if *on { "on" } else { "off" })
        }
        Command::AddBus { name, amount } => write!(f, "add bus {name} volume {amount}"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_form_reads_and_writes_back() {
        for line in [
            "play-sound chime",
            "play-sound chime at 1 2 3 volume 0.5 pitch 1.5 bus voice loop on",
            "play-sound hum at big red door volume 2",
            "play-sound hum at self loop off",
            "stop-sound hum",
            "stop-sound hum 0.5",
            "set bus music volume 0.5",
            "set bus music volume 0.5 2",
            "set bus music volume 0.25 1 in-out",
            "set bus voice muted on",
            "set bus voice muted off",
            "add bus music volume -0.1",
        ] {
            let command = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(command.to_string(), line);
        }
    }

    #[test]
    fn every_sound_mistake_is_named() {
        for (line, kind) in [
            ("play-sound", "syntax"),
            ("play-sound chime volume 9", "out_of_range"),
            ("play-sound chime pitch 0.1", "out_of_range"),
            ("play-sound chime loud", "syntax"),
            ("play-sound chime at", "syntax"),
            ("play-sound chime loop", "syntax"),
            ("play-sound chime volume 1 volume 2", "duplicate_property"),
            ("play-sound chime bus a.b", "syntax"),
            ("stop-sound", "syntax"),
            ("stop-sound hum -1", "out_of_range"),
            ("set bus music volume 2", "out_of_range"),
            ("set bus music volume 0.5 1 wobbly", "syntax"),
            ("set bus music loud 1", "unknown_property"),
            ("set bus music muted maybe", "syntax"),
            ("add bus music volume 3", "out_of_range"),
            ("add bus music muted on", "syntax"),
        ] {
            assert_eq!(Command::parse_line(line).map_err(|e| e.0), Err(kind), "{line}");
        }
    }
}
