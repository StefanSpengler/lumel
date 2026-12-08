//! The commands about the scene itself (`command.rs` lists every form):
//! `set scene PROPERTY VALUE... [SECONDS [EASE]]` and `add scene PROPERTY
//! AMOUNT...`, on the properties of [`SceneValue`]. They read and write
//! back like the object commands, without a name: a scene has one sun.

use super::command::{Command, Ease, Value, Wrong, MAX_SECONDS};
use super::scene_value::SceneValue;

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

/// The words after `set scene` or `add scene` (keyword lowercase).
pub(super) fn set_or_add(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
    let form = match keyword {
        "add" => "add scene PROPERTY AMOUNT...",
        _ => "set scene PROPERTY VALUE... [SECONDS [EASE]]",
    };
    let Some((prop, rest)) = args.split_first() else {
        return Err(wrong("syntax", format!("this {keyword} line names no property"), format!("write it as {form}")));
    };
    let prop = SceneValue::from_name(prop).ok_or_else(|| {
        let what = format!("the scene has no property '{prop}'");
        wrong("unknown_property", what, format!("use one of: {}", SceneValue::names()))
    })?;
    if keyword == "add" {
        // Amounts may be negative or past the range: only their sum is kept in range.
        let Value::Numbers(amount) = prop.read_checked(rest, false)? else {
            let what = format!("add needs a number property, and {} isn't one", prop.name());
            return Err(wrong("syntax", what, "use set for on/off"));
        };
        return Ok(Command::AddScene { prop, amount });
    }
    let words = prop.count().max(1);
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
        _ => return Err(wrong("syntax", format!("this {keyword} line doesn't read"), format!("write it as {form}"))),
    };
    if (seconds > 0.0 || ease != Ease::Linear) && !prop.blends() {
        let what = format!("{} is on or off, so it can't change over time", prop.name());
        return Err(wrong("syntax", what, "drop the seconds (it switches at once)"));
    }
    Ok(Command::SetScene { prop, value, seconds, ease })
}

/// Writes a scene command back as `set_or_add` reads it.
pub(super) fn write(command: &Command, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    match command {
        Command::SetScene { prop, value, seconds, ease } => {
            write!(f, "set scene {} {}", prop.name(), prop.text(value))?;
            if *seconds != 0.0 || *ease != Ease::Linear {
                write!(f, " {seconds}")?;
            }
            if *ease != Ease::Linear {
                write!(f, " {}", ease.name())?;
            }
            Ok(())
        }
        Command::AddScene { prop, amount } => {
            write!(f, "add scene {} {}", prop.name(), prop.text(&Value::Numbers(*amount)))
        }
        _ => unreachable!("only scene commands come here"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_form_reads_and_writes_back() {
        for line in [
            "set scene sun off",
            "set scene sun-angle 90 10",
            "set scene sun-angle -40 60 12 in-out",
            "set scene sun-brightness 0.2 3",
            "set scene ambient-color 0.4 0.5 1 2 out",
            "set scene fog-density 0.05",
            "add scene sun-angle 1 0",
            "add scene ambient-brightness -0.25",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
        let c = Command::parse_line("SET Scene SUN-brightness 0.5 2 In").unwrap();
        let value = Value::numbers(&[0.5]);
        assert_eq!(c, Command::SetScene { prop: SceneValue::SunBrightness, value, seconds: 2.0, ease: Ease::In });
        assert!(c.objects().is_empty(), "it names no object");
    }

    #[test]
    fn every_scene_mistake_says_what_and_how_to_fix_it() {
        for (line, kind) in [
            ("set scene", "syntax"),
            ("set scene sunlight 1", "unknown_property"),
            ("set scene sun-color 1 1", "syntax"),
            ("set scene sun-color 2 1 1", "out_of_range"),
            ("set scene sun-angle 0 100", "out_of_range"),
            ("set scene sun maybe", "syntax"),
            ("set scene sun off 2", "syntax"),
            ("set scene fog-density 0.1 -1", "out_of_range"),
            ("set scene fog-density 0.1 1 bouncy", "syntax"),
            ("set scene fog-density 0.1 1 in 3", "syntax"),
            ("add scene sun on", "syntax"),
            ("add scene sun-angle 1", "syntax"),
        ] {
            let (k, what, fix) = Command::parse_line(line).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!what.is_empty() && !fix.is_empty(), "{line}");
        }
    }
}
