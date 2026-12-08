//! `lumel check FILE.script` and `lumel help script` through the real
//! binary: the example scripts check clean, a broken one exits 1 with every
//! problem as JSON, and the help names the language's words.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("binary runs")
}

#[test]
fn the_example_scripts_check_clean() {
    let dir = std::fs::read_dir("levels/scripts").unwrap();
    let mut count = 0;
    for entry in dir {
        let path = entry.unwrap().path();
        let path = path.to_str().unwrap();
        let out = lumel(&["check", path]);
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{path}: {stdout}");
        assert!(stdout.contains(r#""ok":true"#) && stdout.contains(r#""problems":[]"#), "{path}: {stdout}");
        count += 1;
    }
    assert!(count >= 3, "levels/scripts holds the examples");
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
