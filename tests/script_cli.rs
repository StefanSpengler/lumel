//! `lumel check FILE.script` and `lumel help script` through the real
//! binary: the example scripts check clean, a broken one exits 1 with every
//! problem as JSON, and the help names the language's words.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("binary runs")
}

#[test]
fn the_example_scripts_check_clean() {
    let dir = std::fs::read_dir("scenes/scripts").unwrap();
    let mut count = 0;
    for entry in dir {
        let path = entry.unwrap().path();
        let path = path.to_str().unwrap();
        let out = lumel(&["check", path]);
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{path}: {stdout}");
        // Alone, a script can't know the events its scene's other scripts
        // send; checked in its scene (below) it has no problems at all.
        let rest = stdout.split(r#""kind":"unknown_event""#).count() - 1;
        assert!(stdout.contains(r#""ok":true"#) && stdout.matches(r#""kind""#).count() == rest, "{path}: {stdout}");
        count += 1;
    }
    assert!(count >= 3, "scenes/scripts holds the examples");
}

#[test]
fn check_on_a_play_script_says_so_in_one_line() {
    let out = lumel(&["check", "scenes/playground-run.txt"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("is not a scene, UI file or script") && stderr.contains("lumel play"), "{stderr}");
    assert_eq!(stderr.trim().lines().count(), 1, "{stderr}");
}

#[test]
fn a_ui_value_no_script_of_the_scene_sets_is_an_error_in_the_scene_check() {
    let dir = std::env::temp_dir().join(format!("lumel_{}_ui_values", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("hud.ui"),
        "lumel ui 1\nscreen s\n  shown\ntext s/t\n  label \"{score} {lives} {scroe}\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("a.script"), "set_value(\"lives\", 3)\n").unwrap();
    std::fs::write(dir.join("t.scene"), "lumel scene 1\nui hud.ui\nscript a.script\n").unwrap();
    let out = lumel(&["check", dir.join("t.scene").to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).ok();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains(r#""line":2,"kind":"unknown_value","error":true"#), "{stdout}");
    assert!(stdout.contains("{scroe} is not a UI value") && !stdout.contains("{lives} is"), "{stdout}");
    assert_eq!(stdout.matches("unknown_value").count(), 1, "{stdout}");
}

#[test]
fn a_scene_check_knows_the_events_its_scripts_send_each_other() {
    let out = lumel(&["check", "scenes/playground.scene"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success() && stdout.contains(r#""problems":[]"#), "{stdout}");
    let dir = std::env::temp_dir().join(format!("lumel_{}_events", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.script"),
        "function on_ping()\nend\nfunction on_pong()\nend\nfunction on_nobody()\nend\n",
    )
    .unwrap();
    std::fs::write(dir.join("b.script"), "function on_start()\n  emit(\"ping\")\nend\n").unwrap();
    let scene = "lumel scene 1\nscript a.script\non start emit pong\nobject b\n  shape box\n  script b.script\n";
    std::fs::write(dir.join("t.scene"), scene).unwrap();
    let out = lumel(&["check", dir.join("t.scene").to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).ok();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("no event called nobody") && !stdout.contains("no event called p"), "{stdout}");
    assert_eq!(stdout.matches(r#""kind":"unknown_event""#).count(), 1, "{stdout}");
}

#[test]
fn a_broken_script_lists_its_problems_and_exits_1() {
    let path = std::env::temp_dir().join(format!("lumel_{}_broken.script", std::process::id()));
    let text = "local score = 0\nfunction on_touched(other)\n  if score ~= 3 then\n    scroe = score + 1\n  end\nend\n";
    std::fs::write(&path, text).unwrap();
    let path = path.to_str().unwrap();
    let out = lumel(&["check", path]);
    std::fs::remove_file(path).ok();
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.starts_with(r#"{"command":"check","file":"#) && stdout.contains(r#""ok":false,"lines":6,"errors":1"#),
        "{stdout}"
    );
    assert!(stdout.contains(r#"{"line":3,"kind":"habit","error":true,"what":"'~=' is from another language","fix":"not equal is !=: a != b"}"#), "{stdout}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 3"), "the error also goes to stderr");
    let out = lumel(&["format", path]);
    assert_eq!(out.status.code(), Some(1), "format doesn't take scripts");
}

#[test]
fn help_script_lists_the_language() {
    let out = lumel(&["help", "script"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    for word in [
        "Scripts (.script)",
        "elseif",
        "random_int(FROM, TO)",
        "on_touched(object object, other object)",
        "velocity",
        "pairs",
    ] {
        assert!(text.contains(word), "help script lacks {word}");
    }
}
