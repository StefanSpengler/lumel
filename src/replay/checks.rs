//! `lumel checks [DIR|FILE] [--accept]`: every saved check (a script with a
//! `check` line) in DIR, or one file, each replayed by `lumel replay` in its
//! own process (a fresh world each, and one check's crash is only its own),
//! with what each said gathered into one JSON line.

use crate::cli::Cli;
use crate::json::{self, JsonLine};
use std::path::Path;

/// The check files at `path`: the file itself, or each `.txt` in the folder with a `check` line, by name.
pub fn find(path: &str) -> Result<Vec<String>, String> {
    let p = Path::new(path);
    if p.is_file() {
        return Ok(vec![path.to_string()]);
    }
    let entries = std::fs::read_dir(p).map_err(|e| format!("can't read the checks folder {path}: {e}"))?;
    let mut found = Vec::new();
    for entry in entries {
        let file = entry.map_err(|e| e.to_string())?.path();
        if file.extension().is_some_and(|e| e == "txt") {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
            if lumel::control::script::Script::parse(&text).is_ok_and(|s| s.check) {
                found.push(file.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Runs every check at `path` (see the module doc).
pub fn run(cli: &Cli, path: &str) -> Result<(), String> {
    let files = find(path)?;
    if files.is_empty() {
        return Err(format!("no checks in {path}: make one with lumel replay RECORDING --make-check"));
    }
    let me = std::env::current_exe().map_err(|e| format!("can't find lumel itself: {e}"))?;
    let (mut results, mut failed) = (Vec::new(), Vec::new());
    for file in &files {
        let mut command = std::process::Command::new(&me);
        command.args(["replay", file.as_str()]);
        if cli.replay.accept {
            command.arg("--accept");
        }
        let out = command.output().map_err(|e| format!("can't run lumel replay {file}: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line = stdout.lines().rev().find(|l| l.starts_with('{')).unwrap_or("null");
        let ok = out.status.success();
        if !ok {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.lines().rev().find(|l| l.starts_with("error: ")).unwrap_or("it failed");
            failed.push(why.trim_start_matches("error: ").to_string());
        }
        results.push(JsonLine::start().str("file", file).bool("ok", ok).raw("replay", line).finish());
    }
    let summary = JsonLine::start()
        .str("command", "checks")
        .str("path", path)
        .int("checks", files.len())
        .int("failed", failed.len())
        .bool("accepted", cli.replay.accept)
        .raw("results", &json::array(results));
    println!("{}", summary.finish());
    match failed.is_empty() {
        true => Ok(()),
        false => Err(format!("{} of {} checks failed:\n{}", failed.len(), files.len(), failed.join("\n"))),
    }
}
