//! Saved play-throughs as checks, through the real binary: `lumel checks
//! tests/checks` passes; a planted gameplay change (a higher jump) and a
//! planted look change (another colour) are each caught at the exact frame
//! they start, with the fields or a picture difference; accepting makes the
//! check pass again; a recording whose kept hash differs names that frame;
//! `replay --control` jumps, steps and goes back to the same hashes.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn lumel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap()
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A copy of tests/checks in a fresh temp folder.
fn copy_of_checks(name: &str) -> PathBuf {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            match path.is_dir() {
                true => copy(&path, &target),
                false => drop(std::fs::copy(&path, &target).unwrap()),
            }
        }
    }
    let dir = std::env::temp_dir().join(format!("lumel-checks-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/checks"), &dir);
    dir
}

/// Replaces `from` with `to` in the file (the plant).
fn plant(file: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains(from), "{from} in {}", file.display());
    std::fs::write(file, text.replace(from, to)).unwrap();
}

#[test]
fn the_saved_checks_replay_the_same() {
    let out = lumel(&["checks", "tests/checks"]);
    assert!(out.status.success(), "{}\n{}", text(&out), String::from_utf8_lossy(&out.stderr));
    assert!(text(&out).contains(r#""checks":1,"failed":0"#), "{}", text(&out));
    let twice = lumel(&["replay", "tests/checks/jump.txt", "--twice"]);
    assert!(twice.status.success() && text(&twice).contains(r#""twice":null"#), "{}", text(&twice));
}

#[test]
fn a_planted_higher_jump_is_caught_at_the_frame_of_the_jump() {
    let dir = copy_of_checks("jump");
    plant(&dir.join("jump.script"), r#""player_jump_height", 3)"#, r#""player_jump_height", 3.5)"#);
    let out = lumel(&["checks", &dir.to_string_lossy()]);
    let said = text(&out);
    assert!(!out.status.success(), "{said}");
    // Frame 83 is the first with Space held (2 + 80 frames before it): the jump starts higher.
    assert!(said.contains(r#""state":{"frame":83,"fields":[{"field":"player.position""#), "{said}");
    assert!(
        said.contains(r#"{"field":"player.velocity","was":"0 14.375 -5.999993","now":"0 16.770834 -5.999993"}"#),
        "{said}"
    );
    // Accepting the change on purpose makes it the check.
    assert!(lumel(&["checks", &dir.to_string_lossy(), "--accept"]).status.success());
    let again = lumel(&["checks", &dir.to_string_lossy()]);
    assert!(again.status.success(), "{}", text(&again));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_planted_look_change_is_caught_at_the_frame_it_shows() {
    let dir = copy_of_checks("look");
    plant(
        &dir.join("jump.script"),
        r#"find("ledge").color = vec(0.35, 0.9, 0.45)"#,
        r#"find("ledge").color = vec(0.35, 0.8, 0.45)"#,
    );
    let out = lumel(&["replay", &dir.join("jump.txt").to_string_lossy()]);
    let said = text(&out);
    assert!(!out.status.success(), "{said}");
    // Frame 33 is the step the pad is touched and the script colours the ledge: only the picture differs.
    assert!(said.contains(r#""check":{"state":null,"picture":{"frame":33,"#), "{said}");
    assert!(said.contains(r#""kept_frame":120,"changed_pixels":"#), "{said}");
    let diff = said.split(r#""diff":""#).nth(1).and_then(|s| s.split('"').next()).unwrap().replace("\\\\", "\\");
    assert!(Path::new(&diff).exists(), "{diff}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_recording_whose_kept_hash_differs_names_that_frame() {
    let dir = copy_of_checks("drift");
    let file = dir.join("jump.txt");
    let recording = std::fs::read_to_string(&file).unwrap();
    // The 50th hash (frame 50) is not what the engine computes, and the file is a plain recording.
    let line = recording.lines().find(|l| l.starts_with("hashes 1 ")).unwrap();
    let fiftieth = line.split(' ').nth(51).unwrap();
    let wrong = format!("{:08x}", u32::from_str_radix(fiftieth, 16).unwrap() ^ 1);
    let edited = recording.replace(fiftieth, &wrong).replace("\ncheck\n", "\n");
    std::fs::write(&file, edited).unwrap();
    let out = lumel(&["replay", &file.to_string_lossy()]);
    assert!(!out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains(&format!(r#""drift":{{"frame":50,"recorded":"{wrong}","now":"{fiftieth}"}}"#)),
        "{}",
        text(&out)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("differs from the recording from frame 50 on"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn control_jumps_steps_and_goes_back_to_the_same_hashes() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["replay", "tests/checks/jump.txt", "--control"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(b"frame 100\nstep\nback 50\nstep 49\nstate\nfly\nquit\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let lines: Vec<String> = text(&out).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 6, "{lines:?}");
    let field = |line: &str, key: &str| {
        line.split(&format!("\"{key}\":")).nth(1).unwrap().split([',', '}']).next().unwrap().to_string()
    };
    let frames: Vec<String> = lines[..5].iter().map(|l| field(l, "frame")).collect();
    assert_eq!(frames, ["100", "101", "51", "100", "100"]);
    assert_eq!(field(&lines[0], "hash"), field(&lines[3], "hash"), "back and on again: the same state");
    let recording =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/checks/jump.txt")).unwrap();
    let hashes: Vec<&str> =
        recording.lines().filter(|l| l.starts_with("hashes ")).flat_map(|l| l.split(' ').skip(2)).collect();
    assert_eq!(field(&lines[0], "hash"), format!("\"{}\"", hashes[99]), "the recording's own hash at frame 100");
    assert!(lines[4].contains(r#""state":{"player.position""#), "{}", lines[4]);
    assert!(lines[5].contains("unknown command 'fly'"), "{}", lines[5]);
}
