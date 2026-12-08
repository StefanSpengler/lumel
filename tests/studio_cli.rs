//! The studio without a window: the example run files (`scenes/studio/
//! studio-run.txt`: picking, typing, dragging, undo, play and stop, menus,
//! find, resizing, flying; `handles-run.txt`: every handle drag and its undo; `files-run.txt`: the Files panel) pass; a run that saves writes the edit where
//! it was told and nowhere else; a failed expect exits 1; and `shot --edit`
//! draws the studio on both renderers.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).env("LUMEL_STUDIO", temp("prefs.txt")).output().expect("runs")
}

fn temp(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("lumel_studio_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name).to_string_lossy().into_owned()
}

fn scene() -> String {
    std::fs::canonicalize("scenes/lights.scene").unwrap().to_string_lossy().into_owned()
}

#[test]
fn the_example_runs_pass() {
    for run in ["scenes/studio/studio-run.txt", "scenes/studio/handles-run.txt", "scenes/studio/files-run.txt"] {
        let out = lumel(&["play", run]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{run}: {stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains(r#""failed":0"#), "{run}: {stdout}");
    }
}

#[test]
fn a_save_writes_the_edit_where_it_was_told() {
    let before = std::fs::read_to_string("scenes/lights.scene").unwrap();
    let run = temp("save-run.txt");
    let text = format!(
        "studio {}\nsave-as saved.scene\nwait 2\nclick 920 551\nexpect selected \"plate\"\n\
         click pane_properties/plist/prow@2/fields/f2/v2\nedit select-all\ntype \"0.5\"\nedit enter\n\
         expect unsaved\nkey ctrl+s\nexpect saved\nexpect file \"at 0 0.5 0\"\nexpect output \"Saved\"\n",
        scene()
    );
    std::fs::write(&run, text).unwrap();
    let out = lumel(&["play", &run]);
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let saved = std::fs::read_to_string(temp("saved.scene")).unwrap();
    assert!(saved.contains("at 0 0.5 0"), "{saved}");
    assert_eq!(std::fs::read_to_string("scenes/lights.scene").unwrap(), before, "the opened scene is untouched");
}

#[test]
fn typed_text_goes_to_the_object_it_was_typed_for() {
    // Typed into the table's Position Y, then a click on the plate's row without Enter.
    let run = temp("typed-run.txt");
    let text = format!(
        "studio {}\nwait 2\npick \"table\"\nexpect selected \"table\"\n\
         click pane_properties/plist/prow@2/fields/f2/v2\nedit select-all\ntype \"2.5\"\n\
         pick \"plate\"\nwait 2\nexpect selected \"plate\"\n\
         expect line \"table\" at \"4 2.5 3\"\nexpect line \"plate\" at \"0 0.05 0\"\n",
        scene()
    );
    std::fs::write(&run, text).unwrap();
    let out = lumel(&["play", &run]);
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_failed_expect_exits_1_and_names_its_line() {
    let run = temp("fail-run.txt");
    std::fs::write(&run, format!("studio {}\nexpect selected \"table\"\n", scene())).unwrap();
    let out = lumel(&["play", &run]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 2"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn shot_draws_the_studio() {
    let file = temp("studio.png");
    let out = lumel(&["shot", &file, "--edit", "scenes/lights.scene", "--size", "1280x720", "--frame", "table"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""studio":"scenes/lights.scene""#));
    assert!(std::fs::metadata(&file).unwrap().len() > 10_000, "a real picture");
}
