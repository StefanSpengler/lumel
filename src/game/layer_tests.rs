//! One layer set in the running world: the defaults are what always was,
//! and each mask changes exactly its system: the walking player, walkers,
//! physics bodies (both ways round), touches, questions, and set at run
//! time; a body's speed limits.

use super::props::{ObjectValue, Value};
use super::queries::{Ask, Filter as Question};
use super::*;
use crate::control::{Input, Key, Player};
use crate::render::RenderSettings;

pub(super) const FLOOR: &str = "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n";

pub(super) fn world(start: &str, lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\n{start}\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

pub(super) fn steps(game: &mut Game, player: &mut Player, input: &Input, n: usize) {
    for _ in 0..n {
        advance(player, game, input, &mut RenderSettings::default());
    }
}

pub(super) fn read(game: &Game, name: &str, p: ObjectValue) -> String {
    p.text(&game.property(game.find(name).unwrap(), p).unwrap())
}

pub(super) fn set(game: &mut Game, name: &str, p: ObjectValue, words: &str) -> Result<(), String> {
    let value = p.read(&words.split_whitespace().collect::<Vec<_>>()).map_err(|e| e.1)?;
    game.set_property(game.find(name).unwrap(), p, value, 0.0, Ease::Linear)
}

/// Where the body called `name` is now.
pub(super) fn body_at(game: &Game, name: &str) -> Vec3 {
    game.bodies().into_iter().find(|b| b.1 == name).unwrap().2
}

#[test]
fn the_defaults_are_what_always_was() {
    let game = world("start 0 1 10 0 0", "object a\n  shape box\n  body\nobject b\n  shape box\n  layer roof\n");
    let wanted = [
        (ObjectValue::Layers, "default"),
        (ObjectValue::CollidesWith, "all"),
        (ObjectValue::TouchedBy, "all"),
        (ObjectValue::TouchReach, "0"),
        (ObjectValue::MaxSpeed, "200"),
        (ObjectValue::PushOutSpeed, "3"),
    ];
    for (p, text) in wanted {
        assert_eq!(read(&game, "a", p), text, "{}", p.name());
    }
    assert_eq!(read(&game, "b", ObjectValue::Layers), "roof");
    assert_eq!(game.scene().objects[0].layers, crate::scene::DEFAULT_LAYER);
    assert_eq!(game.scene().objects[1].layers, 1, "named layers keep their bits");
}

/// How far a walking player holding W gets towards a wall at z = 5 with `wall_lines`.
fn walked_to(wall_lines: &str) -> f32 {
    let wall = format!("object wall\n  shape box\n  at 0 1 5\n  size 6 2 1\n{wall_lines}");
    let mut game = world("start 0 1.601 9 0 0", &format!("{FLOOR}{wall}"));
    let mut p = Player::new(game.start_camera(), 0.0, false);
    p.set_mode(crate::control::Mode::Walk);
    steps(&mut game, &mut p, &Input::default().hold(Key::W), 180);
    p.camera.position.z
}

#[test]
fn the_walking_player_meets_only_solids_whose_mask_has_its_layer() {
    assert!(walked_to("") > 5.3, "blocked by a plain wall");
    assert!(walked_to("  layer glass\n") > 5.3, "any layer it is in: the player collides with all");
    assert!(walked_to("  layer glass\n  collides-with glass\n") < 4.0, "its mask leaves the player's default out");
    assert!(walked_to("  collides-with default\n") > 5.3);
}

/// Where a body dropped onto the floor stops (y), with lines for each.
fn dropped(body_lines: &str, floor_lines: &str) -> f32 {
    let lines = format!("{FLOOR}{floor_lines}object crate\n  shape box\n  at 0 3 0\n  body\n{body_lines}");
    let mut game = world("start 0 1 10 0 0", &lines);
    let mut p = Player::new(game.start_camera(), 0.0, false);
    steps(&mut game, &mut p, &Input::default(), 90);
    body_at(&game, "crate").y
}

#[test]
fn a_body_and_a_solid_collide_only_when_both_want_it() {
    assert!((dropped("", "") - 0.5).abs() < 0.02, "rests on the floor");
    assert!(dropped("  layer crates\n  collides-with walls\n", "") < -1.0, "the body's mask leaves the floor out");
    assert!(dropped("", "  layer ground\n  collides-with ground\n") < -1.0, "the floor's leaves the body out");
    let both = dropped("  layer crates\n", "  layer ground\n  collides-with crates\n");
    assert!((both - 0.5).abs() < 0.02, "each in the other's mask: {both}");
}

#[test]
fn two_bodies_pass_through_each_other_when_one_refuses() {
    let lines = |top: &str| {
        format!(
            "{FLOOR}object low\n  shape box\n  at 0 0.5 0\n  body\n  layer crates\n\
             object high\n  shape box\n  at 0 2.5 0\n  body\n{top}"
        )
    };
    for (top, through) in [("", false), ("  collides-with default\n", true)] {
        let mut game = world("start 0 1 10 0 0", &lines(top));
        let mut p = Player::new(game.start_camera(), 0.0, false);
        steps(&mut game, &mut p, &Input::default(), 120);
        let y = body_at(&game, "high").y;
        assert_eq!(y < 1.0, through, "{top:?}: {y}");
    }
}

#[test]
fn a_walker_walks_through_what_its_mask_leaves_out() {
    let script = std::env::temp_dir().join("lumel-layer-tests-go");
    std::fs::create_dir_all(&script).unwrap();
    std::fs::write(script.join("go.script"), "function on_step()\n  set(self, \"walk\", vec(2, 0, 0))\nend\n").unwrap();
    let ends = |mask: &str| {
        let lines = format!(
            "{FLOOR}object wall\n  shape box\n  at 3 1 0\n  size 1 2 6\n  layer walls\n\
             object npc\n  shape box\n  size 0.7 1.8 0.7\n  at 0 0.901 0\n  walker\n  script go.script\n{mask}"
        );
        let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let mut game = Game::from_scene_file(&scene_file, &script).unwrap();
        let mut p = Player::new(game.start_camera(), 0.0, false);
        steps(&mut game, &mut p, &Input::default(), 150);
        match game.property(game.find("npc").unwrap(), ObjectValue::At).unwrap() {
            Value::Numbers([x, ..]) => x,
            v => panic!("{v:?}"),
        }
    };
    assert!(ends("") < 2.2, "stopped by the wall");
    assert!(ends("  collides-with default\n") > 4.0, "walks through walls");
}

#[test]
fn touches_follow_touched_by_and_reach_further_by_touch_reach() {
    let coin =
        |lines: &str| format!("object coin\n  shape box\n  at 0 1 0\n  size 0.2 0.2 0.2\n  collectible\n{lines}");
    // The coin comes to 0.8 m from a still flying player: 0.7 from its box, out of the 0.4 m touch.
    let collected = |lines: &str| {
        let mut game = world("start 0 1 0.8 0 0", &coin(lines));
        let mut p = Player::new(game.start_camera(), 0.0, false);
        set(&mut game, "coin", ObjectValue::At, "0 1 10").unwrap();
        steps(&mut game, &mut p, &Input::default(), 2);
        set(&mut game, "coin", ObjectValue::At, "0 1 0").unwrap();
        steps(&mut game, &mut p, &Input::default(), 2);
        game.find("coin").is_none()
    };
    assert!(!collected(""), "too far");
    assert!(collected("  touch-reach 0.31\n"), "0.4 + 0.31 reaches 0.7");
    assert!(!collected("  touch-reach 0.29\n"));
    assert!(!collected("  touch-reach 1\n  touched-by crates\n"), "the player touches as default");
    assert!(collected("  touch-reach 1\n  touched-by crates default\n"));
}

#[test]
fn questions_keep_only_their_layers() {
    let lines = "object a\n  shape box\n  at 0 0 0\nobject b\n  shape box\n  at 0 0 -3\n  layer walls\n\
                 object c\n  shape box\n  at 0 0 -6\n  layer walls props\n";
    let mut game = world("start 0 1 10 0 0", lines);
    let all = Ask::RayAll { from: Vec3::new(0.0, 0.0, 10.0), dir: Vec3::new(0.0, 0.0, -1.0), max: 100.0 };
    let mut names = |layers: &[&str]| {
        let filter = Question { layers: layers.iter().map(|s| s.to_string()).collect(), ..Question::default() };
        game.ask(&all, &filter).map(|a| a.found.iter().map(|f| game.get(f.id).unwrap().name.clone()).collect())
    };
    assert_eq!(names(&[]).unwrap(), ["a", "b", "c"]);
    assert_eq!(names(&["walls"]).unwrap(), ["b", "c"]);
    assert_eq!(names(&["props", "DEFAULT"]).unwrap(), ["a", "c"]);
    let err: Result<Vec<String>, String> = names(&["wals"]);
    assert!(err.unwrap_err().contains("'wals'"), "a name the scene doesn't have is an error");
}

#[test]
fn layers_and_masks_set_while_running_change_drawing_bodies_and_reads() {
    let lines = format!(
        "{FLOOR}object crate\n  shape box\n  at 0 0.5 0\n  body\nobject roof\n  shape box\n  at 10 3 0\n  layer roof\n"
    );
    let mut game = world("start 0 1 10 0 0", &lines);
    let mut p = Player::new(game.start_camera(), 0.0, false);
    steps(&mut game, &mut p, &Input::default(), 30);
    set(&mut game, "crate", ObjectValue::Layers, "roof").unwrap();
    assert_eq!(read(&game, "crate", ObjectValue::Layers), "roof");
    let drawn = game.scene().objects.iter().find(|o| &*o.name == "crate").unwrap();
    assert_eq!(drawn.layers, 1, "the drawn copy too, so cameras hiding roof leave it out");
    set(&mut game, "floor", ObjectValue::CollidesWith, "default").unwrap();
    assert_eq!(read(&game, "floor", ObjectValue::CollidesWith), "default");
    steps(&mut game, &mut p, &Input::default(), 60);
    assert!(body_at(&game, "crate").y < -1.0, "the floor no longer meets the resting crate: it woke and fell");
    let wrong = set(&mut game, "crate", ObjectValue::CollidesWith, "rooof").unwrap_err();
    assert!(wrong.contains("'rooof'") && wrong.contains("roof"), "{wrong}");
    assert!(set(&mut game, "crate", ObjectValue::Layers, "all").is_err(), "all is a mask word");
    set(&mut game, "crate", ObjectValue::TouchedBy, "none").unwrap();
    assert_eq!(read(&game, "crate", ObjectValue::TouchedBy), "none");
}

#[test]
fn max_speed_caps_a_body_and_push_out_speed_how_fast_it_leaves_an_overlap() {
    let fall = |lines: &str| {
        let mut game = world("start 0 1 10 0 0", &format!("object rock\n  shape box\n  at 0 100 0\n  body\n{lines}"));
        let mut p = Player::new(game.start_camera(), 0.0, false);
        steps(&mut game, &mut p, &Input::default(), 60);
        game.bodies()[0].3.velocity.length()
    };
    assert!((fall("") - 9.81).abs() < 0.2, "a second of free fall");
    assert!((fall("  max-speed 2\n") - 2.0).abs() < 1e-4, "{}", fall("  max-speed 2\n"));
    // Half sunk into the floor: pushed out at most push-out-speed.
    let risen = |lines: &str| {
        let sunk = format!("{FLOOR}object crate\n  shape box\n  at 0 0.2 0\n  body\n{lines}");
        let mut game = world("start 0 1 10 0 0", &sunk);
        let mut p = Player::new(game.start_camera(), 0.0, false);
        steps(&mut game, &mut p, &Input::default(), 6);
        body_at(&game, "crate").y - 0.2
    };
    let (fast, slow) = (risen(""), risen("  push-out-speed 0.5\n"));
    assert!(fast > 0.1 && slow < 0.06, "default 3 m/s: {fast}; 0.5 m/s: {slow}");
}
