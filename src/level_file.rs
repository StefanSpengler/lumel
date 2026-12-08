//! The `check` and `format` commands on level files, UI files and scripts
//! (by the `.ui` and `.script` endings), one JSON line each. `check` lists
//! every problem (line, kind, what, fix) and exits 1 if any is an error; a
//! level's check also lists the problems of its UI files, at its `ui` line;
//! a script is checked against the game's names (`script::host::SCHEMA`),
//! and a level's check lists its scripts' problems at their `script` lines
//! ("FILE line N: ..."). `format` rewrites a level or UI
//! file in the fixed order, refusing one with errors (it couldn't be
//! written back faithfully).

use crate::json::{self, JsonLine};
use lumel::level::{self, Problem};
use lumel::{script, ui};

/// The UI actions a level's `bind` lines run, read as the UI reads them,
/// with the screens they name looked for in the level's UI files.
fn bound_ui_problems(level: &level::Level, files: &[(String, ui::UiFile)]) -> Vec<Problem> {
    let mut found = Vec::new();
    for b in &level.binds {
        let lumel::control::bind::BindAction::Ui(words) = &b.value.action else { continue };
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (kind, what, fix) = match ui::read_action(&words) {
            Err(bad) => bad,
            Ok(ui::Action::Show(s) | ui::Action::Hide(s) | ui::Action::Toggle(s))
                if !files.is_empty()
                    && !files
                        .iter()
                        .flat_map(|(_, f)| &f.elements)
                        .any(|e| e.kind == ui::Kind::Screen && e.path == s) =>
            {
                let what = format!("no UI file of this level has a screen called '{s}'");
                ("unknown_screen", what, "write the name of a screen line in the level's UI files".into())
            }
            Ok(_) => continue,
        };
        found.push(Problem { line: b.line, kind, what, fix, error: true });
    }
    found
}

fn is_ui(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".ui")
}

fn is_script(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".script")
}

/// Prints every problem in the file at `path`; `Err` (exit 1) if any is an error.
pub fn check(path: &str) -> Result<(), String> {
    let (count_key, count, problems) = if is_script(path) {
        let text = std::fs::read_to_string(path).map_err(|e| format!("can't read script {path}: {e}"))?;
        let problems = script::check(&text, &script::host::SCHEMA)
            .into_iter()
            .map(|p| Problem { line: p.line, kind: p.kind, what: p.what, fix: p.fix, error: p.error })
            .collect();
        ("lines", text.lines().count(), problems)
    } else if is_ui(path) {
        let (file, problems) = ui::read(path)?;
        ("elements", file.elements.len(), problems)
    } else {
        let (level, mut problems) = level::read(path)?;
        let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
        // Each UI file's own problems (a screen another file has is no problem
        // here), then those across the files; at the level's `ui` line.
        let (mut files, mut lines) = (Vec::new(), Vec::new());
        for line in &level.ui {
            let Ok((file, inside)) = ui::read(&dir.join(&line.value).to_string_lossy()) else { continue };
            problems.extend(inside.into_iter().filter(|p| p.kind != "unknown_screen").map(|p| at_ui_line(line, p)));
            files.push((line.value.clone(), file));
            lines.push(line);
        }
        problems.extend(ui::across(&files).into_iter().map(|(i, p)| at_ui_line(lines[i], p)));
        problems.extend(bound_ui_problems(&level, &files));
        problems.extend(script_problems(&level, dir));
        problems.sort_by_key(|p| p.line);
        ("objects", level.objects.len(), problems)
    };
    let errors = problems.iter().filter(|p| p.error).count();
    let line = JsonLine::start()
        .str("command", "check")
        .str("file", path)
        .bool("ok", errors == 0)
        .int(count_key, count)
        .int("errors", errors)
        .int("warnings", problems.len() - errors)
        .raw("problems", &json::array(problems.iter().map(problem_json)));
    println!("{}", line.finish());
    match level::errors(path, &problems) {
        Some(text) => Err(text),
        None => Ok(()),
    }
}

/// Rewrites the file at `path` in the fixed order (only if that changes it).
pub fn format(path: &str) -> Result<(), String> {
    if is_script(path) {
        return Err(format!("format rewrites level and UI files, not scripts ({path})"));
    }
    let what = if is_ui(path) { "UI file" } else { "level" };
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {what} {path}: {e}"))?;
    let (formatted, count_key, count, problems) = if is_ui(path) {
        let (file, problems) = ui::parse(&text);
        (file.to_text(), "elements", file.elements.len(), problems)
    } else {
        let (level, problems) = level::parse(&text);
        (level.to_text(), "objects", level.objects.len(), problems)
    };
    if let Some(errors) = level::errors(path, &problems) {
        return Err(format!("{errors}\nformat only rewrites a {what} without errors"));
    }
    let changed = formatted != text;
    if changed {
        std::fs::write(path, &formatted).map_err(|e| format!("can't write {path}: {e}"))?;
    }
    let line = JsonLine::start()
        .str("command", "format")
        .str("file", path)
        .bool("changed", changed)
        .int(count_key, count)
        .int("warnings", problems.len());
    println!("{}", line.finish());
    Ok(())
}

/// Every problem in the level's scripts, each at the `script` line that
/// names its file (the first one, for a file several objects share), as
/// "FILE line N: what"; a file that can't be read is an error there.
fn script_problems(level: &level::Level, dir: &std::path::Path) -> Vec<Problem> {
    let level_line = level.script.iter().map(|s| (s.line, s.value.as_str()));
    let object_lines = level.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        level::Property::Script(path) => Some((p.line, path.as_str())),
        _ => None,
    });
    let mut seen: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    let mut texts = Vec::new();
    for (line, path) in level_line.chain(object_lines) {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path);
        let full = dir.join(path);
        let Ok(text) = std::fs::read_to_string(&full) else {
            let what = format!("can't read the script {path} (looked for {})", full.display());
            let fix = "write the path relative to the level file, or make the file";
            found.push(Problem { line, kind: "missing_script", what, fix: fix.into(), error: true });
            continue;
        };
        texts.push((line, path, text));
    }
    // A handler for an event another of the level's scripts (or an `emit`
    // rule) sends is known, not a typo.
    let mut known: Vec<String> = level
        .rules
        .iter()
        .filter_map(|r| match &r.value.command {
            lumel::control::command::Command::Emit(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    for (_, _, text) in &texts {
        known.extend(script::compile_knowing("check", text, &script::host::SCHEMA, &[]).2);
    }
    for (line, path, text) in texts {
        let (_, problems, _) = script::compile_knowing("check", &text, &script::host::SCHEMA, &known);
        for p in problems {
            let what = format!("{path} line {}: {}", p.line, p.what);
            found.push(Problem { line, kind: p.kind, what, fix: p.fix, error: p.error });
        }
    }
    found
}

/// A problem in a level's UI file, put at the level's `ui` line that names the file.
fn at_ui_line(line: &level::Placed<String>, p: Problem) -> Problem {
    Problem { line: line.line, what: format!("{} line {}: {}", line.value, p.line, p.what), ..p }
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
