//! The `sound` line that scene files and UI files share: a named cue and how
//! it plays, read and written here so both formats say it the same way.
//!
//! ```text
//! sound NAME FILE... [volume V] [pitch P | pitch LO HI] [priority N] [copies N]
//!                    [bus NAME] [3d | 3d REF MAX] [loop]
//! bus NAME [PARENT] [volume V] [muted]
//! ```
//!
//! A `bus` line declares a bus of the game's tree (`BusLine`): under PARENT
//! (default master), starting at volume V (0 to 1, default 1), muted or not.
//! Master, music, effects and ui are always there, each under master; a
//! line naming one of them sets its start. Files are `.wav` or `.qoa`, relative to the file the line is in; with
//! several, each play picks one with the mixer's seeded random numbers.
//! `volume` 0 to 4 (default 1); `pitch` 0.25 to 4, one value or a range
//! picked per play (default 1); `priority` 0 to 255 (default 128, higher
//! wins a voice); `copies` 0 to 64 at once (default 0, no limit); `bus`
//! (default effects; a game's own is placed when it loads); `3d` sounds from where it is played (full volume up
//! to REF metres, quieter out to MAX; default 1 and 50), else flat; `loop`.
//! Written back with only what differs from the defaults, in this order.

use super::{Bus, Cue, Distance, SoundId};

