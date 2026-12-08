//! The walk map lines, all above the first object (`nav` makes the map,
//! `game::walkmap` keeps it with the world):
//!
//! ```text
//! walkmap [radius R] [height H] [climb C] [slope DEGREES] [cell C]
//!                          the scene has a walk map, for a walker this size (defaults: the
//!                          player's body, 0.35 by 1.8, climb 0.3, slope 45, columns 0.25 m)
//! walkmap avoid TAG...     routes never step on objects with any of these tags
//! walkmap cost TAG N       stepping on an object with this tag costs N times plain ground (2 to 255)
//! ```
//!
//! Any of these lines gives the scene a walk map. Saved in that order: the
//! size line, then the avoid lines, then the cost lines, each in file order.

use super::values::{bad, Bad};
use super::{Notes, Placed, SceneFile};
use crate::nav::Settings;

/// One walkmap line.
#[derive(Clone, Debug, PartialEq)]
pub enum WalkmapLine {
    Size(Settings),
    Avoid(Vec<String>),
    Cost(String, u8),
}

/// The words a size line takes, each with its range (low, high, above low only).
const WORDS: [(&str, f32, f32, bool); 5] = [
    ("radius", 0.0, 50.0, true),
    ("height", 0.0, 100.0, true),
    ("climb", 0.0, 10.0, false),
    ("slope", 0.0, 89.0, false),
    ("cell", 0.05, 10.0, false),
];

fn field(s: &mut Settings, i: usize) -> &mut f32 {
    [&mut s.radius, &mut s.height, &mut s.climb, &mut s.slope, &mut s.cell][i]
}

const FORM: &str = "walkmap radius 0.35 height 1.8 climb 0.3 slope 45 cell 0.25, walkmap avoid TAG... or \
                    walkmap cost TAG N";

fn syntax(what: impl Into<String>) -> Bad {
    bad("syntax", what, format!("write it like '{FORM}'"))
}

/// A tag name as `tag` lines take it, lowercase.
fn tag(word: &str) -> Result<String, Bad> {
    match crate::game::bad_tag_name(word) {
        Some(what) => Err(bad("syntax", what, "write one-word tag names")),
        None => Ok(word.to_ascii_lowercase()),
    }
}

fn size(words: &[&str]) -> Result<Settings, Bad> {
    let mut s = Settings::default();
    let mut seen = [false; 5];
    for pair in words.chunks(2) {
        let [word, value] = pair else { return Err(syntax(format!("'{}' needs a number after it", pair[0]))) };
        let Some(i) = WORDS.iter().position(|w| w.0.eq_ignore_ascii_case(word)) else {
            return Err(syntax(format!("a walkmap line has no '{word}'")));
        };
        if std::mem::replace(&mut seen[i], true) {
            return Err(bad("duplicate_property", format!("{word} is given twice"), format!("keep one {word}")));
        }
        let v = super::values::number(value)?;
        let (name, lo, hi, above) = WORDS[i];
        let ok = v <= hi && if above { v > lo } else { v >= lo };
        let range = format!("{} {lo} to {hi}", if above { "above" } else { "from" });
        *field(&mut s, i) = super::values::limit(v, ok, &format!("the walk map's {name}"), &range)?;
    }
    Ok(s)
}

/// Reads a `walkmap` line into `scene_file`.
pub(super) fn read(scene_file: &mut SceneFile, args: &[&str], line: usize, notes: Notes) -> Result<(), Bad> {
    if !scene_file.objects.is_empty() {
        return Err(bad("syntax", "walkmap must come before the first object", "move it under the header"));
    }
    let value = match args {
        [avoid, tags @ ..] if avoid.eq_ignore_ascii_case("avoid") => {
            if tags.is_empty() {
                return Err(syntax("walkmap avoid needs tag names"));
            }
            WalkmapLine::Avoid(tags.iter().map(|t| tag(t)).collect::<Result<_, _>>()?)
        }
        [cost, rest @ ..] if cost.eq_ignore_ascii_case("cost") => {
            let [name, n] = rest else { return Err(syntax("walkmap cost needs a tag and a number")) };
            let n = super::values::whole(n)?;
            let n = super::values::limit(n, (2..=255).contains(&n), "a walk map cost", "from 2 to 255")?;
            let name = tag(name)?;
            let lines = &scene_file.walkmap;
            if let Some(first) = lines.iter().find(|l| matches!(&l.value, WalkmapLine::Cost(t, _) if *t == name)) {
                let what = format!("the cost of {name} is set twice (first on line {})", first.line);
                return Err(bad("duplicate_property", what, "keep one cost line for each tag"));
            }
            WalkmapLine::Cost(name, n as u8)
        }
        words => {
            if let Some(first) = scene_file.walkmap.iter().find(|l| matches!(l.value, WalkmapLine::Size(_))) {
                let what = format!("the walk map's size is set twice (first on line {})", first.line);
                return Err(bad("duplicate_property", what, "keep one walkmap size line"));
            }
            WalkmapLine::Size(size(words)?)
        }
    };
    scene_file.walkmap.push(Placed { line, notes, value });
    Ok(())
}

