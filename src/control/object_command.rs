//! The commands about objects (`command.rs` lists every form): reading
//! them, writing them back, and the objects they name.

use super::command::{Command, Ease, ObjectValue, Place, Value, Wrong, MAX_SECONDS};

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

fn usage(keyword: &str, form: &str) -> Wrong {
    wrong("syntax", format!("this {keyword} line doesn't read"), format!("write it as {form}"))
}

/// The words after `set object` or `add object`: a name (words up to the
/// first property name), the property, its value and, for set, the seconds and ease.
pub(super) fn set_or_add(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
    let form = match keyword {
        "add" => "add object NAME PROPERTY AMOUNT...",
        _ => "set object NAME PROPERTY VALUE... [SECONDS [EASE]]",
    };
    let Some(at) = args.iter().skip(1).position(|w| ObjectValue::from_name(w).is_some()).map(|i| i + 1) else {
        // No property word: name the closest one to a word that is not a number.
        let guess = args.iter().rev().find(|w| w.parse::<f32>().is_err() && ObjectValue::closest(w).is_some());
        let what = match guess {
            Some(w) => format!("objects have no property '{w}'"),
            None if args.is_empty() => return Err(usage(keyword, form)),
            None => format!("this {keyword} line names no property"),
        };
        return Err(wrong("unknown_property", what, ObjectValue::did_you_mean(guess.unwrap_or(&""))));
    };
    let (name, prop, rest) =
        (args[..at].join(" "), ObjectValue::from_name(args[at]).expect("found above"), &args[at + 1..]);
    if !prop.settable() {
        let settable: Vec<&str> = ObjectValue::ALL.into_iter().filter(|p| p.settable()).map(|p| p.name()).collect();
        let what = format!("{} is read-only", prop.name());
        return Err(wrong("syntax", what, format!("{keyword} one of: {}", settable.join(", "))));
    }
    let count = prop.count();
    if keyword == "add" {
        // Amounts may be negative or past the range: only their sum is kept in range.
        let Value::Numbers(amount) = prop.read_checked(rest, false)? else {
            let what = format!("add needs a number property, and {} isn't one", prop.name());
            return Err(wrong("syntax", what, "use set for on/off"));
        };
        return Ok(Command::AddObject { name, prop, amount });
    }
    // A list of names (tags) takes every word left: it never blends.
    let many = matches!(prop.shape(), super::command::Shape::Name { many: true });
    let words = if many { rest.len().max(1) } else { count.max(1) };
    if rest.len() < words {
        return Err(wrong("syntax", format!("{} needs other values", prop.name()), format!("write {}", prop.form())));
    }
    let value = prop.read(&rest[..words])?;
    let blend = |s: &str| {
        s.parse::<f32>().ok().filter(|s| (0.0..=MAX_SECONDS).contains(s)).ok_or_else(|| {
            wrong("out_of_range", format!("'{s}' is not a blend time"), format!("use 0 to {MAX_SECONDS} seconds"))
        })
    };
    let (seconds, ease) = match &rest[words..] {
        [] => (0.0, Ease::Linear),
        [s] => (blend(s)?, Ease::Linear),
        [s, e] => {
            let ease = Ease::from_name(e)
                .ok_or_else(|| wrong("syntax", format!("'{e}' is not an ease"), "use linear, in, out or in-out"))?;
            (blend(s)?, ease)
        }
        _ => return Err(usage(keyword, form)),
    };
    if (seconds > 0.0 || ease != Ease::Linear) && !prop.blends() {
        let what = format!("{} is on or off, so it can't change over time", prop.name());
        return Err(wrong("syntax", what, "drop the seconds (it switches at once)"));
    }
    Ok(Command::SetObject { name, prop, value, seconds, ease })
}

/// Reads spawn, destroy, attach, detach, start, stop, use-camera and emit (lowercase keyword).
pub(super) fn parse(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
    let named = |form: &str| if args.is_empty() { Err(usage(keyword, form)) } else { Ok(args.join(" ")) };
    let one = |form: &str| match args {
        [name] => Ok(name.to_string()),
        _ => Err(usage(keyword, form)),
    };
    Ok(match keyword {
        "spawn" => {
            let form = "spawn TEMPLATE, spawn TEMPLATE at X Y Z or spawn TEMPLATE at NAME";
            let at = args.iter().rposition(|w| w.eq_ignore_ascii_case("at"));
            let (template, place) = match at {
                Some(i) => (&args[..i], Some(&args[i + 1..])),
                None => (args, None),
            };
            if template.is_empty() || place.is_some_and(|p| p.is_empty()) {
                return Err(usage(keyword, form));
            }
            let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
            let at = place.map(|p| match p {
                [x, y, z] if [x, y, z].iter().all(|w| number(w).is_some()) => {
                    let n = |s: &str| number(s).expect("checked above");
                    Place::Point([n(x), n(y), n(z)])
                }
                words => Place::Object(words.join(" ")),
            });
            Command::Spawn { template: template.join(" "), at }
        }
        "destroy" => Command::Destroy(named("destroy NAME")?),
        "start" => Command::Start(named("start NAME")?),
        "stop" => Command::Stop(named("stop NAME")?),
        "detach" => Command::Detach(named("detach NAME")?),
        "attach" => match args.iter().position(|w| w.eq_ignore_ascii_case("to")) {
            Some(i) if i > 0 && i + 1 < args.len() => {
                Command::Attach { child: args[..i].join(" "), parent: args[i + 1..].join(" ") }
            }
            _ => return Err(usage(keyword, "attach NAME to PARENT")),
        },
        "use-camera" => Command::UseCamera(one("use-camera CAMERA")?),
        _ => Command::Emit(one("emit EVENT (one word)")?),
    })
}

