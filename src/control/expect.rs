//! `expect` lines in input scripts: what must be true of the world at that
//! point of the run (after the frames above the line). `play` checks them
//! and fails naming the step; this module only reads and writes them.
//!
//! ```text
//! expect score N        the score is N
//! expect gone NAME      an object called NAME was in the world and is no longer
//!                       alive (collected or removed); a name no object ever had fails
//! expect exists NAME    an object called NAME is alive
//! expect at-start       the camera is at the scene's start (after a kill, say)
//! expect on-ground      the walking body stands on something
//! expect in-air         the walking body stands on nothing (or the player flies)
//! expect near NAME R    the eyes are within R metres of NAME itself (what the
//!                       walking body collides with, or its turned box)
//! expect standing-on NAME   the walking body stands on NAME
//! expect focus PATH     the UI button PATH has the focus (keys go to it)
//! expect visible PATH   the UI screen or element PATH is shown
//! expect hidden PATH    the UI screen or element PATH is not shown
//! expect text PATH "TEXT"   the UI element PATH shows TEXT (values filled in;
//!                       runs of spaces in TEXT read as one)
//! expect camera NAME    the scene's camera NAME is the live one
//! expect camera NAME PROPERTY VALUE...   camera NAME's property has this value now
//!                       (numbers within 0.01, degrees for fov and rotate; see `command`)
//! expect camera-distance MIN MAX   the live camera is MIN to MAX metres from
//!                       its target (after any pull-in by walls)
//! expect target-visible nothing solid in the live camera's collides-with
//!                       layers is between it and its target
//! expect sound CUE [within N]   the cue started in this step, or in the last
//!                       N steps (1 to 3600)
//! expect silent         no voice is playing
//! expect object NAME PROPERTY VALUE [TOLERANCE]   the object's property (`object_value`)
//!                       is VALUE now, numbers within TOLERANCE (0.001); NAME ends at
//!                       the first property name
//! expect log "TEXT"     a script printed a line containing TEXT, at any step so far
//! expect no-errors      no script or rule error so far
//! expect value NAME "TEXT"  a script's named value (set_value) shows as TEXT now
//! expect scene NAME     the running scene is NAME (as `scene()` names it: from the
//!                       game's folder, no .scene)
//! expect scene PROPERTY VALUE [TOLERANCE]   the scene's own property (`scene_value`:
//!                       sun-angle, ambient-color...) is VALUE now, numbers within
//!                       TOLERANCE (0.001)
//! expect tagged TAG COUNT   COUNT live objects carry the tag TAG now
//! expect noise NAME PROPERTY VALUE   the noise block's amount, scale, frequency or
//!                       decay is VALUE now, numbers within 0.01
//! always EXPECT...      the same check, true here and after every step from
//!                       here to the end (`always object door at 0 0 0`); a
//!                       failure names the first step it broke at
//! ```
//!
//! Besides these, `play` checks the world itself after every step
//! (`Game::broken`: no number that is not a number, every channel in order
//! and alive) and fails naming the first step it broke at.

/// One thing a script expects.
#[derive(Clone, Debug, PartialEq)]
pub enum Expect {
    Score(u32),
    Gone(String),
    Exists(String),
    AtStart,
    OnGround,
    InAir,
    Near(String, f32),
    StandingOn(String),
    Focus(String),
    Visible(String),
    Hidden(String),
    Text(String, String),
    /// The cue started in this step (1), or in the last N steps.
    Sound(String, usize),
    /// No voice is playing.
    Silent,
    Camera(String),
    /// A camera's property is this value (numbers within 0.01, in file units).
    CameraValue(String, super::command::CameraValue, super::command::Value),
    CameraDistance(f32, f32),
    TargetVisible,
    /// The object's property has the value, each number within the
    /// tolerance if one is given (else [`OBJECT_TOLERANCE`]).
    Object {
        name: String,
        prop: super::command::ObjectValue,
        value: super::command::Value,
        tolerance: Option<f32>,
    },
    /// A script printed a line containing this text, at some point so far.
    Log(String),
    /// No script or rule error so far.
    NoErrors,
    /// A script's named value (`set_value`) shows as this text now.
    Value(String, String),
    /// The running scene has this name.
    Scene(String),
    /// The scene's property has the value, each number within the tolerance
    /// if one is given (else [`OBJECT_TOLERANCE`]).
    SceneValue {
        prop: super::scene_value::SceneValue,
        value: super::command::Value,
        tolerance: Option<f32>,
    },
    /// This many live objects carry the tag now (`game::tags`).
    Tagged(String, usize),
    /// A noise block's property is this value (numbers within 0.01).
    Noise(String, super::noise_command::NoiseValue, super::command::Numbers),
}

/// How far a number may be from an `expect object` value without a tolerance.
pub const OBJECT_TOLERANCE: f32 = 0.001;