impl WalkmapLine {
    fn rank(&self) -> u8 {
        match self {
            WalkmapLine::Size(_) => 0,
            WalkmapLine::Avoid(_) => 1,
            WalkmapLine::Cost(..) => 2,
        }
    }

    /// The line as a saved file writes it (numbers read back to the same bits).
    pub fn text(&self) -> String {
        match self {
            WalkmapLine::Size(s) => {
                let (mut s, mut d) = (*s, Settings::default());
                let mut out = String::from("walkmap");
                for (i, w) in WORDS.iter().enumerate() {
                    let v = *field(&mut s, i);
                    if v.to_bits() != field(&mut d, i).to_bits() {
                        out += &format!(" {} {}", w.0, super::write::number(v));
                    }
                }
                out
            }
            WalkmapLine::Avoid(tags) => format!("walkmap avoid {}", tags.join(" ")),
            WalkmapLine::Cost(tag, n) => format!("walkmap cost {tag} {n}"),
        }
    }
}

/// What a scene's walkmap lines ask for together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WalkmapAsk {
    pub settings: Settings,
    /// Tags routes never step on.
    pub avoid: Vec<String>,
    /// Tags and what stepping on them costs.
    pub cost: Vec<(String, u8)>,
}

impl SceneFile {
    /// The walk map this scene asks for, if it has any walkmap line.
    pub fn walkmap(&self) -> Option<WalkmapAsk> {
        if self.walkmap.is_empty() {
            return None;
        }
        let mut ask = WalkmapAsk::default();
        for l in &self.walkmap {
            match &l.value {
                WalkmapLine::Size(s) => ask.settings = *s,
                WalkmapLine::Avoid(tags) => ask.avoid.extend(tags.iter().cloned()),
                WalkmapLine::Cost(tag, n) => ask.cost.push((tag.clone(), *n)),
            }
        }
        Some(ask)
    }

    /// The walkmap lines in their saved order, with their comments.
    pub(super) fn walkmap_text(&self) -> Vec<(String, &Notes)> {
        let mut lines: Vec<_> = self.walkmap.iter().collect();
        lines.sort_by_key(|l| l.value.rank());
        lines.into_iter().map(|l| (l.value.text(), &l.notes)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;

    #[test]
    fn walkmap_lines_read_and_write_back_in_their_order() {
        let text = "lumel scene 1\nwalkmap cost mud 3\nwalkmap avoid Lava water\nwalkmap radius 0.5 cell 0.3\n\
                    object a\n  shape box\n  walker height 1.2\n";
        let (scene_file, problems) = parse(text);
        assert!(problems.is_empty(), "{problems:?}");
        let saved = scene_file.to_text();
        assert!(saved
            .starts_with("lumel scene 1\nwalkmap radius 0.5 cell 0.3\nwalkmap avoid lava water\nwalkmap cost mud 3\n"));
        assert!(saved.contains("  walker height 1.2\n"), "{saved}");
        assert_eq!(parse(&saved).0.to_text(), saved);
        let ask = scene_file.walkmap().unwrap();
        assert_eq!((ask.settings.radius, ask.settings.cell, ask.settings.height), (0.5, 0.3, 1.8));
        assert_eq!((ask.avoid, ask.cost), (vec!["lava".to_string(), "water".into()], vec![("mud".to_string(), 3)]));
        assert_eq!(parse("lumel scene 1\nwalkmap\n").0.to_text(), "lumel scene 1\nwalkmap\n");
        assert!(parse("lumel scene 1\n").0.walkmap().is_none());
        let walker = parse("lumel scene 1\nobject a\n  walker\n").0;
        assert_eq!(walker.to_text(), "lumel scene 1\n\nobject a\n  walker\n");
    }

    #[test]
    fn every_bad_walkmap_and_walker_line_says_what_and_how() {
        for line in [
            "walkmap radius",
            "walkmap speed 2",
            "walkmap cell 0.01",
            "walkmap slope 90",
            "walkmap avoid",
            "walkmap cost mud",
            "walkmap cost mud 1",
            "walkmap cost mud 300",
            "walkmap radius 1 radius 2",
            "object a\n  walker radius 0",
            "object a\n  walker jump 2",
        ] {
            let (_, problems) = parse(&format!("lumel scene 1\n{line}\n"));
            assert!(problems.iter().any(|p| p.error && !p.fix.is_empty()), "{line}: {problems:?}");
        }
        let (_, problems) = parse("lumel scene 1\nwalkmap\nwalkmap cell 1\nwalkmap cost a 2\nwalkmap cost a 3\n");
        assert_eq!(problems.iter().filter(|p| p.kind == "duplicate_property").count(), 2, "{problems:?}");
        let (_, problems) = parse("lumel scene 1\nobject a\n  shape box\nwalkmap\n");
        assert!(problems.iter().any(|p| p.what.contains("before the first object")), "{problems:?}");
    }
}
