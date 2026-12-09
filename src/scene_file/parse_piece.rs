//! Piece files (`.piece`): reading one with its own rules, checking it
//! with every piece it uses, and writing it back in the fixed order. A piece
//! file is a scene's object blocks under the header `lumel piece 1`, read by
//! the scene reader itself, so every object line means the same in both.
//! Its own rules: nothing but objects; the first object is the root and has
//! no `parent` line; every name is one word without dots (parts are reached
//! as `NAME.PART`); every `parent` names a part of the same piece, without loops.

use super::pieces::EXTENSION;
use super::values::bad;
use super::{Problem, Property, SceneFile, VERSION};

/// The first line of every piece file.
pub const HEADER: &str = "lumel piece 1";

/// Reads a piece file's text: its objects (the first is the root) and
/// every problem, each with its line and fix. Usable only without errors.
pub fn parse_piece(text: &str) -> (SceneFile, Vec<Problem>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let code = |l: &str| crate::control::script::split_comment(l).0.trim().to_string();
    let Some(first) = lines.iter().position(|l| !code(l).is_empty()) else {
        let b = bad("syntax", "the file is empty; a piece file starts with 'lumel piece 1'", "add that line");
        return (SceneFile::default(), vec![problem(1, b)]);
    };
    let words: Vec<String> = code(lines[first]).split_whitespace().map(str::to_ascii_lowercase).collect();
    let mut problems = Vec::new();
    let header = words.len() >= 2 && words[0] == "lumel" && words[1] == "piece";
    if !header {
        let b = bad("syntax", "a piece file starts with the line 'lumel piece 1'", "add 'lumel piece 1' at the top");
        problems.push(problem(first + 1, b));
    } else if words.len() != 3 || words[2] != VERSION.to_string() {
        let n = words.get(2).map_or("nothing", String::as_str);
        let b = bad("version", format!("'{n}' is not a piece version this lumel reads"), format!("write '{HEADER}'"));
        problems.push(problem(first + 1, b));
    }
    // Read as a scene: the header line becomes a scene's (its comment kept), so lines keep their numbers.
    let mut as_scene: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    if header {
        let comment = crate::control::script::split_comment(lines[first]).1;
        as_scene[first] = format!("lumel scene {VERSION}{}", comment.map_or(String::new(), |c| format!(" #{c}")));
    } else {
        as_scene.insert(0, format!("lumel scene {VERSION}"));
    }
    let (file, mut found) = super::parse(&as_scene.join("\n"));
    if !header {
        // The inserted header moved every line down one.
        found.iter_mut().for_each(|p| p.line = p.line.saturating_sub(1).max(1));
    }
    // A piece's masks may name layers the scenes placing it define.
    problems.extend(found.into_iter().filter(|p| p.kind != "unknown_layer"));
    let objects_from = lines.iter().position(|l| code(l).split_whitespace().next() == Some("object"));
    let lines_above = (first + 1..objects_from.unwrap_or(lines.len())).filter(|&i| !code(lines[i]).is_empty());
    for i in lines_above {
        let keyword = code(lines[i]).split_whitespace().next().unwrap_or_default().to_string();
        let what = format!("a piece holds only objects, so '{keyword}' can't be here");
        problems.push(problem(i + 1, bad("piece_line", what, "put it in the scene that places the piece")));
    }
    problems.extend(rules(&file));
    problems.sort_by_key(|p| p.line);
    (file, problems)
}

fn problem(line: usize, (kind, what, fix): super::values::Bad) -> Problem {
    Problem { line, kind, what, fix, error: true }
}

/// A piece's own rules: its root, its names, its parents.
fn rules(file: &SceneFile) -> Vec<Problem> {
    let mut found = Vec::new();
    let Some(root) = file.objects.first() else {
        let b = bad("piece_line", "a piece needs at least one object", "add an object block; the first is the root");
        return vec![problem(1, b)];
    };
    let names: Vec<&str> = file.objects.iter().map(|o| o.name.as_str()).collect();
    for o in &file.objects {
        if o.name.contains('.') || o.name.contains(char::is_whitespace) {
            let what = format!("'{}' is not a one-word name without dots", o.name);
            let fix = "rename it (parts are reached by name: door3.panel)";
            found.push(problem(o.line, bad("piece_name", what, fix)));
        }
        let Some(p) = o.properties.iter().find(|p| matches!(p.value, Property::Parent(_))) else { continue };
        let Property::Parent(name) = &p.value else { unreachable!("found above") };
        if std::ptr::eq(o, root) {
            let what = format!("'{}' is the root (the first object), so it can't have a parent line", o.name);
            found.push(problem(p.line, bad("piece_line", what, "drop the line, or put another object first")));
        } else if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            let what =
                format!("parent names '{name}', which is not a part of this piece (its parts: {})", names.join(", "));
            found.push(problem(p.line, bad("missing_object", what, "name one of its parts")));
        }
    }
    found
}

/// The piece as text, in the fixed order of `lumel format`.
pub fn piece_text(file: &SceneFile) -> String {
    let scene = format!("lumel scene {VERSION}");
    let mut done = false;
    let mut out = String::new();
    for line in file.to_text().lines() {
        match line.strip_prefix(&scene) {
            Some(rest) if !done => {
                done = true;
                out += HEADER;
                out += rest;
            }
            _ => out += line,
        }
        out.push('\n');
    }
    out
}

/// Whether `path` names a piece file (by its ending).
pub fn is_piece(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(EXTENSION)
}

/// Reads the piece file at `path`: the piece and every problem in it and
/// in the pieces it uses (nested ones at the line placing them), as
/// `lumel check` lists them. `Err` only if the file can't be read.
pub fn read_piece(path: &str) -> Result<(SceneFile, Vec<Problem>), String> {
    let text = crate::assets::read_to_string(path).map_err(|e| format!("can't read piece {path}: {e}"))?;
    let (file, mut problems) = parse_piece(&text);
    if !problems.iter().any(|p| p.error) {
        let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
        let me = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        problems.extend(super::expand::check_piece(&file, dir, &me));
        problems.sort_by_key(|p| p.line);
    }
    Ok((file, problems))
}