/// What is wrong with a line: its problem kind, what, and the fix (as in scene files).
pub type CueBad = (&'static str, String, String);

/// One `sound` line.
#[derive(Clone, Debug, PartialEq)]
pub struct CueLine {
    pub name: String,
    /// As written, relative to the file the line is in.
    pub files: Vec<String>,
    /// The cue it plays as; its `sounds` (and a game bus's place) are filled in when the game loads.
    pub cue: Cue,
    /// The bus it names, lowercase (`None`: effects).
    pub bus: Option<String>,
}

pub const USAGE: &str = "sound NAME FILE.wav [volume V] [pitch LO HI] [priority N] [copies N] \
                         [bus NAME] [3d [REF MAX]] [loop]";

/// The options after a `sound` line's files, for `lumel help` (tests prove
/// they match [`read_cue`]).
pub const HELP: crate::help::Section = crate::help::Section {
    title: "Sound options (after a sound line's files, in any order, each at most once)",
    lines: &[
        crate::help::line("volume", "volume V", "0 to 4 (default 1)", "sound hit hit.wav volume 0.5"),
        crate::help::line(
            "pitch",
            "pitch P | pitch LO HI",
            "0.25 to 4, or a range picked per play (default 1)",
            "sound hit hit.wav pitch 0.9 1.1",
        ),
        crate::help::line(
            "priority",
            "priority N",
            "0 to 255, higher wins a voice (default 128)",
            "sound hit hit.wav priority 200",
        ),
        crate::help::line(
            "copies",
            "copies N",
            "at most N playing at once, 0 to 64 (default 0: no limit)",
            "sound hit hit.wav copies 4",
        ),
        crate::help::line(
            "bus",
            "bus NAME",
            "the bus it plays in: master, music, effects, ui or one a bus line declares (default effects)",
            "sound theme theme.qoa bus music",
        ),
        crate::help::line(
            "3d",
            "3d | 3d REF MAX",
            "sounds from where it plays: full volume to REF m, quieter to MAX m (default 1 and 50; 0.01 to 10000); else flat",
            "sound engine engine.wav 3d 2 40",
        ),
        crate::help::line("loop", "loop", "plays again from the start when it ends", "sound engine engine.wav loop"),
    ],
};

fn bad(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> CueBad {
    (kind, what.into(), fix.into())
}

fn number(s: &str, what: &str, lo: f32, hi: f32) -> Result<f32, CueBad> {
    let v = s.parse::<f32>().ok().filter(|v| v.is_finite());
    let v = v.ok_or_else(|| bad("syntax", format!("'{s}' is not a number"), "write a number like 0.5"))?;
    match (lo..=hi).contains(&v) {
        true => Ok(v),
        false => {
            Err(bad("out_of_range", format!("{what} is {v}, but it must be {lo} to {hi}"), "use a value in range"))
        }
    }
}

fn whole(s: &str, what: &str, hi: u32) -> Result<u32, CueBad> {
    let v = s.parse::<u32>().map_err(|_| bad("syntax", format!("'{s}' is not a whole number"), "write one like 3"))?;
    match v <= hi {
        true => Ok(v),
        false => Err(bad("out_of_range", format!("{what} is {v}, but it must be 0 to {hi}"), "use a value in range")),
    }
}

/// Whether a word names a sound file.
pub fn is_sound_file(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    lower.ends_with(".wav") || lower.ends_with(".qoa")
}

/// Reads the words after `sound`.
pub fn read_cue(args: &[&str]) -> Result<CueLine, CueBad> {
    let wrong = || bad("syntax", "this sound line doesn't read", format!("write it as {USAGE}"));
    let [name, rest @ ..] = args else { return Err(wrong()) };
    if is_sound_file(name) {
        return Err(bad("syntax", "a sound line names its cue before the files", "write it as sound NAME FILE.wav"));
    }
    let files: Vec<String> = rest.iter().take_while(|w| is_sound_file(w)).map(|w| w.to_string()).collect();
    if files.is_empty() {
        let what = match rest.first() {
            Some(w) => format!("'{w}' is not a .wav or .qoa file"),
            None => format!("the cue '{name}' names no sound file"),
        };
        return Err(bad("syntax", what, "name one or more .wav or .qoa files after the cue's name"));
    }
    let mut cue = Cue { sounds: Vec::new(), ..Cue::plain(SoundId(0)) };
    let words = &rest[files.len()..];
    let mut at = 0;
    let mut seen: Vec<String> = Vec::new();
    let mut bus = None;
    while at < words.len() {
        let option = words[at].to_ascii_lowercase();
        at += 1;
        if seen.contains(&option) {
            return Err(bad("duplicate_property", format!("{option} is set twice"), format!("keep one {option}")));
        }
        let is_number = |at: usize| words.get(at).is_some_and(|w| w.parse::<f32>().is_ok());
        let take = |at: &mut usize, what: &str| {
            *at += 1;
            words.get(*at - 1).copied().ok_or_else(|| bad("syntax", format!("{option} needs {what}"), USAGE))
        };
        match option.as_str() {
            "volume" => cue.volume = number(take(&mut at, "a number")?, "volume", 0.0, 4.0)?,
            "pitch" => {
                let lo = number(take(&mut at, "a number")?, "pitch", 0.25, 4.0)?;
                let hi = if is_number(at) { number(take(&mut at, "a number")?, "pitch", 0.25, 4.0)? } else { lo };
                if hi < lo {
                    return Err(bad("out_of_range", "the pitch range goes down", "write the lower pitch first"));
                }
                cue.pitch = (lo, hi);
            }
            "priority" => cue.priority = whole(take(&mut at, "a whole number")?, "priority", 255)? as u8,
            "copies" => cue.max_copies = whole(take(&mut at, "a whole number")?, "copies", 64)? as u16,
            "bus" => {
                let b = bus_name(take(&mut at, "a bus")?)?;
                // A game's own bus is placed when the game loads (`sound::GameSound`).
                let default = Bus::DEFAULTS.iter().position(|d| d.eq_ignore_ascii_case(&b));
                cue.bus = default.map_or(Bus::EFFECTS, |i| Bus(i as u8));
                bus = Some(b);
            }
            "3d" => {
                let mut d = Distance::default();
                if is_number(at) {
                    d.reference = number(take(&mut at, "REF and MAX")?, "3d's REF", 0.01, 10_000.0)?;
                    d.max = number(take(&mut at, "REF and MAX")?, "3d's MAX", 0.01, 10_000.0)?;
                    if d.max <= d.reference {
                        return Err(bad("out_of_range", "3d's MAX is not past REF", "write REF then a larger MAX"));
                    }
                }
                cue.distance = Some(d);
            }
            "loop" => cue.looping = true,
            other => {
                let what = format!("unknown sound option '{other}'");
                return Err(bad("syntax", what, "use volume, pitch, priority, copies, bus, 3d or loop"));
            }
        }
        seen.push(option);
    }
    Ok(CueLine { name: name.to_string(), files, cue, bus })
}

/// A bus name as written: one word of letters, digits, `_` and `-`, at most 32,
/// and not one of the `bus` line's own words.
pub fn bus_name(word: &str) -> Result<String, CueBad> {
    let ok = !word.is_empty()
        && word.len() <= 32
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !["volume", "muted"].iter().any(|w| w.eq_ignore_ascii_case(word));
    match ok {
        true => Ok(word.to_ascii_lowercase()),
        false => Err(bad(
            "syntax",
            format!("'{word}' is not a bus name"),
            "use one word of letters, digits, _ and - (at most 32), not volume or muted",
        )),
    }
}

/// One `bus NAME [PARENT] [volume V] [muted]` line: a bus of the game's
/// tree, under PARENT (default master), starting at volume V (0 to 1,
/// default 1), muted or not.
#[derive(Clone, Debug, PartialEq)]
pub struct BusLine {
    pub name: String,
    pub parent: Option<String>,
    pub volume: f32,
    pub muted: bool,
}

pub const BUS_USAGE: &str = "bus NAME [PARENT] [volume V] [muted]";

/// Reads the words after `bus`.
pub fn read_bus(args: &[&str]) -> Result<BusLine, CueBad> {
    let [name, rest @ ..] = args else {
        return Err(bad("syntax", "a bus line needs a name", format!("write it as {BUS_USAGE}")));
    };
    let name = bus_name(name)?;
    let mut line = BusLine { name, parent: None, volume: 1.0, muted: false };
    let mut at = 0;
    if let Some(p) = rest.first().filter(|w| !["volume", "muted"].iter().any(|k| k.eq_ignore_ascii_case(w))) {
        let parent = bus_name(p)?;
        if parent == line.name {
            return Err(bad("syntax", format!("bus {parent} can't be its own parent"), "name another bus"));
        }
        if line.name == "master" {
            return Err(bad("syntax", "the master bus has no parent", "write it as bus master [volume V] [muted]"));
        }
        line.parent = Some(parent);
        at = 1;
    }
    let mut seen: Vec<String> = Vec::new();
    while at < rest.len() {
        let option = rest[at].to_ascii_lowercase();
        at += 1;
        if seen.contains(&option) {
            return Err(bad("duplicate_property", format!("{option} is set twice"), format!("keep one {option}")));
        }
        match option.as_str() {
            "volume" => {
                let v = rest.get(at).ok_or_else(|| bad("syntax", "volume needs a number", BUS_USAGE))?;
                line.volume = number(v, "a bus's volume", 0.0, 1.0)?;
                at += 1;
            }
            "muted" => line.muted = true,
            other => {
                let what = format!("unknown bus option '{other}'");
                return Err(bad("syntax", what, format!("write it as {BUS_USAGE}")));
            }
        }
        seen.push(option);
    }
    Ok(line)
}

/// An object's `emitter CUE [volume V] [pitch P] [range REF MAX] [bus BUS]
/// [loop on|off]` line: a sound that plays from the object, following it,
/// while it lives. Each option goes over the cue's own for this object:
/// volume 0 to 4 and pitch 0.25 to 4 times the cue's, `range` makes it 3D
/// with full volume to REF metres, quieter to MAX.
#[derive(Clone, Debug, PartialEq)]
pub struct EmitterLine {
    pub cue: String,
    pub volume: f32,
    pub pitch: f32,
    pub range: Option<Distance>,
    pub bus: Option<String>,
    pub looping: Option<bool>,
}

pub const EMITTER_USAGE: &str = "emitter CUE [volume V] [pitch P] [range REF MAX] [bus BUS] [loop on|off]";

/// Reads the words after `emitter`.
pub fn read_emitter(args: &[&str]) -> Result<EmitterLine, CueBad> {
    let [cue, rest @ ..] = args else {
        return Err(bad("syntax", "emitter needs a cue name", format!("write it as {EMITTER_USAGE}")));
    };
    let mut e = EmitterLine { cue: cue.to_string(), volume: 1.0, pitch: 1.0, range: None, bus: None, looping: None };
    let (mut at, mut seen) = (0, Vec::<String>::new());
    while at < rest.len() {
        let option = rest[at].to_ascii_lowercase();
        at += 1;
        if seen.contains(&option) {
            return Err(bad("duplicate_property", format!("{option} is set twice"), format!("keep one {option}")));
        }
        let mut take = || {
            at += 1;
            rest.get(at - 1).copied().ok_or_else(|| bad("syntax", format!("{option} needs a value"), EMITTER_USAGE))
        };
        match option.as_str() {
            "volume" => e.volume = number(take()?, "volume", 0.0, 4.0)?,
            "pitch" => e.pitch = number(take()?, "pitch", 0.25, 4.0)?,
            "range" => {
                let reference = number(take()?, "range's REF", 0.01, 10_000.0)?;
                let max = number(take()?, "range's MAX", 0.01, 10_000.0)?;
                if max <= reference {
                    return Err(bad("out_of_range", "range's MAX is not past REF", "write REF then a larger MAX"));
                }
                e.range = Some(Distance { reference, max, ..Distance::default() });
            }
            "bus" => e.bus = Some(bus_name(take()?)?),
            "loop" => {
                e.looping = Some(match take()?.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(bad("syntax", "loop needs on or off", EMITTER_USAGE)),
                })
            }
            other => {
                return Err(bad(
                    "syntax",
                    format!("unknown emitter option '{other}'"),
                    format!("write it as {EMITTER_USAGE}"),
                ))
            }
        }
        seen.push(option);
    }
    Ok(e)
}

impl EmitterLine {
    /// The words after `emitter`, with only what differs from the cue's own.
    pub fn text(&self) -> String {
        let mut words = vec![self.cue.clone()];
        if self.volume.to_bits() != 1.0f32.to_bits() {
            words.push(format!("volume {}", self.volume));
        }
        if self.pitch.to_bits() != 1.0f32.to_bits() {
            words.push(format!("pitch {}", self.pitch));
        }
        if let Some(d) = self.range {
            words.push(format!("range {} {}", d.reference, d.max));
        }
        if let Some(b) = &self.bus {
            words.push(format!("bus {b}"));
        }
        if let Some(on) = self.looping {
            words.push(format!("loop {}", if on { "on" } else { "off" }));
        }
        words.join(" ")
    }
}

impl BusLine {
    /// The words after `bus`, with only what differs from the defaults.
    pub fn text(&self) -> String {
        let mut words = vec![self.name.clone()];
        words.extend(self.parent.iter().filter(|p| *p != "master").cloned());
        if self.volume.to_bits() != 1.0f32.to_bits() {
            words.push(format!("volume {}", self.volume));
        }
        if self.muted {
            words.push("muted".into());
        }
        words.join(" ")
    }
}

impl CueLine {
    /// The words after `sound`, with only what differs from the defaults.
    pub fn text(&self) -> String {
        let c = &self.cue;
        let plain = Cue::plain(SoundId(0));
        let mut words = vec![self.name.clone()];
        words.extend(self.files.iter().cloned());
        if c.volume.to_bits() != plain.volume.to_bits() {
            words.push(format!("volume {}", c.volume));
        }
        match c.pitch {
            (lo, hi) if lo.to_bits() == hi.to_bits() && lo == 1.0 => {}
            (lo, hi) if lo.to_bits() == hi.to_bits() => words.push(format!("pitch {lo}")),
            (lo, hi) => words.push(format!("pitch {lo} {hi}")),
        }
        if c.priority != plain.priority {
            words.push(format!("priority {}", c.priority));
        }
        if c.max_copies != 0 {
            words.push(format!("copies {}", c.max_copies));
        }
        if let Some(bus) = self.bus.as_ref().filter(|b| *b != "effects") {
            words.push(format!("bus {bus}"));
        }
        match c.distance {
            Some(d) if d == Distance::default() => words.push("3d".into()),
            Some(d) => words.push(format!("3d {} {}", d.reference, d.max)),
            None => {}
        }
        if c.looping {
            words.push("loop".into());
        }
        words.join(" ")
    }
}
