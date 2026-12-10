//! Writing a replay's hashes, version and check mark back into the script's
//! own text: every other line stays as written (comments, expects, a
//! hand-written script's spacing), only the `engine`, `check` and `hashes`
//! lines are replaced.

use lumel::control::script::{split_comment, Script};

/// `text` with the `engine`, `check` and `hashes` lines of `script` instead of its own.
pub fn with_marks(text: &str, script: &Script) -> String {
    let ours = |line: &str| {
        let word = split_comment(line).0.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        matches!(word.as_str(), "engine" | "check" | "hashes")
    };
    let lines: Vec<&str> = text.lines().filter(|l| !ours(l)).collect();
    // After the comments and blank lines at the top.
    let top = lines.iter().take_while(|l| split_comment(l).0.trim().is_empty()).count();
    let mut out = String::new();
    for line in &lines[..top] {
        out += line;
        out += "\n";
    }
    let marks = Script { engine: script.engine.clone(), check: script.check, ..Script::default() }.to_text();
    // `to_text` of a script with no steps: its header comment, then the marks.
    out.extend(marks.lines().skip(1).map(|l| format!("{l}\n")));
    for line in &lines[top..] {
        out += line;
        out += "\n";
    }
    let hashes = Script { hashes: script.hashes.clone(), ..Script::default() }.to_text();
    out.extend(hashes.lines().skip(1).map(|l| format!("{l}\n")));
    out
}

/// Rewrites the file at `path` with `script`'s marks (see [`with_marks`]).
pub fn write_back(path: &str, script: &Script) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
    let new = with_marks(&text, script);
    // What was read must still read as the same steps: never lose a line by rewriting.
    let back = Script::parse(&new).map_err(|e| format!("rewriting {path} broke it ({e}); left as it was"))?;
    if back.steps != script.steps || back.hashes != script.hashes {
        return Err(format!("rewriting {path} would change its steps; left as it was"));
    }
    std::fs::write(path, new).map_err(|e| format!("can't write {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_replace_their_own_lines_and_keep_everything_else() {
        let text = "# my run\n\nscene a.scene\nhold W 2 # forward\nexpect score 0\nhashes 1 00000001 00000002\n";
        let script = Script {
            engine: Some("9.9.9".into()),
            check: true,
            hashes: vec![0xa, 0xb],
            ..Script::parse(text).unwrap()
        };
        let new = with_marks(text, &script);
        assert_eq!(
            new,
            "# my run\n\nengine 9.9.9\ncheck\nscene a.scene\nhold W 2 # forward\nexpect score 0\nhashes 1 0000000a 0000000b\n"
        );
        assert_eq!(Script::parse(&new).unwrap(), script);
        let unmarked = Script { engine: None, check: false, hashes: vec![], ..script };
        assert_eq!(with_marks(&new, &unmarked), "# my run\n\nscene a.scene\nhold W 2 # forward\nexpect score 0\n");
    }
}
