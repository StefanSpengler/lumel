//! Noise as a building block: a scene's `noise NAME` block drives one
//! number property of a camera, an object or the scene (`drives camera
//! chase rotate`), adding smooth deterministic noise on top of its value
//! (`game::noise`). Camera shake, a light's flicker, a sign's sway are each
//! a noise block. Its own properties are [`NoiseValue`]s, which `set noise`
//! and `add noise` change like any other property (eased over seconds;
//! an add `from OBJECT INNER OUTER` falls off with distance), and scripts
//! read and set through `get_noise` and `set_noise`.

use super::command::{CameraValue, Command, Ease, Numbers, Wrong, MAX_SECONDS};
use super::object_value::ObjectValue;
use super::scene_value::SceneValue;

/// A property of a noise block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseValue {
    /// How strong it is now: the multiplier games animate (a hit sets it, it eases or decays back).
    Amount,
    /// The largest it moves each of the property's first three numbers, in the property's own units.
    Scale,
    /// How fast it changes, a second.
    Frequency,
    /// Half-life of `amount` falling back to 0, seconds (0: it holds).
    Decay,
}

struct Info {
    name: &'static str,
    count: usize,
    range: (f32, f32),
    form: &'static str,
    meaning: &'static str,
}

const INFO: [Info; 4] = [
    Info {
        name: "amount",
        count: 1,
        range: (0.0, 100.0),
        form: "amount N",
        meaning: "how strong the noise is now, 0 to 100, times scale (default 1): what a game sets on a hit and \
                  eases or decays back to 0",
    },
    Info {
        name: "scale",
        count: 3,
        range: (0.0, 100_000.0),
        form: "scale X [Y Z]",
        meaning: "the most it moves each of the property's first three numbers at amount 1, in that property's \
                  units (degrees for rotate, metres for at); one number is all three (default 1 1 1)",
    },
    Info {
        name: "frequency",
        count: 1,
        range: (0.01, 60.0),
        form: "frequency HZ",
        meaning: "how fast it changes, 0.01 to 60 a second (default 1); low is a slow sway, high a shake",
    },
    Info {
        name: "decay",
        count: 1,
        range: (0.0, 600.0),
        form: "decay SECONDS",
        meaning: "amount halves every SECONDS, 0 to 600 (default 0: it holds), so a hit dies down by itself; \
                  below 0.001 it is 0",
    },
];

impl NoiseValue {
    pub const ALL: [NoiseValue; 4] = [NoiseValue::Amount, NoiseValue::Scale, NoiseValue::Frequency, NoiseValue::Decay];

    fn info(self) -> &'static Info {
        &INFO[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<NoiseValue> {
        NoiseValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// How many numbers it holds.
    pub fn count(self) -> usize {
        self.info().count
    }

    pub fn form(self) -> &'static str {
        self.info().form
    }

    pub fn meaning(self) -> &'static str {
        self.info().meaning
    }

    pub fn range(self) -> (f32, f32) {
        self.info().range
    }

    /// Its value with no line setting it.
    pub fn default_value(self) -> Numbers {
        match self {
            NoiseValue::Amount | NoiseValue::Frequency => [1.0, 0.0, 0.0, 0.0],
            NoiseValue::Scale => [1.0, 1.0, 1.0, 0.0],
            NoiseValue::Decay => [0.0; 4],
        }
    }

    /// Reads exactly its numbers (a scale also from one number, for all three), each in range if `ranged`.
    pub fn read(self, words: &[&str], ranged: bool) -> Result<Numbers, Wrong> {
        let usage = || wrong("syntax", format!("{} needs other values", self.name()), format!("write {}", self.form()));
        let one_for_all = self == NoiseValue::Scale && words.len() == 1;
        if words.len() != self.count() && !one_for_all {
            return Err(usage());
        }
        let (lo, hi) = self.range();
        let mut v = [0.0; 4];
        for i in 0..self.count() {
            let w = words[if one_for_all { 0 } else { i }];
            let n = w.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(usage)?;
            if ranged && !(lo..=hi).contains(&n) {
                let what = format!("{} {w} is out of range (use {lo} to {hi})", self.name());
                return Err(wrong("out_of_range", what, format!("write {}", self.form())));
            }
            v[i] = n;
        }
        Ok(v)
    }

    /// Its numbers as lines and commands write them (a scale of three equal numbers as one).
    pub fn text(self, v: &Numbers) -> String {
        let count = if self == NoiseValue::Scale && v[0] == v[1] && v[1] == v[2] { 1 } else { self.count() };
        v[..count].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" ")
    }
}

