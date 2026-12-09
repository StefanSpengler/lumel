//! The script API for the game around the world through the real binary:
//! `scenes/script-api-run.txt` plays `scenes/script-api.scene`, whose script
//! uses every such built-in and handles every event that comes back, and
//! each of its 39 expect lines holds (sound, UI, values, printed results).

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
    assert!(stdout.contains(r#""expects":39,"expects_failed":0,"mode":"walk"}"#), "{stdout}");
}

/// A scene's top level asks before its first step, also in a scene switched
/// to: the asks are done (none dropped) before the scripts read them back.
#[test]
fn what_a_scene_asks_as_it_loads_is_done_before_its_scripts_read_it() {
    let dir = std::env::temp_dir().join(format!("lumel-script-api-switch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A sound cue, so the scenes have sound (volumes are the sound's).
    let chime = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/sounds/chime.wav");
    std::fs::copy(chime, dir.join("chime.wav")).unwrap();
    let scene = |script: &str| {
        format!("lumel scene 1\nstart 0 1.6 8 0 0\nsound chime chime.wav\nscript {script}\n\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 16 1 16\n")
    };
    let files = [
        ("a.scene", scene("a.script")),
        ("b.scene", scene("b.script")),
        ("a.script", "set_bus(\"music\", \"volume\", 0.2)\nfunction on_start()\n  print(\"a music \" .. str(get_bus(\"music\", \"volume\")))\n  run(\"load-scene b.scene\")\nend\n".into()),
        ("b.script", "ui(\"set bus ui volume 0.4\")\nfunction on_start() print(\"b ui \" .. str(get_bus(\"ui\", \"volume\"))) end\n".into()),
        ("run.txt", "scene a.scene\nwait 3\nexpect log \"a music 0.2\"\nexpect log \"b ui 0.4\"\nexpect no-errors\n".into()),
    ];
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_lumel")).arg("play").arg(dir.join("run.txt")).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains(r#""expects":3,"expects_failed":0"#), "{stdout}");
    let _ = std::fs::remove_dir_all(dir);
}
