//! The particle example through the real binary, as an agent uses it:
//! `scenes/particles.scene` checks clean, `particles-run.txt` passes its
//! expects and gives the same film twice, the help documents every particle
//! line and script name, and `check` names a bad particle line.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn temp(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("lumel-particles-cli-{}-{name}", std::process::id()));
    path.to_string_lossy().into_owned()
}

#[test]
fn the_particle_run_passes_and_films_the_same_twice() {
    let out = stdout(&lumel(&["check", "scenes/particles.scene"]));
    assert!(out.contains(r#""errors":0,"warnings":0"#), "particles.scene checks clean: {out}");
    let mut films = Vec::new();
    for run in 0..2 {
        let film = temp(&format!("film{run}.png"));
        let out = stdout(&lumel(&["play", "scenes/particles-run.txt", "--film", &film]));
        assert!(out.contains(r#""expects":11,"expects_failed":0"#), "{out}");
        films.push(std::fs::read(&film).unwrap());
        let _ = std::fs::remove_file(&film);
    }
    assert!(films[0] == films[1], "the same run gives the same film, particles and all");
}

#[test]
fn the_help_lists_the_particle_lines_and_check_names_a_bad_one() {
    let scene = stdout(&lumel(&["help", "scene"]));
    for line in ["particles on|off|burst|none", "particle-stretch SECONDS", "particle-count"] {
        assert!(scene.contains(line), "help scene shows {line}");
    }
    let script = stdout(&lumel(&["help", "script"]));
    assert!(script.contains("particle_rate"), "help script names particle_rate");
    let bad = temp("bad.scene");
    std::fs::write(&bad, "lumel scene 1\nobject fire\n  particles on\n  particle-life 2 -1\n").unwrap();
    let out = lumel(&["check", &bad]);
    let _ = std::fs::remove_file(&bad);
    assert_eq!(out.status.code(), Some(1), "an error");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(r#""line":4"#) && text.contains("particle-life"), "{text}");
}
