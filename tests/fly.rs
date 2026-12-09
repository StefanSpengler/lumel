//! Fly mode must not change: every play script in `scenes/` and in
//! `tests/fly/` gives the very same play line and trace, byte for byte, as
//! the build before walking existed. The pinned outputs sit next to each
//! script in `tests/fly/` (NAME.json: the play line with the trace path as
//! TRACE; NAME.jsonl: the trace). Regenerate them only on purpose, with
//! `lumel play SCRIPT --trace T.jsonl` from the crate folder.

use std::process::Command;

/// Every pinned script, as given to `play` from the crate folder.
const SCRIPTS: [&str; 10] = [
    "scenes/anim-run.txt",
    "scenes/renderer-run.txt",
    "scenes/hitches-run.txt",
    "scenes/coins-run.txt",
    "scenes/rules-run.txt",
    "scenes/far-shadows-run.txt",
    "scenes/pieces-run.txt",
    "tests/fly/every-key.txt",
    "tests/fly/stress.txt",
    "tests/fly/shapes.txt",
];

/// Text with Windows line endings made plain, so a checkout that converts them still compares.
fn plain(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn every_fly_script_plays_byte_for_byte_as_before() {
    for script in SCRIPTS {
        let name = std::path::Path::new(script).file_stem().unwrap().to_str().unwrap();
        let trace = std::env::temp_dir().join(format!("lumel_{}_fly_{name}.jsonl", std::process::id()));
        let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
            .args(["play", script, "--trace", trace.to_str().unwrap()])
            .output()
            .expect("binary runs");
        assert!(out.status.success(), "{script}: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stdout = stdout.replace(&trace.to_str().unwrap().replace('\\', "\\\\"), "TRACE");
        let written = std::fs::read_to_string(&trace).unwrap();
        std::fs::remove_file(&trace).ok();
        let pinned = |ext: &str| plain(&std::fs::read_to_string(format!("tests/fly/{name}.{ext}")).unwrap());
        assert_eq!(plain(&stdout), pinned("json"), "{script}: the play line changed");
        assert!(plain(&written) == pinned("jsonl"), "{script}: the trace changed");
    }
}

/// Every flying script in `scenes/` (no `mode walk` line) must be in [`SCRIPTS`].
#[test]
fn every_play_script_in_scenes_is_pinned() {
    for entry in std::fs::read_dir("scenes").unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let walks = text.lines().any(|l| l.trim().eq_ignore_ascii_case("mode walk"));
        if path.extension().is_some_and(|e| e == "txt") && !walks {
            let name = format!("scenes/{}", path.file_name().unwrap().to_str().unwrap());
            assert!(SCRIPTS.contains(&name.as_str()), "{name} is not in SCRIPTS: pin its output");
        }
    }
}