/// An [`Expect`] and the step it is checked at (0 = before the first frame);
/// an `always` line's is checked there and after every step from then on.
#[derive(Clone, Debug, PartialEq)]
pub struct Expectation {
    pub step: usize,
    pub check: Expect,
    pub always: bool,
}

impl std::fmt::Display for Expect {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Expect::Score(n) => write!(f, "expect score {n}"),
            Expect::Gone(name) => write!(f, "expect gone {name}"),
            Expect::Exists(name) => write!(f, "expect exists {name}"),
            Expect::AtStart => write!(f, "expect at-start"),
            Expect::OnGround => write!(f, "expect on-ground"),
            Expect::InAir => write!(f, "expect in-air"),
            Expect::Near(name, r) => write!(f, "expect near {name} {r}"),
            Expect::StandingOn(name) => write!(f, "expect standing-on {name}"),
            Expect::Focus(path) => write!(f, "expect focus {path}"),
            Expect::Visible(path) => write!(f, "expect visible {path}"),
            Expect::Hidden(path) => write!(f, "expect hidden {path}"),
            Expect::Text(path, text) => write!(f, "expect text {path} \"{text}\""),
            Expect::Sound(cue, 1) => write!(f, "expect sound {cue}"),
            Expect::Sound(cue, n) => write!(f, "expect sound {cue} within {n}"),
            Expect::Silent => write!(f, "expect silent"),
            Expect::Camera(name) => write!(f, "expect camera {name}"),
            Expect::CameraValue(name, prop, value) => {
                write!(f, "expect camera {name} {} {}", prop.name(), prop.text(value))
            }
            Expect::CameraDistance(min, max) => write!(f, "expect camera-distance {min} {max}"),
            Expect::TargetVisible => write!(f, "expect target-visible"),
            Expect::Object { name, prop, value, tolerance } => {
                write!(f, "expect object {name} {} {}", prop.name(), prop.text(value))?;
                match tolerance {
                    Some(t) => write!(f, " {t}"),
                    None => Ok(()),
                }
            }
            Expect::Log(text) => write!(f, "expect log \"{text}\""),
            Expect::NoErrors => write!(f, "expect no-errors"),
            Expect::Value(name, text) => write!(f, "expect value {name} \"{text}\""),
            Expect::Scene(name) => write!(f, "expect scene {name}"),
            Expect::SceneValue { prop, value, tolerance } => {
                write!(f, "expect scene {} {}", prop.name(), prop.text(value))?;
                match tolerance {
                    Some(t) => write!(f, " {t}"),
                    None => Ok(()),
                }
            }
            Expect::Tagged(tag, n) => write!(f, "expect tagged {tag} {n}"),
            Expect::Noise(name, prop, value) => write!(f, "expect noise {name} {} {}", prop.name(), prop.text(value)),
        }
    }
}