/// Writes an object command back as `parse` reads it.
pub(super) fn write(command: &Command, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    match command {
        Command::SetObject { name, prop, value, seconds, ease } => {
            write!(f, "set object {name} {} {}", prop.name(), prop.text(value))?;
            if *seconds != 0.0 || *ease != Ease::Linear {
                write!(f, " {seconds}")?;
            }
            if *ease != Ease::Linear {
                write!(f, " {}", ease.name())?;
            }
            Ok(())
        }
        Command::AddObject { name, prop, amount } => {
            write!(f, "add object {name} {} {}", prop.name(), prop.text(&Value::Numbers(*amount)))
        }
        Command::Spawn { template, at } => {
            write!(f, "spawn {template}")?;
            match at {
                Some(Place::Point([x, y, z])) => write!(f, " at {x} {y} {z}"),
                Some(Place::Object(name)) => write!(f, " at {name}"),
                None => Ok(()),
            }
        }
        Command::Attach { child, parent } => write!(f, "attach {child} to {parent}"),
        Command::Destroy(n)
        | Command::Detach(n)
        | Command::Start(n)
        | Command::Stop(n)
        | Command::UseCamera(n)
        | Command::Emit(n) => write!(f, "{} {n}", command.keyword()),
        _ => unreachable!("command.rs writes the camera commands"),
    }
}

impl Command {
    /// Every object it names, in order (`self` and `other` as written; a
    /// camera's `target` or `look-at` object too).
    pub fn objects(&self) -> Vec<&str> {
        match self {
            Command::SetObject { name, .. }
            | Command::AddObject { name, .. }
            | Command::Destroy(name)
            | Command::Detach(name)
            | Command::Start(name)
            | Command::Stop(name) => vec![name],
            Command::Spawn { template, at: Some(Place::Object(at)) } => vec![template, at],
            Command::Spawn { template, .. } => vec![template],
            Command::Attach { child, parent } => vec![child, parent],
            _ => self.object().into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_object_form_reads_and_writes_back() {
        for line in [
            "set object door at 0 4.5 -2",
            "set object big red door at 0 4.5 -2 1.5",
            "set object door at 0 4.5 -2 1.5 in-out",
            "set object self color 1 0.5 0 0.25 out",
            "set object lamp #1 visible off",
            "set object door emissive 1 0.5 0 0.5 in",
            "add object lift at 0 0.25 0",
            "add object other turn 0 -15 0",
            "spawn lantern",
            "spawn lantern at 1 2.5 -3",
            "spawn lantern at dropper box",
            "destroy glass wall",
            "attach lamp #1 to platform",
            "detach self",
            "start lift",
            "stop lift",
            "use-camera wide",
            "emit open",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
        let set = Command::parse_line("SET OBJECT Door AT 1 2 3 2 In-Out").unwrap();
        let value = Value::numbers(&[1.0, 2.0, 3.0]);
        assert_eq!(
            set,
            Command::SetObject { name: "Door".into(), prop: ObjectValue::At, value, seconds: 2.0, ease: Ease::InOut }
        );
        assert_eq!(Command::parse_line("set object door at 1 2 3 0").unwrap().to_string(), "set object door at 1 2 3");
        assert_eq!(Command::parse_line("spawn a at b").unwrap().objects(), ["a", "b"]);
        assert_eq!(Command::parse_line("attach a b to c").unwrap().objects(), ["a b", "c"]);
        assert_eq!(Command::parse_line("set camera c look-at statue").unwrap().objects(), ["statue"]);
        assert!(Command::parse_line("use-camera wide").unwrap().objects().is_empty());
    }

    #[test]
    fn every_object_mistake_says_what_and_how_to_fix_it() {
        for (line, kind) in [
            ("set object", "syntax"),
            ("set object door", "unknown_property"),
            ("set object door positon 1 2 3", "unknown_property"),
            ("set object door at 1 2", "syntax"),
            ("set object door at 1 2 3 4 5 6", "syntax"),
            ("set object door at 1 2 x", "syntax"),
            ("set object door at 1 2 3 -1", "out_of_range"),
            ("set object door at 1 2 3 1 bouncy", "syntax"),
            ("set object door color 2 0 0", "out_of_range"),
            ("set object door size 0 1 1", "out_of_range"),
            ("set object door visible maybe", "syntax"),
            ("set object door visible off 1", "syntax"),
            ("set object door name x", "syntax"),
            ("set object door parent x", "syntax"),
            ("add object door visible on", "syntax"),
            ("add object door at 1", "syntax"),
            ("spawn", "syntax"),
            ("spawn lamp at", "syntax"),
            ("destroy", "syntax"),
            ("attach lamp", "syntax"),
            ("attach to platform", "syntax"),
            ("use-camera", "syntax"),
            ("emit two words", "syntax"),
        ] {
            let (k, what, fix) = Command::parse_line(line).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!what.is_empty() && !fix.is_empty(), "{line}");
        }
        let (_, _, fix) = Command::parse_line("set object door positon 1 2 3").unwrap_err();
        assert!(fix.starts_with("did you mean at?"), "{fix}");
    }
}
