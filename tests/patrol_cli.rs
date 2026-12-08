//! The walking example through the real binary, as an agent uses it:
//! `scenes/patrol.scene` and its scripts check clean, `patrol-run.txt`
//! passes its expects (guards reach their posts, the hunter goes round the
//! closed door to the player, no walker is ever inside a wall) with the
//! same trace twice, and `shot --view walkmap --route` draws the map and
//! the route over the picture.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn temp(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("lumel-patrol-cli-{}-{name}", std::process::id()));
    path.to_string_lossy().into_owned()
}

#[test]
fn the_patrol_run_walks_round_the_door_the_same_way_twice() {
    for file in ["scenes/patrol.scene", "scenes/scripts/npc.script", "scenes/scripts/patrol.script"] {
        let out = stdout(&lumel(&["check", file]));
        assert!(out.contains(r#""errors":0,"warnings":0"#), "{file} checks clean: {out}");
    }
    let mut traces = Vec::new();
    for run in 0..2 {
        let trace = temp(&format!("trace{run}.jsonl"));
        let out = stdout(&lumel(&["play", "scenes/patrol-run.txt", "--trace", &trace]));
        assert!(out.contains(r#""frames":900"#) && out.contains(r#""expects":11,"expects_failed":0"#), "{out}");
        traces.push(std::fs::read_to_string(&trace).unwrap());
        let _ = std::fs::remove_file(&trace);
    }
    assert!(traces[0] == traces[1], "the same run walks the same way");
}

#[test]
fn the_walkmap_view_draws_the_map_and_the_route() {
    let green = |png: &str| {
        let image = lumel::png::load(png).unwrap();
        let _ = std::fs::remove_file(png);
        // Pixels the map's green-blue tints: much more green than red.
        image.pixels.iter().filter(|p| ((*p >> 8) & 0xff) > ((*p >> 16) & 0xff) + 60).count()
    };
    let (plain, map) = (temp("plain.png"), temp("map.png"));
    let size = ["--size", "160x90", "--scene", "scenes/patrol.scene"];
    stdout(&lumel(&[&["shot", &plain][..], &size].concat()));
    let out =
        stdout(&lumel(&[&["shot", &map][..], &size, &["--view", "walkmap", "--route", "-4,0,12,0,0,-10"]].concat()));
    assert!(out.contains(r#""view":"lit""#), "{out}");
    let (before, after) = (green(&plain), green(&map));
    assert!(after > 2000 && before < 100, "the map covers the floor: {before} -> {after}");
    let err = lumel(&["shot", &map, "--scene", "scenes/queries.scene", "--view", "walkmap"]);
    assert!(String::from_utf8_lossy(&err.stderr).contains("no walk map"), "a scene without one says so");
}