impl Expect {
    /// The words after `expect`.
    pub fn parse(args: &[&str]) -> Result<Expect, String> {
        let usage = "expect needs score N, gone NAME, exists NAME, at-start, on-ground, in-air, near NAME R, \
                     standing-on NAME, focus PATH, visible PATH, hidden PATH, text PATH \"TEXT\", camera NAME, \
                     camera-distance MIN MAX, target-visible, sound CUE [within N], silent, \
                     object NAME PROPERTY VALUE [TOLERANCE], log \"TEXT\", no-errors, value NAME \"TEXT\", \
                     scene NAME, scene PROPERTY VALUE [TOLERANCE], tagged TAG COUNT or noise NAME PROPERTY VALUE";
        let quoted = |what: &str, words: &[&str]| {
            let text = words.join(" ");
            let inside = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).filter(|t| !t.contains('"'));
            inside.map(str::to_string).ok_or_else(|| format!("expect {what} needs the text in quotes, got '{text}'"))
        };
        let Some((what, rest)) = args.split_first() else { return Err(usage.into()) };
        Ok(match (what.to_ascii_lowercase().as_str(), rest) {
            ("score", [n]) => {
                Expect::Score(n.parse().map_err(|_| format!("expect score needs a whole number, got '{n}'"))?)
            }
            ("gone", name) if !name.is_empty() => Expect::Gone(name.join(" ")),
            ("exists", name) if !name.is_empty() => Expect::Exists(name.join(" ")),
            ("at-start", []) => Expect::AtStart,
            ("on-ground", []) => Expect::OnGround,
            ("in-air", []) => Expect::InAir,
            ("near", [name @ .., r]) if !name.is_empty() => {
                let r: f32 = r
                    .parse()
                    .ok()
                    .filter(|r: &f32| r.is_finite() && *r >= 0.0)
                    .ok_or_else(|| format!("expect near needs a distance in metres last, got '{r}'"))?;
                Expect::Near(name.join(" "), r)
            }
            ("standing-on", name) if !name.is_empty() => Expect::StandingOn(name.join(" ")),
            ("focus", [path]) => Expect::Focus(path.to_string()),
            ("visible", [path]) => Expect::Visible(path.to_string()),
            ("hidden", [path]) => Expect::Hidden(path.to_string()),
            ("text", [path, text @ ..]) if !text.is_empty() => {
                let text = text.join(" ");
                let inside = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).filter(|t| !t.contains('"'));
                let inside = inside.ok_or_else(|| format!("expect text needs the text in quotes, got '{text}'"))?;
                Expect::Text(path.to_string(), inside.to_string())
            }
            ("sound", [cue]) => Expect::Sound(cue.to_string(), 1),
            ("sound", [cue, within, n]) if within.eq_ignore_ascii_case("within") => {
                let n = n.parse().ok().filter(|n| (1..=3600).contains(n));
                Expect::Sound(cue.to_string(), n.ok_or("expect sound CUE within N needs 1 to 3600 steps")?)
            }
            ("silent", []) => Expect::Silent,
            ("camera", [name]) => Expect::Camera(name.to_string()),
            ("camera", [name, prop, value @ ..]) => {
                let p = super::command::CameraValue::from_name(prop)
                    .ok_or_else(|| format!("expect camera NAME PROPERTY VALUE: a camera has no property '{prop}'"))?;
                let value = p.read(value).map_err(|(_, what, fix)| format!("expect camera: {what} ({fix})"))?;
                Expect::CameraValue(name.to_string(), p, value)
            }
            ("camera-distance", [min, max]) => {
                let metres = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0);
                match (metres(min), metres(max)) {
                    (Some(lo), Some(hi)) if lo <= hi => Expect::CameraDistance(lo, hi),
                    _ => return Err(format!("expect camera-distance needs MIN MAX in metres, got '{min} {max}'")),
                }
            }
            ("target-visible", []) => Expect::TargetVisible,
            ("object", words) if !words.is_empty() => object(words)?,
            ("log", text) if !text.is_empty() => Expect::Log(quoted("log", text)?),
            ("no-errors", []) => Expect::NoErrors,
            ("value", [name, text @ ..]) if !text.is_empty() => Expect::Value(name.to_string(), quoted("value", text)?),
            ("scene", [prop, rest @ ..])
                if !rest.is_empty() && super::scene_value::SceneValue::from_name(prop).is_some() =>
            {
                scene_value(prop, rest)?
            }
            ("scene", name) if !name.is_empty() => Expect::Scene(name.join(" ")),
            ("tagged", [tag, n]) => {
                let n = n.parse().map_err(|_| format!("expect tagged TAG COUNT needs a whole number, got '{n}'"))?;
                Expect::Tagged(tag.to_ascii_lowercase(), n)
            }
            ("noise", [name, prop, value @ ..]) => {
                use super::noise_command::NoiseValue;
                let p = NoiseValue::from_name(prop).ok_or_else(|| {
                    let names = NoiseValue::ALL.map(NoiseValue::name).join(", ");
                    format!("expect noise NAME PROPERTY VALUE: a noise block has no property '{prop}' ({names})")
                })?;
                let value = p.read(value, false).map_err(|(_, what, fix)| format!("expect noise: {what} ({fix})"))?;
                Expect::Noise(name.to_string(), p, value)
            }
            _ => return Err(format!("{usage}, got 'expect {}'", args.join(" "))),
        })
    }
}

/// The words after `expect scene PROPERTY`: its value, then maybe a tolerance.
fn scene_value(prop: &str, rest: &[&str]) -> Result<Expect, String> {
    let form = "expect scene PROPERTY VALUE [TOLERANCE]";
    let prop = super::scene_value::SceneValue::from_name(prop).expect("the caller found it");
    let count = prop.count().max(1);
    let tolerance = match rest.len().checked_sub(count) {
        Some(0) => None,
        Some(1) if prop.blends() => {
            let t = rest[count].parse::<f32>().ok().filter(|t| t.is_finite() && *t >= 0.0);
            Some(
                t.ok_or_else(|| format!("{form}: the tolerance must be a number of 0 or more, got '{}'", rest[count]))?,
            )
        }
        _ => return Err(format!("{form}: {} takes {}", prop.name(), prop.form())),
    };
    let value = prop.read(&rest[..count]).map_err(|(_, what, fix)| format!("{form}: {what} ({fix})"))?;
    Ok(Expect::SceneValue { prop, value, tolerance })
}