/// What a noise block drives: one number property of a camera, an object or the scene.
#[derive(Clone, Debug, PartialEq)]
pub enum NoiseTarget {
    Camera(String, CameraValue),
    Object(String, ObjectValue),
    Scene(SceneValue),
}

impl NoiseTarget {
    /// The words after `drives`: `camera NAME PROPERTY`, `object NAME... PROPERTY` or `scene PROPERTY`.
    pub fn read(words: &[&str]) -> Result<NoiseTarget, Wrong> {
        let usage = || {
            wrong(
                "syntax",
                "this drives line doesn't read",
                "write drives camera NAME PROPERTY, drives object NAME PROPERTY or drives scene PROPERTY",
            )
        };
        let numeric = |count: usize, name: &str| match count {
            0 => Err(wrong("syntax", format!("{name} isn't a number property"), "drive a property made of numbers")),
            _ => Ok(()),
        };
        match words {
            [kind, name, prop] if kind.eq_ignore_ascii_case("camera") => {
                let p = CameraValue::from_name(prop).ok_or_else(|| {
                    let fix = match crate::scene_file::CameraProp::closest(prop) {
                        Some(k) => format!("did you mean {k}?"),
                        None => "use a camera property (lumel help scene)".to_string(),
                    };
                    wrong("unknown_property", format!("cameras have no property '{prop}'"), fix)
                })?;
                numeric(p.count(), p.name())?;
                // The camera moves path-at on by itself (path-follow), so noise on it couldn't come off again.
                if p == CameraValue::Rig(super::rig_value::RigValue::PathAt) {
                    let fix = "drive offset or rotate instead, or set path-follow none and tween path-at";
                    return Err(wrong("syntax", "path-at is moved by the camera itself, so it takes no noise", fix));
                }
                Ok(NoiseTarget::Camera(name.to_string(), p))
            }
            [kind, name @ .., prop] if kind.eq_ignore_ascii_case("object") && !name.is_empty() => {
                let p = ObjectValue::from_name(prop).ok_or_else(|| {
                    let fix = match ObjectValue::closest(prop) {
                        Some(k) => format!("did you mean {}?", k.name()),
                        None => "use an object property (lumel help scene)".to_string(),
                    };
                    wrong("unknown_property", format!("objects have no property '{prop}'"), fix)
                })?;
                numeric(p.count(), p.name())?;
                Ok(NoiseTarget::Object(name.join(" "), p))
            }
            [kind, prop] if kind.eq_ignore_ascii_case("scene") => {
                let p = SceneValue::from_name(prop).ok_or_else(|| {
                    wrong("unknown_property", format!("the scene has no property '{prop}'"), SceneValue::names())
                })?;
                numeric(p.count(), p.name())?;
                Ok(NoiseTarget::Scene(p))
            }
            _ => Err(usage()),
        }
    }

    /// The words after `drives`, as `read` reads them.
    pub fn text(&self) -> String {
        match self {
            NoiseTarget::Camera(name, p) => format!("camera {name} {}", p.name()),
            NoiseTarget::Object(name, p) => format!("object {name} {}", p.name()),
            NoiseTarget::Scene(p) => format!("scene {}", p.name()),
        }
    }

    /// How many numbers the driven property holds.
    pub fn count(&self) -> usize {
        match self {
            NoiseTarget::Camera(_, p) => p.count(),
            NoiseTarget::Object(_, p) => p.count(),
            NoiseTarget::Scene(p) => p.count(),
        }
    }
}

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

