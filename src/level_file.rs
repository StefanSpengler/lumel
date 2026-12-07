//! The `check` and `format` commands on level files, one JSON line each.
//! `check` lists every problem (line, kind, what, fix) and exits 1 if any is
//! an error; `format` rewrites a level in the fixed order, refusing one with
//! errors (it couldn't be written back faithfully).

use crate::json::{self, JsonLine};
use lumel::level::{self, Problem};

/// Prints every problem in the level at `path`; `Err` (exit 1) if any is an error.
pub fn check(path: &str) -> Result<(), String> {
    let (level, problems) = level::read(path)?;
    let errors = problems.iter().filter(|p| p.error).count();
    let line = JsonLine::start()
        .str("command", "check")
        .str("file", path)
        .bool("ok", errors == 0)
        .int("objects", level.objects.len())
        .int("errors", errors)
        .int("warnings", problems.len() - errors)
        .raw("problems", &json::array(problems.iter().map(problem_json)));
    println!("{}", line.finish());
    match level::errors(path, &problems) {
        Some(text) => Err(text),
        None => Ok(()),
    }
}

/// Rewrites the level at `path` in the fixed order (only if that changes it).
pub fn format(path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read level {path}: {e}"))?;
    let (level, problems) = level::parse(&text);
    if let Some(errors) = level::errors(path, &problems) {
        return Err(format!("{errors}\nformat only rewrites a level without errors"));
    }
    let formatted = level.to_text();
    let changed = formatted != text;
    if changed {
        std::fs::write(path, &formatted).map_err(|e| format!("can't write {path}: {e}"))?;
    }
    let line = JsonLine::start()
        .str("command", "format")
        .str("file", path)
        .bool("changed", changed)
        .int("objects", level.objects.len())
        .int("warnings", problems.len());
    println!("{}", line.finish());
    Ok(())
}

fn problem_json(p: &Problem) -> String {
    JsonLine::start()
        .int("line", p.line)
        .str("kind", p.kind)
        .bool("error", p.error)
        .str("what", &p.what)
        .str("fix", &p.fix)
        .finish()
}
