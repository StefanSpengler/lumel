//! Sound through the real binary, as an agent uses it: the example run's
//! `expect sound` lines and trace, `listen` renders pinned by hash, the
//! voices `inspect` lists, `expect silent`, `check` naming a broken sound,
//! and the flags that only go with some commands.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

/// A folder of its own under the system's temp folder, removed afterwards.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("lumel-sound-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_sound_run_hears_every_cue_at_its_step() {
    let dir = Folder::new("run");
    let trace = dir.path("trace.jsonl");
    let out = stdout(&lumel(&["play", "scenes/sound-run.txt", "--trace", &trace]));
    assert!(out.contains(r#""frames":82,"#), "{out}");
    assert!(
        out.contains(r#""problems":0,"flags":[],"score":2,"expects":14,"expects_failed":0,"mode":"walk"}"#),
        "{out}"
    );
    let text = std::fs::read_to_string(&trace).unwrap();
    assert!(text.contains(r#""frame":1,"#) && text.contains(r#""events":["sound song","sound hum"]"#), "{text}");
    assert!(text.contains(r#""events":["ui pressed menu/quieter","sound click"]"#));
    assert!(text.contains(r#""events":["collected coin 1","sound chime"]"#));
}

#[test]
fn the_bus_and_emitter_run_hears_rules_binds_commands_and_emitters() {
    let out = stdout(&lumel(&["play", "scenes/sound-buses-run.txt"]));
    assert!(out.contains(r#""expects":6,"expects_failed":0,"#), "{out}");
    let wav = Folder::new("buses");
    let out = stdout(&lumel(&[
        "listen",
        "scenes/sound-buses.scene",
        "--script",
        "scenes/sound-buses-run.txt",
        "--out",
        &wav.path("run.wav"),
    ]));
    // The engine and the drone hum on the game's own bus, each from where it is.
    assert!(
        out.contains(
            r#"{"cue":"hum","bus":"machines","gains":[0.03,0.06],"fading":false,"position":[5.00,0.75,-2.00]}"#
        ),
        "{out}"
    );
    assert!(out.contains(r#""position":[0.00,2.00,-4.00]"#), "{out}");
    assert!(out.contains(r#""hash":"6310c8f6ec5ad165""#), "the pinned render: {out}");
}

#[test]
fn listen_runs_a_script_exactly_as_play_does() {
    let dir = Folder::new("same");
    let scene = format!("{}/scenes/sound.scene", env!("CARGO_MANIFEST_DIR"));
    // The menu is not shown (ui-state): Down moves no focus, so no tick.
    let run = format!("scene {scene}\nui-state 100 running 1280x720\nmode walk\nwait 1\npress down\nwait 1\n");
    std::fs::write(dir.0.join("run.txt"), &run).unwrap();
    let ticks = format!("{run}expect sound tick within 2\n");
    std::fs::write(dir.0.join("ticks.txt"), ticks).unwrap();
    let out = lumel(&["play", &dir.path("ticks.txt")]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("'tick' did not start"), "play hears no tick");
    let wav = dir.path("a.wav");
    let out = stdout(&lumel(&["listen", "scenes/sound.scene", "--script", &dir.path("run.txt"), "--out", &wav]));
    assert!(out.contains(r#""started":2,"#), "song and hum only, as in play: {out}");
    // A failed expect fails listen too (the WAV is still written).
    std::fs::write(dir.0.join("score.txt"), format!("{run}expect score 99\n")).unwrap();
    let score = dir.path("score.txt");
    for args in [&["play", &score][..], &["listen", "scenes/sound.scene", "--script", &score, "--out", &wav]] {
        let out = lumel(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains("1 of 1 expect lines failed"), "{args:?}: {err}");
    }
}

#[test]
fn the_listener_is_the_camera_you_see_through() {
    let dir = Folder::new("camera");
    std::fs::copy("scenes/sounds/hum.wav", dir.0.join("hum.wav")).unwrap();
    let scene = "lumel scene 1\nstart 0 1.6 8 0 -8\nplayer walk\nsound hum hum.wav 3d 2 30 loop\n\n\
                 camera side\n  mode fixed\n  at -12 3 8\n  look 0 1.6 8\n\n\
                 object engine\n  shape box\n  at 4 0.5 4\n  emitter hum\n";
    std::fs::write(dir.0.join("a.scene"), scene).unwrap();
    let gains = |out: &str| {
        let at = out.find(r#""cue":"hum""#).expect("the hum plays") + r#""cue":"hum","bus":"effects","gains":"#.len();
        out[at..at + out[at..].find(']').unwrap() + 1].to_string()
    };
    let seen = gains(&stdout(&lumel(&["inspect", "--scene", &dir.path("a.scene")])));
    let heard = gains(&stdout(&lumel(&["listen", &dir.path("a.scene"), "--out", &dir.path("a.wav")])));
    assert_eq!(heard, seen, "listen hears from the camera inspect looks through");
}

#[test]
fn listen_renders_the_run_the_same_every_time() {
    let dir = Folder::new("listen");
    let mut hashes = Vec::new();
    for name in ["a.wav", "b.wav"] {
        let wav = dir.path(name);
        let out = stdout(&lumel(&["listen", "scenes/sound.scene", "--script", "scenes/sound-run.txt", "--out", &wav]));
        assert!(out.contains(r#""steps":82,"frames":65600,"seconds":1.37,"#), "{out}");
        assert!(out.contains(r#""peak_dbfs":-4.13,"rms_dbfs":-21.74,"#), "{out}");
        assert!(out.contains(r#""started":8,"#), "{out}");
        // The engine hums from the right: louder in the right ear.
        assert!(out.contains(r#"{"cue":"hum","bus":"effects","gains":[0.03,0.19]"#), "{out}");
        let bytes = std::fs::read(&wav).unwrap();
        assert_eq!(bytes.len(), 58 + 65600 * 2 * 4, "32-bit float stereo");
        hashes.push(out[out.find(r#""hash""#).unwrap()..].split(',').next().unwrap().to_string());
    }
    assert_eq!(hashes[0], hashes[1]);
    assert_eq!(hashes[0], r#""hash":"1d6b0e78b0b883d0""#, "the pinned render");
    // Without a script: five seconds standing at the start, behind the menu.
    let out = stdout(&lumel(&["listen", "scenes/sound.scene", "--out", &dir.path("idle.wav")]));
    assert!(out.contains(r#""steps":300,"frames":240000,"seconds":5.00,"#), "{out}");
}

#[test]
fn inspect_lists_what_plays_after_the_first_step() {
    let out = stdout(&lumel(&["inspect", "--scene", "scenes/sound.scene"]));
    let sound = &out[out.find(r#""sound":"#).expect("a scene with sounds lists its voices")..];
    assert!(sound
        .starts_with(r#""sound":[{"cue":"song","bus":"music","gains":[0.40,0.40],"fading":false,"position":null},"#));
    assert!(sound.contains(r#"{"cue":"hum","bus":"effects","#));
    let out = stdout(&lumel(&["inspect", "--scene", "scenes/menu.scene"]));
    assert!(!out.contains(r#""sound""#), "a scene without sounds prints what it always did");
}

#[test]
fn expect_silent_holds_once_a_sound_ends() {
    let dir = Folder::new("silent");
    std::fs::copy("scenes/sounds/click.wav", dir.0.join("click.wav")).unwrap();
    let scene = "lumel scene 1\nstart 0 0 1.5 0 0\nsound click click.wav\n\nobject coin\n  shape box\n  collectible\n  sound click\n";
    std::fs::write(dir.0.join("a.scene"), scene).unwrap();
    // Flying forward into the coin: the click (0.03 s) plays, then nothing does.
    // The coin is reached in step 8; the click lasts 0.06 s (4 steps).
    let run = "scene a.scene\nexpect silent\nhold W 8\nexpect score 1\nexpect sound click\nwait 10\nexpect silent\n";
    std::fs::write(dir.0.join("run.txt"), run).unwrap();
    let out = stdout(&lumel(&["play", &dir.path("run.txt")]));
    assert!(out.contains(r#""expects":4,"expects_failed":0"#), "{out}");
    // While it plays, silent fails and says what plays.
    let early = run.replace("wait 10\nexpect silent", "expect silent");
    assert!(early.ends_with("expect sound click\nexpect silent\n"));
    std::fs::write(dir.0.join("early.txt"), early).unwrap();
    let out = lumel(&["play", &dir.path("early.txt")]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("expect silent, but these play: click"), "{err}");
}

#[test]
fn check_names_a_broken_sound_file_and_its_line() {
    let dir = Folder::new("check");
    std::fs::write(dir.0.join("bad.wav"), b"RIFF....WAVEjunk").unwrap();
    std::fs::write(dir.0.join("a.scene"), "lumel scene 1\nsound boom bad.wav\nsound pop gone.wav\n").unwrap();
    let out = lumel(&["check", &dir.path("a.scene")]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success());
    assert!(
        text.contains(r#""line":2,"kind":"broken_sound""#) && text.contains(r#""line":3,"kind":"missing_sound""#),
        "{text}"
    );
}

#[test]
fn sound_flags_only_go_with_their_commands() {
    for (args, wanted) in [
        (&["listen", "scenes/sound.scene"][..], "listen needs --out"),
        (&["shot", "x.png", "--mute"], "--mute only works with the window"),
        (&["play", "scenes/sound-run.txt", "--script", "x.txt"], "--script only works with listen"),
        (&["bench", "--out", "x.wav"], "only work with diff"),
    ] {
        let out = lumel(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(wanted), "{args:?}: {err}");
    }
}