/// The words after `set noise` or `add noise` (keyword lowercase).
pub(super) fn set_or_add(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
    let form = match keyword {
        "add" => "add noise NAME PROPERTY AMOUNT... [from OBJECT INNER OUTER]",
        _ => "set noise NAME PROPERTY VALUE... [SECONDS [EASE]]",
    };
    let [name, prop, rest @ ..] = args else {
        return Err(wrong(
            "syntax",
            format!("this {keyword} line names no noise and property"),
            format!("write {form}"),
        ));
    };
    let prop = NoiseValue::from_name(prop).ok_or_else(|| {
        let names = NoiseValue::ALL.map(|p| p.name()).join(", ");
        wrong("unknown_property", format!("noise blocks have no property '{prop}'"), format!("use one of: {names}"))
    })?;
    let name = name.to_string();
    // A scale of one number is all three, as in a noise block (fewer than three numbers lead).
    let leading = rest.iter().take(3).take_while(|w| w.parse::<f32>().is_ok()).count();
    let count = if prop == NoiseValue::Scale && leading < 3 { 1 } else { prop.count() };
    if rest.len() < count {
        return Err(wrong("syntax", format!("{} needs other values", prop.name()), format!("write {}", prop.form())));
    }
    if keyword == "add" {
        let amount = prop.read(&rest[..count], false)?;
        let from = match &rest[count..] {
            [] => None,
            [f, words @ ..] if f.eq_ignore_ascii_case("from") => Some(super::command::falloff(words)?),
            _ => return Err(wrong("syntax", "this add line doesn't read", format!("write {form}"))),
        };
        return Ok(Command::AddNoise { name, prop, amount, from });
    }
    let value = prop.read(&rest[..count], true)?;
    let blend = |s: &str| {
        s.parse::<f32>().ok().filter(|s| (0.0..=MAX_SECONDS).contains(s)).ok_or_else(|| {
            wrong("out_of_range", format!("'{s}' is not a blend time"), format!("use 0 to {MAX_SECONDS} seconds"))
        })
    };
    let (seconds, ease) = match &rest[count..] {
        [] => (0.0, Ease::Linear),
        [s] => (blend(s)?, Ease::Linear),
        [s, e] => {
            let ease = Ease::from_name(e)
                .ok_or_else(|| wrong("syntax", format!("'{e}' is not an ease"), "use linear, in, out or in-out"))?;
            (blend(s)?, ease)
        }
        _ => return Err(wrong("syntax", format!("this {keyword} line doesn't read"), format!("write it as {form}"))),
    };
    Ok(Command::SetNoise { name, prop, value, seconds, ease })
}

/// Writes a noise command back as `set_or_add` reads it.
pub(super) fn write(command: &Command, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    match command {
        Command::SetNoise { name, prop, value, seconds, ease } => {
            let numbers = value[..prop.count()].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" ");
            write!(f, "set noise {name} {} {numbers}", prop.name())?;
            if *seconds != 0.0 || *ease != Ease::Linear {
                write!(f, " {seconds}")?;
            }
            if *ease != Ease::Linear {
                write!(f, " {}", ease.name())?;
            }
            Ok(())
        }
        Command::AddNoise { name, prop, amount, from } => {
            let numbers = amount[..prop.count()].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" ");
            write!(f, "add noise {name} {} {numbers}", prop.name())?;
            if let Some((object, inner, outer)) = from {
                write!(f, " from {object} {inner} {outer}")?;
            }
            Ok(())
        }
        _ => unreachable!("only noise commands come here"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_noise_form_reads_and_writes_back() {
        for line in [
            "set noise shake amount 1",
            "set noise shake amount 0 0.8 out",
            "set noise sway scale 2 0 4.5",
            "set noise sway frequency 0.5 2",
            "set noise shake decay 0.25",
            "add noise shake amount 0.6",
            "add noise shake amount 1 from cart 5 20",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
        for (line, kind) in [
            ("set noise shake", "syntax"),
            ("set noise shake loudness 1", "unknown_property"),
            ("set noise shake amount 500", "out_of_range"),
            ("set noise shake scale 1 2 3 4 5 6", "syntax"),
            ("set noise shake amount 1 2 bouncy", "syntax"),
            ("add noise shake amount 1 from cart", "syntax"),
        ] {
            let (k, what, fix) = Command::parse_line(line).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!fix.is_empty());
        }
        assert_eq!(NoiseValue::Scale.read(&["2"], true).unwrap(), [2.0, 2.0, 2.0, 0.0], "one number for all");
        assert_eq!(NoiseValue::Scale.text(&[2.0, 2.0, 2.0, 0.0]), "2");
        let target = NoiseTarget::read(&["object", "post", "1", "at"]).unwrap();
        assert_eq!(target.text(), "object post 1 at");
        assert!(NoiseTarget::read(&["camera", "c", "turn-with"]).is_err(), "a switch can't wobble");
        assert!(NoiseTarget::read(&["scene", "sun-angle"]).is_ok());
        assert!(NoiseTarget::read(&["camera", "c", "path-at"]).is_err(), "the camera moves path-at itself");
        // One number is a whole scale, in a command as in a block: then seconds and an ease may follow.
        for (line, seconds) in [("set noise sway scale 2", 0.0), ("set noise sway scale 2 1.5 out", 1.5)] {
            let Command::SetNoise { value, seconds: s, .. } = Command::parse_line(line).unwrap() else { panic!() };
            assert_eq!((value, s), ([2.0, 2.0, 2.0, 0.0], seconds), "{line}");
        }
        let Command::AddNoise { amount, .. } = Command::parse_line("add noise sway scale 1").unwrap() else { panic!() };
        assert_eq!(amount, [1.0, 1.0, 1.0, 0.0]);
    }
}
