//! The `check` and `format` commands on scene files, UI files, scripts and
//! pieces (by the `.ui`, `.script` and `.piece` endings), one JSON line each.
//! A piece's check lists the problems of the pieces it uses too. `check` lists
//! every problem (line, kind, what, fix) and exits 1 if any is an error; a
//! scene's check also lists the problems of its UI files, at its `ui` line;
//! a script is checked against the game's names (`script::host::SCHEMA`),
//! and a scene's check lists its scripts' problems at their `script` lines
//! ("FILE line N: ..."). `format` rewrites a scene or UI
//! file in the fixed order, refusing one with errors (it couldn't be
//! written back faithfully).

use crate::json::{self, JsonLine};
use lumel::scene_file::{self, Problem};
use lumel::{script, ui};

/// The UI actions a scene's `bind` lines run, read as the UI reads them,
/// with the screens they name looked for in the scene's UI files.
fn bound_ui_problems(scene_file: &scene_file::SceneFile, files: &[(String, ui::UiFile)]) -> Vec<Problem> {
    let mut found = Vec::new();
    for b in &scene_file.binds {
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
                let what = format!("no UI file of this scene has a screen called '{s}'");
                ("unknown_screen", what, "write the name of a screen line in the scene's UI files".into())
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
    scene_file::refuse_old_ending(path)?;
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
    } else if scene_file::parse_piece::is_piece(path) {
        let (file, problems) = scene_file::parse_piece::read_piece(path)?;
        ("objects", file.objects.len(), problems)
    } else {
        // A play script (or anything else) would read as a scene file full of errors.
        let is_scene = path.to_ascii_lowercase().ends_with(".scene")
            || std::fs::read_to_string(path).map_or(true, |t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty() && !l.starts_with('#'))
                    .is_some_and(|l| l.starts_with("lumel"))
            });
        if !is_scene {
            return Err(format!(
                "{path} is not a scene, UI file or script: check takes .scene, .ui and .script files \
                 (a play script is checked by running it: lumel play {path})"
            ));
        }
        let (scene_file, mut problems) = scene_file::read(path)?;
        let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
        // Each UI file's own problems (a screen another file has is no problem
        // here), then those across the files; at the scene's `ui` line.
        let (mut files, mut lines) = (Vec::new(), Vec::new());
        for line in &scene_file.ui {
            let Ok((file, inside)) = ui::read(&dir.join(&line.value).to_string_lossy()) else { continue };
            problems.extend(inside.into_iter().filter(|p| p.kind != "unknown_screen").map(|p| at_ui_line(line, p)));
            files.push((line.value.clone(), file));
            lines.push(line);
        }
        problems.extend(ui::across(&files).into_iter().map(|(i, p)| at_ui_line(lines[i], p)));
        problems.extend(bound_ui_problems(&scene_file, &files));
        let (found, mut values) = script_problems(&scene_file, dir);
        problems.extend(found);
        problems.extend(scene_target_problems(&scene_file, dir));
        values.extend(scene_file.game_lines.values.iter().map(|v| v.value.name.clone()));
        problems.extend(named_value_problems(&lines, &files, &values));
        problems.extend(lumel::game::tag_check::problems(&scene_file, dir));
        problems.sort_by_key(|p| p.line);
        ("objects", scene_file.objects.len(), problems)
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
    match scene_file::errors(path, &problems) {
        Some(text) => Err(text),
        None => Ok(()),
    }
}

