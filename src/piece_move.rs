//! `lumel move-piece OLD.piece NEW.piece`: moves (or renames) a piece file
//! and rewrites every reference to it, so naming pieces by path stays safe
//! (the reason pieces are named by path, not by hidden IDs, is in
//! `lumel::scene_file::pieces`). It looks at every scene, piece and script
//! under the current folder (folders starting with `.` and `target` left
//! out) and rewrites: each `use` line that reaches OLD, each spawn command
//! naming it, each `spawn("...")` in a scene's scripts naming it (relative
//! to that scene), and, when the piece changes folder, the piece's own
//! relative paths (models, images, scripts, uses). Only the path on each
//! line changes: comments, order and spacing stay. Nothing is written
//! until every file is read; then the files, then the move; one JSON line.

use crate::json::JsonLine;
use lumel::scene_file::parse_piece::{is_piece, parse_piece};
use lumel::scene_file::pieces::{folder, join, relative};
use lumel::scene_file::{parse, Property, SceneFile, Shape};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Every scene, piece and script file under `root`, as `/`-separated paths from it, sorted.
fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&dir)) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = dir.join(&name);
            if entry.path().is_dir() {
                if !name.starts_with('.') && name != "target" {
                    todo.push(rel);
                }
            } else if [".scene", ".piece", ".script"].iter().any(|e| name.to_ascii_lowercase().ends_with(e)) {
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// `path` (from the current folder `root`, or absolute inside it) as a
/// `/`-separated path from `root`, as references are matched.
fn inside(root: &Path, path: &str) -> Result<String, String> {
    let slashed = path.replace('\\', "/");
    let rel = if Path::new(path).is_absolute() {
        let base = format!("{}/", root.to_string_lossy().replace('\\', "/").trim_end_matches('/'));
        match slashed.get(..base.len()) {
            Some(start) if start.eq_ignore_ascii_case(&base) => slashed[base.len()..].to_string(),
            _ => return Err(format!("{path} is not inside the current folder; move-piece works inside it")),
        }
    } else {
        slashed
    };
    let rel = join("", &rel);
    if rel.starts_with("..") || rel.is_empty() {
        return Err(format!("{path} is not inside the current folder; move-piece works inside it"));
    }
    Ok(rel)
}

/// Line `line` (from 1) of `text` with the first `from` in its code part replaced by `to`.
fn replace_on_line(text: &str, line: usize, from: &str, to: &str) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let target = lines.get_mut(line.checked_sub(1)?)?;
    let (code, _) = lumel::control::script::split_comment(target);
    let at = code.find(from)?;
    target.replace_range(at..at + from.len(), to);
    Some(lines.join("\n"))
}

/// What one file's references to `old` become, as (line, written, new) edits.
fn edits(path: &str, file: &SceneFile, old: &str, new: &str) -> Vec<(usize, String, String)> {
    let dir = folder(path);
    let moving = path.eq_ignore_ascii_case(old);
    // The folder this file's paths are written from once the move is done.
    let after = if moving { folder(new) } else { dir };
    let mut out = Vec::new();
    let reaches = |p: &str| join(dir, p).eq_ignore_ascii_case(old);
    for p in file.objects.iter().flat_map(|o| &o.properties) {
        if let Property::Use(written) = &p.value {
            if reaches(written) {
                out.push((p.line, written.clone(), relative(after, new)));
            }
        }
    }
    let spawns = lumel::scene_file::pieces::spawn_commands(file);
    for (line, written) in &spawns {
        if reaches(written) {
            out.push((*line, written.clone(), relative(after, new)));
        }
    }
    // The moving piece's other paths (a piece's spawns are relative to it too), if it changes folder.
    if moving && !folder(old).eq_ignore_ascii_case(folder(new)) {
        let mut paths: Vec<(usize, &String)> = Vec::new();
        for p in file.objects.iter().flat_map(|o| &o.properties) {
            let line = match &p.value {
                Property::Override { line, .. } => line.as_ref(),
                other => other,
            };
            if let Property::Shape(Shape::Model(w))
            | Property::Texture(w)
            | Property::Map { path: w, .. }
            | Property::Script(w)
            | Property::Use(w) = line
            {
                paths.push((p.line, w));
            }
        }
        paths.extend(spawns.iter().map(|(line, w)| (*line, w)));
        for (line, written) in paths.into_iter().filter(|(_, w)| !reaches(w)) {
            let to = relative(folder(new), &join(folder(old), written));
            if to != *written {
                out.push((line, written.clone(), to));
            }
        }
    }
    out
}

