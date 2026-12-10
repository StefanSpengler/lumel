//! Replays in this process: a recording replays to the same hash every
//! frame, and planted non-determinism (a clock read, an unordered map) is
//! caught at the very step it starts.

use super::*;
use lumel::control::{Input, Key};
use std::path::Path;

/// A walking scene with a few objects, and a run through it.
const SCENE: &str = "lumel scene 1\nstart 0 1.6 6 0 0\nplayer walk\nobject floor\n  shape box\n  at 0 -0.5 0\n  \
                     size 40 1 40\nobject a\n  shape box\n  at -2 1 0\nobject b\n  shape box\n  at 0 1 -2\n\
                     object c\n  shape box\n  at 2 1 0\n";

fn fresh() -> Result<(Game, Session), String> {
    let file = lumel::scene_file::parse(SCENE).0;
    Ok((Game::from_scene_file(&file, Path::new("."))?, Session::none()))
}

fn script() -> Script {
    let mut steps = vec![Input::default().hold(Key::W); 40];
    steps.extend(vec![Input::default().hold(Key::W).hold(Key::Space); 10]);
    let mut turning = Input::default().hold(Key::D);
    turning.turn = [1500, 0];
    steps.extend(vec![turning; 50]);
    Script { steps, ..Script::default() }
}

fn start() -> Start {
    let file = lumel::scene_file::parse(SCENE).0;
    Start { camera: file.start_camera(), time: 0.0, settings: RenderSettings::default() }
}

/// Each step's hash, with `plant` run on the world after each step (a stand-in for a system that breaks rule 7).
fn hashes(script: &Script, mut plant: impl FnMut(usize, &mut Game)) -> Vec<u32> {
    let mut run = Run::start(script, fresh().unwrap(), &start()).unwrap();
    let mut out = Vec::new();
    while run.step(script).unwrap() {
        plant(run.frame, &mut run.game);
        out.push(run.hash());
    }
    out
}

/// The first frame whose hash differs from the recording's, replaying `script` with its hashes.
fn first_drift(script: &Script) -> Option<Drift> {
    let mut f = fresh;
    let mut replayer = Replayer::new(script, fresh().unwrap(), start(), &mut f).unwrap();
    while replayer.step().unwrap() {}
    replayer.drift
}

fn nudge(game: &mut Game, name: &str, x: f32) {
    use lumel::control::command::{Ease, ObjectValue, Value};
    let id = game.find(name).unwrap();
    let Ok(Value::Numbers(mut at)) = game.property(id, ObjectValue::At) else { panic!("no position") };
    at[0] += x;
    game.set_property(id, ObjectValue::At, Value::Numbers(at), 0.0, Ease::Linear).unwrap();
}

#[test]
fn a_recording_replays_to_the_same_hash_every_frame_and_jumps_back_and_forth() {
    let mut recorded = script();
    recorded.hashes = hashes(&recorded, |_, _| {});
    assert_eq!(recorded.hashes.len(), 100);
    assert_eq!(first_drift(&Script::parse(&recorded.to_text()).unwrap()), None, "bit for bit through the text");
    let mut f = fresh;
    let mut replayer = Replayer::new(&recorded, fresh().unwrap(), start(), &mut f).unwrap();
    replayer.goto(70).unwrap();
    let at_70 = replayer.run.hash();
    replayer.goto(12).unwrap();
    assert_eq!((replayer.run.frame, replayer.run.hash()), (12, recorded.hashes[11]), "back: from the start again");
    replayer.goto(70).unwrap();
    assert_eq!(replayer.run.hash(), at_70);
    assert_eq!(replayer.drift, None);
}

#[test]
fn a_planted_clock_read_is_caught_at_the_step_it_starts() {
    let mut recorded = script();
    recorded.hashes = hashes(&recorded, |_, _| {});
    // From step 37 on, something moves an object by how long the run has taken.
    let started = std::time::Instant::now();
    let planted = hashes(&recorded, |frame, game| {
        if frame >= 37 {
            nudge(game, "b", 1e-3 + started.elapsed().as_nanos() as f32 * 1e-12);
        }
    });
    let first = planted.iter().zip(&recorded.hashes).position(|(a, b)| a != b).map(|i| i + 1);
    assert_eq!(first, Some(37), "named at the exact step");
    // And a recording made with it doesn't replay the same: two runs of a clock never agree.
    let again = hashes(&recorded, |frame, game| {
        if frame >= 37 {
            nudge(game, "b", 1e-3 + started.elapsed().as_nanos() as f32 * 1e-12);
        }
    });
    assert_ne!(again[36], planted[36], "the clock gave another nudge the second time");
}

#[test]
fn a_planted_unordered_map_is_caught_when_its_order_differs() {
    // From step 20 on, objects are moved in a HashMap's order, each by its place in it:
    // a run agrees with the reference only if its map walks a, b, c.
    let move_in = |order: &[&str], frame: usize, game: &mut Game| {
        if frame >= 20 {
            for (i, name) in order.iter().enumerate() {
                nudge(game, name, i as f32 * 0.5);
            }
        }
    };
    let reference = hashes(&script(), |frame, game| move_in(&["a", "b", "c"], frame, game));
    let mut caught = 0;
    for _ in 0..8 {
        let map: std::collections::HashMap<&str, ()> = ["a", "b", "c"].into_iter().map(|n| (n, ())).collect();
        let order: Vec<&str> = map.keys().copied().collect();
        let run = hashes(&script(), |frame, game| move_in(&order, frame, game));
        let first = run.iter().zip(&reference).position(|(a, b)| a != b).map(|i| i + 1);
        match order == ["a", "b", "c"] {
            true => assert_eq!(first, None),
            false => {
                assert_eq!(first, Some(20), "named at the step the map is first walked");
                caught += 1;
            }
        }
    }
    assert!(caught > 0, "eight maps all walked a, b, c in order: the plant never differed");
}

#[test]
fn twice_names_the_fields_that_differ() {
    let (game, player) = {
        let (g, _) = fresh().unwrap();
        let p = play::start_player(&script(), &g, start().camera, 0.0);
        (g, p)
    };
    let mut moved = fresh().unwrap().0;
    nudge(&mut moved, "c", 0.25);
    let s = RenderSettings::default();
    let diff = changed(&game.state_fields(&player, &s), &moved.state_fields(&player, &s));
    assert_eq!(diff, [("c.position".to_string(), "2 1 0".to_string(), "2.25 1 0".to_string())]);
}