/// Rewrites the file at `path` in the fixed order (only if that changes it).
pub fn format(path: &str) -> Result<(), String> {
    scene_file::refuse_old_ending(path)?;
    if is_script(path) {
        return Err(format!("format rewrites scene and UI files, not scripts ({path})"));
    }
    let what = match (is_ui(path), scene_file::parse_piece::is_piece(path)) {
        (true, _) => "UI file",
        (_, true) => "piece",
        _ => "scene",
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {what} {path}: {e}"))?;
    let (formatted, count_key, count, problems) = if is_ui(path) {
        let (file, problems) = ui::parse(&text);
        (file.to_text(), "elements", file.elements.len(), problems)
    } else if scene_file::parse_piece::is_piece(path) {
        let (file, problems) = scene_file::parse_piece::parse_piece(&text);
        (scene_file::parse_piece::piece_text(&file), "objects", file.objects.len(), problems)
    } else {
        let (scene_file, problems) = scene_file::parse(&text);
        (scene_file.to_text(), "objects", scene_file.objects.len(), problems)
    };
    if let Some(errors) = scene_file::errors(path, &problems) {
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

/// Every problem in the scene's scripts, each at the `script` line that
/// names its file (the first one, for a file several objects share), as
/// "FILE line N: what"; a file that can't be read is an error there.
/// Also gives back every name the scripts set with `set_value`.
fn script_problems(scene_file: &scene_file::SceneFile, dir: &std::path::Path) -> (Vec<Problem>, Vec<String>) {
    let scene_line = scene_file.script.iter().map(|s| (s.line, s.value.as_str()));
    let object_lines = scene_file.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        scene_file::Property::Script(path) => Some((p.line, path.as_str())),
        _ => None,
    });
    let mut seen: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    let mut texts = Vec::new();
    for (line, path) in scene_line.chain(object_lines) {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path);
        let full = dir.join(path);
        let Ok(text) = std::fs::read_to_string(&full) else {
            let what = format!("can't read the script {path} (looked for {})", full.display());
            let fix = "write the path relative to the scene file, or make the file";
            found.push(Problem { line, kind: "missing_script", what, fix: fix.into(), error: true });
            continue;
        };
        texts.push((line, path, text));
    }
    // A handler for an event another of the scene's scripts (or an `emit`
    // command in the scene) sends is known, not a typo.
    use lumel::control::command::Command;
    let object_commands = scene_file.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        scene_file::Property::On(rule) => Some(&rule.command),
        scene_file::Property::Do(command) => Some(command),
        _ => None,
    });
    let bound = scene_file.binds.iter().filter_map(|b| match &b.value.action {
        lumel::control::bind::BindAction::Command(c) => Some(c),
        _ => None,
    });
    let commands = scene_file.rules.iter().map(|r| &r.value.command).chain(object_commands).chain(bound);
    let mut known: Vec<String> = commands
        .filter_map(|c| match c {
            Command::Emit(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut values = Vec::new();
    for (_, _, text) in &texts {
        let compiled = script::compile_knowing("check", text, &script::host::SCHEMA, &[]);
        known.extend(compiled.emitted);
        values.extend(compiled.values_set);
    }
    for (line, path, text) in texts {
        for p in script::compile_knowing("check", &text, &script::host::SCHEMA, &known).problems {
            let what = format!("{path} line {}: {}", p.line, p.what);
            found.push(Problem { line, kind: p.kind, what, fix: p.fix, error: p.error });
        }
    }
    (found, values)
}

/// Every `load-scene NAME` in the scene's `on` lines, object commands and
/// `bind` lines whose scene file isn't there (relative to this scene's folder).
fn scene_target_problems(scene_file: &scene_file::SceneFile, dir: &std::path::Path) -> Vec<Problem> {
    use lumel::control::{bind::BindAction, command::Command};
    let rules = scene_file.rules.iter().map(|r| (r.line, &r.value.command));
    let objects = scene_file.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        scene_file::Property::On(rule) => Some((p.line, &rule.command)),
        scene_file::Property::Do(command) => Some((p.line, command)),
        _ => None,
    });
    let binds = scene_file.binds.iter().filter_map(|b| match &b.value.action {
        BindAction::Command(c) => Some((b.line, c)),
        _ => None,
    });
    let mut found = Vec::new();
    for (line, command) in rules.chain(objects).chain(binds) {
        let Command::LoadScene(name) = command else { continue };
        if let Err(what) = lumel::game::switch::scene_path(dir, name) {
            let fix = "write the scene's file name relative to this scene's folder (.scene may be left off)";
            found.push(Problem { line, kind: "missing_scene", what, fix: fix.into(), error: true });
        }
    }
    found
}

