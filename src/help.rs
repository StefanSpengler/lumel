//! `lumel help TOPIC` (scene, ui, play): every line a file format can have, with its words,
//! their ranges and a one-line meaning. Each format keeps its own table next
//! to its parser (`scene_file::help`, `ui::help`, `control::help`, and
//! `audio::CUE_HELP` for the `sound` line both files share); this module
//! only holds their shape and prints them. Tests beside each table prove
//! that the parser accepts every keyword the table lists and the table lists
//! every keyword the parser accepts, and that each example line reads
//! without an error, so the help can't drift from the code. Imports nothing
//! from the crate.

/// One line of a file format.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    /// The word the parser matches for this line (the keyword, a shape, an
    /// action, an option).
    pub key: &'static str,
    /// How it is written: words in CAPITALS are values, `a|b` is a choice,
    /// `[...]` may be left out.
    pub form: &'static str,
    /// What it does, its ranges and its default.
    pub meaning: &'static str,
    /// A line that reads without an error (the tests parse it).
    pub example: &'static str,
}

/// A group of lines that go in the same place in a file.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub title: &'static str,
    pub lines: &'static [Line],
}

/// Shorthand for a table entry.
pub const fn line(key: &'static str, form: &'static str, meaning: &'static str, example: &'static str) -> Line {
    Line { key, form, meaning, example }
}

/// Widest form that still gets its meaning on the same line.
const FORM_WIDTH: usize = 34;

/// The help text: a title line, the notes, then each section's lines with
/// forms in one column and meanings in the next.
pub fn text(title: &str, notes: &str, sections: &[&Section]) -> String {
    let mut out = format!("{title}\n\n{notes}\n");
    for section in sections {
        out.push_str(&format!("\n{}\n", section.title));
        for line in section.lines {
            if line.form.len() > FORM_WIDTH {
                out.push_str(&format!("  {}\n  {:FORM_WIDTH$}  {}\n", line.form, "", line.meaning));
            } else {
                out.push_str(&format!("  {:FORM_WIDTH$}  {}\n", line.form, line.meaning));
            }
        }
    }
    out
}

/// The words a match on keywords accepts, read from the parser's own source:
/// every string literal in the patterns of the outermost match arms of
/// `function` (arms that start with a literal or a tuple of one), before any
/// guard. Tests compare these with a help table.
#[cfg(test)]
pub(crate) fn arms(source: &str, function: &str) -> Vec<String> {
    let source = &source.replace('\r', ""); // a checkout may end lines with \r\n
    let start = source.find(&format!("fn {function}(")).unwrap_or_else(|| panic!("no fn {function} in the source"));
    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let indent_of_fn = source[line_start..start].len() - source[line_start..start].trim_start().len();
    let body = &source[start..];
    let end = body.find(&format!("\n{}}}\n", " ".repeat(indent_of_fn))).unwrap_or(body.len());
    let arm_lines: Vec<&str> = body[..end]
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            (t.starts_with('"') || t.starts_with("(\"")) && t.contains("=>")
        })
        .collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let outer = arm_lines.iter().map(|l| indent(l)).min().unwrap_or(0);
    let mut words = Vec::new();
    for l in arm_lines.into_iter().filter(|l| indent(l) == outer) {
        let pattern = l.split("=>").next().unwrap_or("");
        let pattern = pattern.split(" if ").next().unwrap_or(pattern);
        for (i, piece) in pattern.split('"').enumerate() {
            if i % 2 == 1 && !words.iter().any(|w| w == piece) {
                words.push(piece.to_string());
            }
        }
    }
    words
}

/// Panics naming the difference unless the table's keys and the parser's
/// words are the same set.
#[cfg(test)]
pub(crate) fn same_words(what: &str, table: &[&str], parser: &[String]) {
    let missing: Vec<&String> = parser.iter().filter(|w| !table.contains(&w.as_str())).collect();
    let extra: Vec<&&str> = table.iter().filter(|w| !parser.iter().any(|p| p == *w)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "{what}: the parser accepts {missing:?} but the help doesn't list them; the help lists {extra:?} but the parser doesn't accept them"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arms_reads_only_the_outer_patterns_before_guards() {
        let source = "fn other() {}\nfn pick(k: &str) {\n    match k {\n        \"a\" | \"b\" => 1,\n        \"c\" if k.contains(\"x\") => match k {\n            \"inner\" => 2,\n        },\n        (\"d\", []) => 3,\n    }\n}\n";
        assert_eq!(arms(source, "pick"), ["a", "b", "c", "d"]);
    }

    #[test]
    fn long_forms_get_their_own_line() {
        static LINES: [Line; 2] =
            [line("a", "a X", "short", "a 1"), line("b", "b WORD WORD WORD WORD WORD WORD WORD WORD", "long", "b")];
        let text = text("t", "n", &[&Section { title: "S", lines: &LINES }]);
        assert!(text.contains("\n  a X ") && text.contains("short\n"), "{text}");
        assert!(text.contains("WORD\n    ") && text.ends_with("long\n"), "{text}");
    }
}
