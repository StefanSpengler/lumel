//! The lines about the game a scene belongs to, all above the first object:
//!
//! ```text
//! game NAME...              the game's name: its saves go in Saved Games\Lumel\NAME
//!                           (no line: the scene's folder name)
//! save-version N            the version save files written in this scene get (default 0);
//!                           on_save_loaded hands a loaded file's version, so a script can upgrade it
//! value NAME START [keep]   a named game value (as set_value makes) at the start: a number,
//!                           "text" (no # inside: that starts a comment) or true/false;
//!                           keep: it carries over to every scene loaded after this one
//! ```
//!
//! `game::switch` uses them; the values are written as save files write
//! them (`save::text`).

use super::values::{bad, Bad};
use super::{Notes, Placed, SceneFile};
use crate::save::{self, Saved};

/// A `value` line.
#[derive(Clone, Debug, PartialEq)]
pub struct StartValue {
    pub name: String,
    pub start: Saved,
    /// It carries over when another scene loads (and on a restart).
    pub keep: bool,
}

/// The scene's game lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLines {
    pub game: Option<Placed<String>>,
    pub save_version: Option<Placed<u32>>,
    pub values: Vec<Placed<StartValue>>,
}

/// The keywords this file reads.
pub const KEYWORDS: [&str; 3] = ["game", "save-version", "value"];

/// Reads one of [`KEYWORDS`] into `scene_file`.
pub(super) fn read(
    scene_file: &mut SceneFile,
    keyword: &str,
    args: &[&str],
    line: usize,
    notes: Notes,
) -> Result<(), Bad> {
    if !scene_file.objects.is_empty() {
        return Err(bad("syntax", format!("{keyword} must come before the first object"), "move it under the header"));
    }
    let lines = &mut scene_file.game_lines;
    let twice = |first: usize| {
        bad(
            "duplicate_property",
            format!("{keyword} is set twice (first on line {first})"),
            format!("keep one {keyword} line"),
        )
    };
    match keyword {
        "game" => {
            if let Some(first) = &lines.game {
                return Err(twice(first.line));
            }
            if args.is_empty() {
                return Err(bad("syntax", "game needs a name", "write it like 'game Coin Hunt'"));
            }
            lines.game = Some(Placed { line, notes, value: args.join(" ") });
        }
        "save-version" => {
            if let Some(first) = &lines.save_version {
                return Err(twice(first.line));
            }
            let value = match args {
                [n] => n.parse::<u32>().ok(),
                _ => None,
            };
            let what = "save-version needs one whole number from 0 up";
            lines.save_version = Some(Placed {
                line,
                notes,
                value: value.ok_or_else(|| bad("syntax", what, "write it like 'save-version 2'"))?,
            });
        }
        _ => {
            let form = "write it like 'value coins 0 keep', 'value name \"Ann\"' or 'value won false'";
            let (keep, rest) = match args.split_last() {
                Some((&"keep", rest)) => (true, rest),
                _ => (false, args),
            };
            let [name, start @ ..] = rest else { return Err(bad("syntax", "value needs a name and a start", form)) };
            if !save::value_name(name) {
                let what = format!("'{name}' is not a value name (letters, digits and _, at most 64)");
                return Err(bad("syntax", what, form));
            }
            if start.is_empty() {
                return Err(bad("syntax", format!("value {name} needs a start"), form));
            }
            let start = crate::save::text::read_value(&start.join(" "))
                .map_err(|e| bad("syntax", format!("value {name}: {e}"), form))?;
            if let Some(first) = lines.values.iter().find(|v| v.value.name == *name) {
                let what = format!("value {name} is set twice (first on line {})", first.line);
                return Err(bad("duplicate_property", what, "keep one value line for each name"));
            }
            lines.values.push(Placed { line, notes, value: StartValue { name: name.to_string(), start, keep } });
        }
    }
    Ok(())
}

impl GameLines {
    /// The lines as `lumel format` saves them: game, save-version, then the values in file order.
    pub(super) fn text(&self) -> Vec<(String, &Notes)> {
        let mut out = Vec::new();
        if let Some(g) = &self.game {
            out.push((format!("game {}", g.value), &g.notes));
        }
        if let Some(v) = &self.save_version {
            out.push((format!("save-version {}", v.value), &v.notes));
        }
        for v in &self.values {
            let keep = if v.value.keep { " keep" } else { "" };
            out.push((format!("value {} {}{keep}", v.value.name, save::text::value_text(&v.value.start)), &v.notes));
        }
        out
    }

    /// The same lines without their comments (for the fingerprint).
    pub(super) fn bare(&mut self) {
        let notes = self.game.iter_mut().map(|p| &mut p.notes);
        let notes = notes.chain(self.save_version.iter_mut().map(|p| &mut p.notes));
        for n in notes.chain(self.values.iter_mut().map(|p| &mut p.notes)) {
            *n = Notes::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;

    #[test]
    fn game_lines_read_and_write_back() {
        let text = "lumel scene 1\ngame Coin Hunt\nsave-version 2\nvalue coins 0 keep\nvalue name \"A \\\"b\\\" c\"\nvalue won false\nvalue speed -1.5\n";
        let (scene_file, problems) = parse(text);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(scene_file.to_text(), text);
        let lines = &scene_file.game_lines;
        assert_eq!(lines.game.as_ref().unwrap().value, "Coin Hunt");
        assert_eq!(lines.save_version.as_ref().unwrap().value, 2);
        assert!(lines.values[0].value.keep && !lines.values[1].value.keep);
        assert_eq!(lines.values[1].value.start, crate::save::Saved::Text("A \"b\" c".into()));
    }

    #[test]
    fn every_bad_game_line_says_what_and_how() {
        for line in [
            "game",
            "save-version",
            "save-version -1",
            "save-version 1.5",
            "value",
            "value coins",
            "value coins keep",
            "value bad-name 1",
            "value coins x",
            "value coins \"open",
        ] {
            let (_, problems) = parse(&format!("lumel scene 1\n{line}\n"));
            assert!(problems.iter().any(|p| p.error && p.line == 2 && !p.fix.is_empty()), "{line}: {problems:?}");
        }
        let (_, problems) = parse("lumel scene 1\nvalue a 1\nvalue a 2\ngame x\ngame y\n");
        assert_eq!(problems.iter().filter(|p| p.kind == "duplicate_property").count(), 2, "{problems:?}");
        let (_, problems) = parse("lumel scene 1\nobject a\n  shape box\nvalue a 1\n");
        assert!(problems.iter().any(|p| p.what.contains("before the first object")), "{problems:?}");
    }
}