/// `lumel move-piece OLD NEW`: see the module doc.
pub fn move_piece(old: &str, new: &str) -> Result<(), String> {
    if !is_piece(old) || !is_piece(new) {
        return Err(format!("move-piece moves a .piece file to a .piece path, got {old} and {new}"));
    }
    if !Path::new(old).is_file() {
        return Err(format!("can't find the piece {old}"));
    }
    if Path::new(new).exists() {
        return Err(format!("{new} is there already; move-piece never overwrites a file"));
    }
    let root = std::env::current_dir().map_err(|e| format!("can't read the current folder: {e}"))?;
    let (old_path, new_path) = (inside(&root, old)?, inside(&root, new)?);
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    let mut changed: BTreeMap<String, String> = BTreeMap::new();
    let mut references = 0;
    let mut scripts: Vec<(String, String)> = Vec::new(); // (script, the scene folder it runs from)
    let all = files(&root);
    for path in &all {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        texts.insert(path.clone(), text.clone());
        let file = match path.to_ascii_lowercase() {
            p if p.ends_with(".scene") => parse(&text).0,
            p if p.ends_with(".piece") => parse_piece(&text).0,
            _ => continue,
        };
        if path.to_ascii_lowercase().ends_with(".scene") {
            // With its pieces placed: their scripts run for this scene too, their paths rebased to it.
            let placed = lumel::scene_file::expand(&file, &root.join(folder(path))).0;
            for script in placed.script_paths() {
                scripts.push((join(folder(path), script), folder(path).to_string()));
            }
        }
        let mut now = text;
        for (line, written, to) in edits(path, &file, &old_path, &new_path) {
            now = replace_on_line(&now, line, &written, &to)
                .ok_or_else(|| format!("{path} line {line}: can't find {written} to rewrite"))?;
            references += 1;
        }
        if now != texts[path] {
            changed.insert(path.clone(), now);
        }
    }
    for (script, dir) in scripts {
        let Some(text) = changed.get(&script).or(texts.get(&script)).cloned() else { continue };
        let mut now = text.clone();
        for (line, written) in lumel::script::pieces_spawned(&text) {
            if join(&dir, &written).eq_ignore_ascii_case(&old_path) {
                let (from, to) = (format!("\"{written}\""), format!("\"{}\"", relative(&dir, &new_path)));
                now = replace_on_line(&now, line, &from, &to)
                    .ok_or_else(|| format!("{script} line {line}: can't rewrite {from}"))?;
                references += 1;
            }
        }
        if now != text {
            changed.insert(script, now);
        }
    }
    // Everything read and worked out: now write, then move. If any of it
    // fails, the files written so far get their old text back.
    let mut written: Vec<&String> = Vec::new();
    let done = (|| {
        for (path, text) in &changed {
            std::fs::write(root.join(path), text).map_err(|e| format!("can't write {path}: {e}"))?;
            written.push(path);
        }
        if let Some(parent) = root.join(&new_path).parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("can't make the folder {}: {e}", parent.display()))?;
        }
        std::fs::rename(root.join(&old_path), root.join(&new_path))
            .map_err(|e| format!("can't move {old_path} to {new_path}: {e}"))
    })();
    if let Err(e) = done {
        let back = written.iter().filter(|p| std::fs::write(root.join(p), &texts[**p]).is_err()).count();
        return Err(match back {
            0 => format!("{e} (nothing changed)"),
            n => format!("{e}; {n} rewritten files could not be put back"),
        });
    }
    let files: Vec<&str> =
        changed.keys().map(|p| if *p == old_path { new_path.as_str() } else { p.as_str() }).collect();
    let line = JsonLine::start()
        .str("command", "move-piece")
        .str("from", &old_path)
        .str("to", &new_path)
        .int("references", references)
        .int("files_read", all.len())
        .strs("files_changed", &files);
    println!("{}", line.finish());
    Ok(())
}