/// Every `{NAME}` in the scene's UI labels that is neither the UI's own
/// value nor a name one of the scene's scripts sets (`set_value`): a typo,
/// or a value nothing fills in. At the `ui` line of its file.
fn named_value_problems(
    lines: &[&scene_file::Placed<String>],
    files: &[(String, ui::UiFile)],
    set: &[String],
) -> Vec<Problem> {
    let mut found = Vec::new();
    for (line, (_, file)) in lines.iter().zip(files) {
        // Rows of a `repeat` read `{item}` and `{index}`.
        let repeats: Vec<String> = file
            .elements
            .iter()
            .filter(|e| e.props.iter().any(|p| matches!(p.value, ui::Prop::Repeat(..))))
            .map(|e| format!("{}/", e.path))
            .collect();
        for element in &file.elements {
            let in_row = repeats.iter().any(|r| element.path.starts_with(r));
            for prop in &element.props {
                let ui::Prop::Label(text) = &prop.value else { continue };
                for name in text.split('{').skip(1).filter_map(|s| s.split_once('}').map(|(n, _)| n)) {
                    // `{U+HEX}` is a character, not a value (the UI file's own check reads it);
                    // `{LIST.K}` is an item of the list value LIST.
                    let list = name.split_once('.').map_or(name, |(list, _)| list);
                    if ui::VALUES.contains(&name)
                        || name.starts_with("U+")
                        || set.iter().any(|s| s == list)
                        || (in_row && (name == "item" || name == "index"))
                    {
                        continue;
                    }
                    let what = format!("{{{name}}} is not a UI value and no script of this scene sets it");
                    let fix = format!(
                        "use one of: {{{}}}, or set it in a script: set_value(\"{name}\", ...)",
                        ui::VALUES.join("}, {")
                    );
                    let p = Problem { line: prop.line, kind: "unknown_value", what, fix, error: true };
                    found.push(at_ui_line(line, p));
                }
            }
        }
    }
    found
}

/// A problem in a scene's UI file, put at the scene's `ui` line that names the file.
fn at_ui_line(line: &scene_file::Placed<String>, p: Problem) -> Problem {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_by_code_point_is_not_a_missing_value() {
        let (file, _) = ui::parse("lumel ui 1\nscreen s\n  font f\ntext s/t\n  label \"{U+2192} {crates} {score}\"\n");
        let line = scene_file::Placed { line: 3, notes: Default::default(), value: "t.ui".to_string() };
        let problems = named_value_problems(&[&line], &[("t.ui".into(), file)], &[]);
        let names: Vec<&str> = problems.iter().map(|p| p.what.as_str()).collect();
        assert_eq!(names.len(), 1, "only {{crates}}: {names:?}");
        assert!(names[0].contains("{crates}"));
    }

    #[test]
    fn a_repeat_row_reads_its_item_and_index_and_a_list_its_items() {
        let text =
            "lumel ui 1\nscreen s\npanel s/list\n  repeat crates\ntext s/list/name\n  label \"{index} {item}\"\n\
                    text s/first\n  label \"{crates.1} {item}\"\n";
        let (file, problems) = ui::parse(text);
        assert!(problems.iter().all(|p| p.kind == "no_font"), "{problems:?}");
        let line = scene_file::Placed { line: 3, notes: Default::default(), value: "t.ui".to_string() };
        let problems = named_value_problems(&[&line], &[("t.ui".into(), file)], &["crates".to_string()]);
        let names: Vec<&str> = problems.iter().map(|p| p.what.as_str()).collect();
        assert_eq!(names.len(), 1, "only {{item}} outside a row: {names:?}");
        assert!(names[0].contains("{item}"));
    }
}
