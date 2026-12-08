//! Switching scenes and saving through the command line: the example run
//! (`scenes/hub-run.txt`: a door into another scene, a keep value, a save, a
//! restart, a load) pinned, the same run twice giving the same trace byte
//! for byte, saves going only where they are told (`--saves`, else a
//! throwaway folder that is gone after the run), `doctor` naming the
//! folder, and `check` finding a `load-scene` whose scene isn't there.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("binary runs")
}

/// A folder in the temp folder, removed afterwards.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumel_saving_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_rooms_run_switches_saves_restarts_and_loads_as_pinned() {
    for scene in ["scenes/hub.scene", "scenes/room.scene"] {
        let out = lumel(&["check", scene]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains(r#""errors":0,"warnings":0"#), "{scene}: {stdout}");
    }
    let dir = TempDir::new("pinned");
    let saves = dir.path("saves");
    let out = lumel(&["play", "scenes/hub-run.txt", "--saves", &saves]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r#""frames":196"#) && stdout.contains(r#""end":[0.00,1.60,4.00]"#), "{stdout}");
    assert!(stdout.contains(r#""problems":0,"flags":[],"score":0,"expects":22,"expects_failed":0"#), "{stdout}");
    let file = std::fs::read_to_string(dir.0.join("saves").join("slot1.save")).unwrap();
    assert!(
        file.starts_with("lumel save 1\ngame Lumel Rooms\nsave_version 1\nscene room\nvalue coins 1\ncheck "),
        "{file}"
    );
    let names: Vec<String> = std::fs::read_dir(dir.0.join("saves"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["slot1.save"], "one save, written once: no backup, no temp file left");
}

#[test]
fn the_same_run_across_switches_and_a_load_traces_the_same_bytes() {
    let dir = TempDir::new("traces");
    let (a, b) = (dir.path("a.jsonl"), dir.path("b.jsonl"));
    for trace in [&a, &b] {
        let out = lumel(&["play", "scenes/hub-run.txt", "--trace", trace]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let (a, b) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    assert!(a == b, "the two traces differ");
    let text = String::from_utf8(a).unwrap();
    for marked in ["scene hub -> room", "saved slot1", "scene room -> room", "loaded slot1 (version 1): coins=1"] {
        assert!(text.contains(marked), "the trace marks '{marked}'");
    }
}

#[test]
fn a_run_without_saves_leaves_nothing_behind() {
    let child = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["play", "scenes/hub-run.txt"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let left: Vec<String> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(&format!("lumel-saves-{pid}-")))
        .collect();
    assert!(left.is_empty(), "the throwaway save folder is gone: {left:?}");
}

#[test]
fn doctor_names_the_save_folder_and_check_finds_a_missing_scene() {
    let dir = TempDir::new("doctor");
    let out = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["doctor", "--scene", "scenes/hub.scene"])
        .env("LUMEL_SAVES", dir.path("mine"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let want = format!(r#""saves":"{}""#, dir.path("mine").replace('\\', "\\\\"));
    assert!(stdout.trim_end().ends_with(&format!("{want}}}")), "{stdout}");
    assert!(!dir.0.join("mine").exists(), "doctor only names it");
    let out = lumel(&["doctor", "--scene", "scenes/hub.scene", "--saves", "elsewhere"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""saves":"elsewhere""#));
    let out = lumel(&["doctor"]);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("saves"), "a built-in world prints what it always did");

    std::fs::write(dir.0.join("a.scene"), "lumel scene 1\non start load-scene nowhere\nbind k load-scene b\n").unwrap();
    std::fs::write(dir.0.join("b.scene"), "lumel scene 1\n").unwrap();
    let out = lumel(&["check", &dir.path("a.scene")]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!out.status.success() && stdout.contains(r#""errors":1"#), "{stdout}");
    assert!(stdout.contains(r#""line":2,"kind":"missing_scene""#) && stdout.contains("no scene 'nowhere'"), "{stdout}");
}
