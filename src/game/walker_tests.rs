//! Walkers in the running world: a script's walk moves them, they land,
//! read grounded, ground and blocked, stop at walls, at each other and at
//! the walking player, the player stops at them, platforms carry them,
//! copies walk and removed ones are gone, `at` puts one elsewhere, and the
//! same inputs give the same bits.

use super::props::{ObjectValue, Value};
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

const FLOOR: &str = "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n";

/// A walker box 0.7 x 1.8 x 0.7 called `name` standing at (x, z).
fn walker(name: &str, x: f32, z: f32) -> String {
    format!("object {name}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} 0.901 {z}\n  walker\n")
}

fn world(lines: &str) -> Game {
    // A folder per scene: tests run at once, and a script half written by another would not load.
    let hash = lines.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let dir = std::env::temp_dir().join(format!("lumel-walker-tests-{hash:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("go.script"), "function on_step()\n  set(self, \"walk\", vec(2, 0, 0))\nend\n").unwrap();
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

fn player() -> Player {
    Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false)
}

fn run(game: &mut Game, player: &mut Player, n: usize) {
    for _ in 0..n {
        advance(player, game, &Input::default(), &mut RenderSettings::default());
    }
}

fn walk(game: &mut Game, name: &str, x: f32, z: f32) {
    let id = game.find(name).unwrap();
    game.set_property(id, ObjectValue::Walk, Value::numbers(&[x, 0.0, z]), 0.0, Ease::Linear).unwrap();
}

fn at(game: &Game, name: &str) -> Vec3 {
    match game.property(game.find(name).unwrap(), ObjectValue::At).unwrap() {
        Value::Numbers([x, y, z, _]) => Vec3::new(x, y, z),
        v => panic!("{v:?}"),
    }
}

fn read(game: &Game, name: &str, p: ObjectValue) -> Value {
    game.property(game.find(name).unwrap(), p).unwrap()
}

#[test]
fn a_walker_walks_at_its_walk_and_reads_grounded_ground_and_blocked() {
    let mut game =
        world(&format!("{FLOOR}{}object wall\n  shape box\n  at 4 1 0\n  size 1 2 6\n", walker("npc", 0.0, 0.0)));
    let mut p = player();
    run(&mut game, &mut p, 10);
    assert_eq!(read(&game, "npc", ObjectValue::Grounded), Value::Switch(true));
    assert_eq!(read(&game, "npc", ObjectValue::Ground), Value::Name("floor".into()));
    walk(&mut game, "npc", 2.0, 0.0);
    assert_eq!(read(&game, "npc", ObjectValue::Walk), Value::numbers(&[2.0, 0.0, 0.0]));
    run(&mut game, &mut p, 30);
    let x = at(&game, "npc").x;
    assert!((x - 1.0).abs() < 1e-3, "1 m in half a second: {x}");
    assert_eq!(read(&game, "npc", ObjectValue::Blocked), Value::Switch(false));
    run(&mut game, &mut p, 120);
    let x = at(&game, "npc").x;
    assert!((x - (3.5 - 0.35)).abs() < 0.01, "against the wall's face: {x}");
    assert_eq!(read(&game, "npc", ObjectValue::Blocked), Value::Switch(true));
    let err = game.property(game.find("wall").unwrap(), ObjectValue::Walk).unwrap_err();
    assert!(err.contains("not a walker"), "{err}");
    let err =
        game.set_property(game.find("npc").unwrap(), ObjectValue::Grounded, Value::Switch(false), 0.0, Ease::Linear);
    assert!(err.unwrap_err().contains("read-only"));
}

#[test]
fn walkers_are_solid_to_each_other_and_to_the_walking_player_both_ways() {
    let mut game = world(&format!("{FLOOR}{}{}", walker("a", -3.0, 0.0), walker("b", 3.0, 0.0)));
    let mut p = player();
    walk(&mut game, "a", 2.0, 0.0);
    walk(&mut game, "b", -2.0, 0.0);
    run(&mut game, &mut p, 180);
    let (a, b) = (at(&game, "a"), at(&game, "b"));
    assert!(b.x - a.x >= 0.7 - 1e-3 && b.x - a.x < 0.75, "they meet and stop, never inside: {a:?} {b:?}");
    // The walking player stands in b's way; b stops at the player's body.
    let mut p = Player::new(Camera::new(Vec3::new(0.0, crate::collision::EYE_HEIGHT + 0.001, 6.0)), 0.0, false);
    p.set_mode(crate::control::Mode::Walk);
    let id = game.find("b").unwrap();
    game.set_property(id, ObjectValue::At, Value::numbers(&[0.0, 0.901, 3.0]), 0.0, Ease::Linear).unwrap();
    walk(&mut game, "b", 0.0, 2.0);
    run(&mut game, &mut p, 120);
    let b = at(&game, "b");
    assert!(b.z <= 6.0 - 0.35 - 0.35 + 1e-3 && b.z > 5.0, "stopped at the player's box: {b:?}");
    assert!((p.camera.position.z - 6.0).abs() < 0.05, "the player was not pushed far: {:?}", p.camera.position);
    // The player walks into a (standing still now): stopped at its box.
    walk(&mut game, "a", 0.0, 0.0);
    let mut input = Input::default().hold(crate::control::Key::W);
    p.camera.position = Vec3::new(at(&game, "a").x, crate::collision::EYE_HEIGHT + 0.001, 3.0);
    for _ in 0..90 {
        advance(&mut p, &mut game, &input, &mut RenderSettings::default());
        input = input.without_presses();
    }
    assert!(p.camera.position.z >= 0.35 + 0.35 - 1e-3, "stopped at a: {:?}", p.camera.position);
}

#[test]
fn a_moving_platform_carries_a_walker_and_at_puts_one_elsewhere() {
    let lift = "object lift\n  shape box\n  at 0 0 0\n  size 3 0.2 3\n  mover 6 0 0 3\n";
    let mut game = world(&format!("{lift}{}", walker("npc", 0.0, 0.0).replace("0.901", "1.001")));
    let mut p = player();
    run(&mut game, &mut p, 90);
    let x = at(&game, "npc").x;
    assert!((x - 3.0).abs() < 0.1, "carried half way in 1.5 s: {x}");
    assert_eq!(read(&game, "npc", ObjectValue::Ground), Value::Name("lift".into()));
    let id = game.find("npc").unwrap();
    game.set_property(id, ObjectValue::At, Value::numbers(&[20.0, 5.0, 0.0]), 0.0, Ease::Linear).unwrap();
    run(&mut game, &mut p, 1);
    assert!(at(&game, "npc").x == 20.0 && read(&game, "npc", ObjectValue::Grounded) == Value::Switch(false));
}

#[test]
fn copies_walk_by_their_script_and_destroyed_ones_are_gone() {
    let template = "object runner\n  shape box\n  size 0.7 1.8 0.7\n  at 0 0.901 -5\n  walker radius 0.3\n  template\n  script go.script\n";
    let mut game = world(&format!("{FLOOR}{template}"));
    let source = game.find("runner").unwrap();
    let copy = game.spawn_copy(source, Some(Vec3::new(-5.0, 0.901, 5.0)), None).unwrap();
    let mut p = player();
    for _ in 0..60 {
        let events = advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        assert!(events.iter().all(|e| !e.to_string().contains("error")), "{events:?}");
    }
    let x = at(&game, "runner #1").x;
    assert!((x - -3.0).abs() < 0.05, "its script walks it 2 m a second: {x}");
    assert_eq!(game.walkers().len(), 1, "the template does not walk");
    game.destroy(copy);
    run(&mut game, &mut p, 1);
    assert!(game.walkers().is_empty());
}

#[test]
fn a_world_without_walker_lines_has_no_walkers_and_the_same_run_is_the_same_bits() {
    let mut game = world(FLOOR);
    assert!(game.walkers.is_none());
    run(&mut game, &mut player(), 3);
    let once = || {
        let mut game = world(&format!("{FLOOR}{}{}", walker("a", -3.0, 0.2), walker("b", 3.0, 0.0)));
        let mut p = player();
        let mut out = Vec::new();
        for i in 0..240 {
            if i % 40 == 0 {
                walk(&mut game, "a", 2.0, (i % 80) as f32 / 40.0 - 0.5);
                walk(&mut game, "b", -1.5, 0.3);
            }
            run(&mut game, &mut p, 1);
            let (a, b) = (at(&game, "a"), at(&game, "b"));
            out.push([a.x, a.y, a.z, b.x, b.y, b.z].map(f32::to_bits));
        }
        out
    };
    assert_eq!(once(), once());
}
