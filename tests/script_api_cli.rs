//! The script API for the game around the world through the real binary:
//! `scenes/script-api-run.txt` plays `scenes/script-api.scene`, whose script
//! uses every such built-in and handles every event that comes back, and
//! each of its 36 expect lines holds (sound, UI, values, printed results).

use std::process::Command;

#[test]
fn the_script_api_run_passes_every_expect() {
    let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["play", "scenes/script-api-run.txt"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(r#""expects":36,"expects_failed":0,"mode":"walk"}"#), "{stdout}");
}
