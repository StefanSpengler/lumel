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
    let mut out = Vec::new();
    let reaches = |p: &str| join(dir, p).eq_ignore_ascii_case(old);
    for p in file.objects.iter().flat_map(|o| &o.properties) {
        if let Property::Use(written) = &p.value {
            if reaches(written) {
                out.push((p.line, written.clone(), relative(dir, new)));
            }
        }
    }
    for (line, written) in lumel::scene_file::pieces::spawn_commands(file) {
        if reaches(&written) {
            out.push((line, written, relative(dir, new)));
        }
    }
    // The moving piece's own paths, if it changes folder.
    if path.eq_ignore_ascii_case(old) && !folder(old).eq_ignore_ascii_case(folder(new)) {
        for p in file.objects.iter().flat_map(|o| &o.properties) {
            let line = match &p.value {
                Property::Override { line, .. } => line.as_ref(),
                other => other,
            };
            let written = match line {
                Property::Shape(Shape::Model(w)) | Property::Texture(w) | Property::Script(w) | Property::Use(w) => w,
                _ => continue,
            };
            let to = relative(folder(new), &join(folder(old), written));
            if to != *written {
                out.push((p.line, written.clone(), to));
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
    let (old_path, new_path) = (join("", old), join("", new));
    if old_path.starts_with("..") || new_path.starts_with("..") {
        return Err("move-piece works inside the current folder: give both paths from it".into());
    }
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
            for script in file.script_paths() {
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
    // Everything read and worked out: now write, then move.
    for (path, text) in &changed {
        std::fs::write(root.join(path), text).map_err(|e| format!("can't write {path}: {e}"))?;
    }
    if let Some(parent) = Path::new(new).parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("can't make the folder {}: {e}", parent.display()))?;
    }
    std::fs::rename(old, new).map_err(|e| format!("can't move {old} to {new}: {e}"))?;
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