/// The words after `expect object`: `NAME PROP VALUE [TOLERANCE]`; the name
/// ends at the first word that is a property's name.
fn object(words: &[&str]) -> Result<Expect, String> {
    use super::command::{ObjectValue, Shape};
    let form = "expect object NAME PROPERTY VALUE [TOLERANCE]";
    let Some(at) = words.iter().skip(1).position(|w| ObjectValue::from_name(w).is_some()).map(|i| i + 1) else {
        let guess = words.iter().rev().find(|w| ObjectValue::closest(w).is_some()).copied().unwrap_or("");
        return Err(format!("{form}: no property named ({})", ObjectValue::did_you_mean(guess)));
    };
    let prop = ObjectValue::from_name(words[at]).expect("found above");
    let rest = &words[at + 1..];
    let count = match prop.shape() {
        Shape::Numbers { count, .. } => count,
        Shape::Switch => 1,
        _ => rest.len(),
    };
    let tolerance = match rest.len().checked_sub(count) {
        Some(0) => None,
        Some(1) if prop.blends() => {
            let t = rest[count].parse::<f32>().ok().filter(|t| t.is_finite() && *t >= 0.0);
            Some(
                t.ok_or_else(|| format!("{form}: the tolerance must be a number of 0 or more, got '{}'", rest[count]))?,
            )
        }
        _ => return Err(format!("{form}: {} takes {}", prop.name(), prop.form())),
    };
    let value = prop.read(&rest[..count]).map_err(|(_, what, fix)| format!("{form}: {what} ({fix})"))?;
    Ok(Expect::Object { name: words[..at].join(" "), prop, value, tolerance })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_every_kind() {
        for text in [
            "expect score 3",
            "expect gone coin 1",
            "expect exists door",
            "expect at-start",
            "expect on-ground",
            "expect in-air",
            "expect near red door 1.5",
            "expect standing-on moving platform",
            "expect focus pause/resume",
            "expect visible pause",
            "expect hidden menu/list/play",
            "expect text hud/score \"Score: 3\"",
            "expect text hud/empty \"\"",
            "expect sound coin",
            "expect sound music within 30",
            "expect silent",
            "expect camera follow",
            "expect camera follow fov 40",
            "expect camera follow offset -0.5 1.6 0",
            "expect camera ride target cart",
            "expect camera-distance 1.5 4",
            "expect target-visible",
            "expect object red door at 0 3 -6",
            "expect object lift color 1 0.5 0 0.01",
            "expect object door visible off",
            "expect object door turn 0 90 0 0.5",
            "expect object lamp parent cart",
            "expect log \"crate on plate\"",
            "expect no-errors",
            "expect value crates \"2\"",
            "expect object lamp #1 parent moving cart",
            "expect scene rooms/cellar",
            "expect tagged enemy 3",
            "expect object crate tags enemy loot",
            "expect object crate tags none",
            "expect scene sun-angle 90 20",
            "expect scene sun-brightness 0.2 0.05",
            "expect scene sun off",
            "expect scene ambient-color 0.1 0.1 0.3",
        ] {
            let words: Vec<&str> = text.split_whitespace().skip(1).collect();
            assert_eq!(Expect::parse(&words).unwrap().to_string(), text);
        }
        for (bad, wanted) in [
            (&["score", "x"][..], "whole number"),
            (&["gone"], "gone NAME"),
            (&[], "score N"),
            (&["near", "door"], "near NAME R"),
            (&["near", "door", "-1"], "distance in metres"),
            (&["standing-on"], "standing-on NAME"),
            (&["text", "hud/score", "Score"], "in quotes"),
            (&["focus", "a", "b"], "focus PATH"),
            (&["sound", "coin", "within", "0"], "1 to 3600"),
            (&["silent", "now"], "silent"),
            (&["camera-distance", "4", "1"], "MIN MAX in metres"),
            (&["camera"], "camera NAME"),
            (&["object", "door", "position", "1", "2", "3"], "did you mean at"),
            (&["object", "door", "at", "1", "2"], "at X Y Z"),
            (&["object", "door", "color", "2", "0", "0"], "out of range"),
            (&["object", "door", "visible", "on", "1"], "visible on|off"),
            (&["object", "door", "at", "1", "2", "3", "-1"], "tolerance"),
            (&["object", "door", "parent"], "parent"),
            (&["tagged", "enemy", "many"], "whole number"),
            (&["scene", "sun-angle", "90"], "sun-angle TURN HEIGHT"),
            (&["scene", "sun-color", "2", "0", "0"], "out of range"),
            (&["scene", "sun", "off", "1"], "sun on|off"),
            (&["scene", "fog-density", "0.1", "-1"], "tolerance"),
        ] {
            assert!(Expect::parse(bad).unwrap_err().contains(wanted), "{bad:?}");
        }
        let usage = Expect::parse(&[]).unwrap_err();
        assert!(!usage.contains("  ") && usage.contains("near NAME R, standing-on NAME"), "{usage}");
    }
}
