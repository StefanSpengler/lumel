//! Tests for the running world: IDs, every part, the step order and each tie-break.

use super::*;
use crate::control::{Input, Key, Player, Toggle};
use crate::render::RenderSettings;

/// A world from scene lines (after the header); problems are not checked, so
/// a trigger may name an object that doesn't exist.
fn world(lines: &str) -> Game {
    let (scene_file, _) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 10 0 0\n{lines}"));
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

/// A player standing still at (x, 1, z) from time 0.
fn player_at(x: f32, z: f32) -> Player {
    Player::new(Camera::new(Vec3::new(x, 1.0, z)), 0.0, false)
}

/// Moves the player to (x, 1, z), then takes one step; returns what happened as text.
fn step_at(game: &mut Game, player: &mut Player, x: f32, z: f32) -> Vec<String> {
    player.camera.position = Vec3::new(x, 1.0, z);
    let events = advance(player, game, &Input::default(), &mut RenderSettings::default());
    events.iter().map(|e| e.to_string()).collect()
}

fn alive(game: &Game, name: &str) -> bool {
    game.find(name).is_some()
}

const COIN: &str = "  shape box\n  size 0.5\n  collectible\n";

#[test]
fn a_removed_id_never_finds_a_new_object() {
    let mut game = world(&format!("object a\n{COIN}  at 0 1 0\nobject b\n{COIN}  at 5 1 0\n"));
    let a = game.find("a").unwrap();
    let copy = game.get(a).unwrap().clone();
    assert!(game.remove(a) && !game.remove(a), "removing twice does nothing the second time");
    let new = game.spawn(Thing { name: "new".into(), ..copy });
    assert_ne!(new, a);
    assert!(game.get(a).is_none() && game.get(new).unwrap().name == "new", "the slot is reused, the old ID stays dead");
    game.sync();
    let names: Vec<_> = game.scene().objects.iter().map(|o| &*o.name).collect();
    assert_eq!(names, ["new", "b"], "the scene follows the slots");
}

#[test]
fn touching_a_coin_collects_it_once_and_staying_inside_does_nothing_more() {
    let mut game = world(&format!("object coin\n{COIN}  at 0 1 0\n"));
    let mut player = player_at(0.0, 3.0);
    assert!(step_at(&mut game, &mut player, 0.0, 3.0).is_empty());
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.5), ["collected coin"], "the sphere reaches the box");
    assert_eq!((game.score(), alive(&game, "coin"), game.scene().objects.len()), (1, false, 0));
    assert!(step_at(&mut game, &mut player, 0.0, 0.0).is_empty());
}

#[test]
fn the_touch_sphere_has_its_radius() {
    let mut game = world(&format!("object coin\n{COIN}  at 0 1 0\n"));
    let mut player = player_at(0.0, 3.0);
    // The box ends at z = 0.25: 0.4 m away is a touch, a little more is not.
    assert!(step_at(&mut game, &mut player, 0.0, 0.66).is_empty());
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.64), ["collected coin"]);
    // A long box turned 45 degrees: the box around it reaches x = 1.485, z = -1.485,
    // further out than the bar's own ends (the quick distance check must not cut it).
    let mut game = world("object bar\n  shape box\n  at 0 1 0\n  size 4 0.5 0.2\n  turn 0 45 0\n  collectible\n");
    let mut player = player_at(0.0, 9.0);
    assert!(step_at(&mut game, &mut player, 1.8, -1.8).is_empty(), "past the corner");
    assert_eq!(step_at(&mut game, &mut player, 1.75, -1.75), ["collected bar"], "0.37 m from the corner");
}

#[test]
fn a_trigger_fires_once_per_entry_not_every_step_inside() {
    let mut game = world("object button\n  shape box\n  at 0 1 0\n  trigger start door\nobject door\n  shape box\n  at 9 1 0\n  mover 9 5 0 2 waiting\n");
    let mut player = player_at(0.0, 5.0);
    let mut fired = 0;
    for z in [5.0, 0.0, 0.0, 0.1, 5.0, 0.0, 0.0] {
        fired += step_at(&mut game, &mut player, 0.0, z).len();
    }
    assert_eq!(fired, 2, "entered twice");
}

#[test]
fn a_trigger_starts_a_mover_from_this_step() {
    let mut game = world("object button\n  shape box\n  at 0 1 0\n  trigger start door\nobject door\n  shape box\n  at 9 1 0\n  mover 9 5 0 2 waiting\n");
    let mut player = player_at(0.0, 5.0);
    let door = |game: &Game, time: f32| game.scene().objects[1].position_at(time).y;
    for _ in 0..30 {
        step_at(&mut game, &mut player, 0.0, 5.0);
    }
    assert_eq!(door(&game, 9.0), 1.0, "waits");
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.0), ["button triggered start door"]);
    let now = player.time();
    assert_eq!((door(&game, now), door(&game, now + 1.0), door(&game, now + 60.0)), (1.0, 3.0, 5.0));
}

#[test]
fn an_object_removed_this_step_still_had_its_touch_counted() {
    // The button comes first in slot order and removes the coin, touched in the same step.
    let mut game = world(&format!(
        "object button\n  shape box\n  at 0 1 0\n  trigger remove coin\nobject coin\n{COIN}  at 0 1 0.3\n"
    ));
    let mut player = player_at(0.0, 5.0);
    step_at(&mut game, &mut player, 0.0, 5.0);
    let events = step_at(&mut game, &mut player, 0.0, 0.2);
    assert_eq!(events, ["button triggered remove coin", "collected coin"]);
    assert_eq!((game.score(), alive(&game, "coin")), (1, false));
}

#[test]
fn triggering_a_missing_or_removed_object_does_nothing() {
    let mut game = world(&format!(
        "object a\n  shape box\n  at 0 1 0\n  trigger remove coin\n  trigger start ghost\n  trigger stop coin\n\
         object coin\n{COIN}  at 20 1 0\n"
    ));
    let mut player = player_at(0.0, 5.0);
    for z in [5.0, 0.0, 5.0, 0.0] {
        step_at(&mut game, &mut player, 0.0, z);
    }
    assert!(!alive(&game, "coin") && alive(&game, "a"), "the second entry finds nothing to remove or stop");
    assert_eq!(game.score(), 0);
}

#[test]
fn a_kill_waits_for_the_end_of_the_step_and_keeps_the_score() {
    let mut game = world(&format!("object lava\n  shape box\n  at 0 1 0\n  kill\nobject coin\n{COIN}  at 0 1 0.2\n"));
    let mut player = player_at(0.0, 5.0);
    step_at(&mut game, &mut player, 0.0, 5.0);
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.0), ["killed by lava", "collected coin"]);
    assert_eq!((player.camera.position, game.score()), (game.start_camera().position, 1));
}

#[test]
fn a_kill_while_walking_stands_the_body_still_at_the_start() {
    let mut game = world("object lava\n  shape box\n  at 0 1 0\n  kill\n");
    let mut player = player_at(0.0, 5.0);
    step_at(&mut game, &mut player, 0.0, 5.0);
    player.set_mode(crate::control::Mode::Walk);
    // Mid-jump, off a platform.
    player.walker.motion.velocity = Vec3::new(1.0, 5.0, 0.0);
    (player.walker.on_ground, player.walker.standing_on) = (false, Some(3));
    player.walker.platform_velocity = Vec3::new(0.0, 2.0, 0.0);
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.0), ["killed by lava"]);
    assert_eq!(player.walker, crate::control::Walker::default(), "no speed, timers or platform kept");
}

/// One step far away, then one with the eyes at `eyes` in `mode`; returns
/// what happened in the second as text.
fn step_from(game: &mut Game, mode: crate::control::Mode, eyes: Vec3) -> Vec<String> {
    let mut player = player_at(0.0, 9.0);
    advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
    player.set_mode(mode);
    player.camera.position = eyes;
    let events = advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
    events.iter().map(|e| e.to_string()).collect()
}

#[test]
fn a_walking_body_touches_a_low_coin_the_flying_sphere_does_not() {
    use crate::control::Mode;
    let coin = "object coin\n  shape box\n  at 0 0.1 0\n  size 0.2\n  collectible\n";
    // Eyes 1.6 m up, 0.45 m from the coin's middle: the feet are beside it.
    let eyes = Vec3::new(0.0, 1.6, 0.45);
    assert!(step_from(&mut world(coin), Mode::Fly, eyes).is_empty(), "the sphere is 1.4 m above it");
    assert_eq!(step_from(&mut world(coin), Mode::Walk, eyes), ["collected coin"]);
    let far = Vec3::new(0.0, 1.6, 0.56);
    assert!(step_from(&mut world(coin), Mode::Walk, far).is_empty(), "more than 0.05 m past the body");
}

#[test]
fn a_walking_body_that_falls_out_of_the_world_starts_again() {
    let mut game = world("");
    let mut player = player_at(0.0, 5.0);
    player.set_mode(crate::control::Mode::Walk);
    player.camera.position = Vec3::new(0.0, -40.0, 5.0);
    let events = advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
    assert!(events.is_empty(), "still above the limit");
    player.camera.position = Vec3::new(0.0, -60.0, 5.0);
    let events = advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
    assert_eq!(events, [Event::Fell]);
    assert_eq!(player.camera.position, game.start_camera().position);
    assert_eq!(player.walker, crate::control::Walker::default(), "no fall speed kept");
}

#[test]
fn a_walking_body_stands_on_nothing_once_its_ground_is_removed() {
    // A plate that removes itself when touched, over a floor far below.
    let mut game = world(
        "object plate\n  shape box\n  at 0 0.5 0\n  size 4 1 4\n  trigger remove plate\nobject floor\n  \
         shape box\n  at 0 -5 0\n  size 20 1 20\n",
    );
    let mut player = player_at(0.0, 0.0);
    player.set_mode(crate::control::Mode::Walk);
    player.camera.position = Vec3::new(0.0, 3.0, 0.0);
    let mut settings = RenderSettings::default();
    for step in 0..60 {
        let events = advance(&mut player, &mut game, &Input::default(), &mut settings);
        if events.iter().any(|e| e.to_string() == "plate triggered remove plate") {
            assert_eq!((player.walker.standing_on, player.walker.on_ground), (None, false), "step {step}");
            return;
        }
    }
    panic!("the plate was never touched");
}

#[test]
fn spawners_copy_their_template_on_time_up_to_their_maximum() {
    let mut game = world(
        "object coin template\n  shape box\n  at 50 0 0\n  size 0.5\n  collectible\n  template\n\
         object maker\n  at 3 1 0\n  spawner 0.5 2 coin template\n",
    );
    assert!(game.scene().objects.is_empty(), "templates are not drawn");
    let mut player = player_at(50.0, 0.0);
    let mut events = Vec::new();
    for _ in 0..120 {
        events.extend(step_at(&mut game, &mut player, 50.0, -1.0)); // away from the spawner
    }
    assert_eq!(events, ["spawned coin template #1", "spawned coin template #2"], "every 30 steps, at most 2");
    assert_eq!(game.score(), 0);
    let copy = game.get(game.find("coin template #1").unwrap()).unwrap();
    assert_eq!(copy.object.as_ref().unwrap().position, Vec3::new(3.0, 1.0, 0.0), "at the spawner");
    assert_eq!(game.scene().objects.len(), 2);
    // Collect one: the next due step makes #3.
    assert_eq!(step_at(&mut game, &mut player, 3.0, 0.0), ["collected coin template #1", "collected coin template #2"]);
    let mut later = Vec::new();
    for _ in 0..30 {
        later.extend(step_at(&mut game, &mut player, 50.0, -1.0));
    }
    assert_eq!(later, ["spawned coin template #3"]);
    assert_active_list(&game);
}

/// The step's list of slots to look at is exactly the live touchable things and spawners, in slot order.
fn assert_active_list(game: &Game) {
    let expected: Vec<u32> = game.things().filter(|(_, t)| t.active()).map(|(id, _)| id.index).collect();
    assert_eq!(game.active, expected);
}

#[test]
fn the_step_looks_only_at_what_it_needs_and_in_slot_order() {
    let mut game = world(&format!(
        "object wall\n  shape box\n  at 9 1 9\nobject a\n{COIN}  at 0 1 0\nobject b\n{COIN}  at 5 1 0\n\
         object maker\n  at 3 1 3\n  spawner 1 5 b\n"
    ));
    assert_eq!(game.active, [1, 2, 3], "not the plain wall");
    let a = game.find("a").unwrap();
    let copy = game.get(a).unwrap().clone();
    game.remove(a);
    assert_eq!(game.active, [2, 3]);
    let wall = game.find("wall").unwrap();
    game.remove(wall);
    game.spawn(Thing { name: "c".into(), ..copy });
    assert_eq!(game.active, [0, 2, 3], "a copy in an earlier freed slot comes first");
    assert_active_list(&game);
}

#[test]
fn removing_a_template_stops_its_spawners() {
    let mut game = world(
        "object coin template\n  shape box\n  at 50 0 0\n  collectible\n  template\n\
         object maker\n  at 3 1 0\n  spawner 0.5 9 coin template\n\
         object off switch\n  shape box\n  at -9 1 0\n  trigger remove coin template\n",
    );
    let mut player = player_at(0.0, 5.0);
    for _ in 0..30 {
        step_at(&mut game, &mut player, 0.0, 5.0);
    }
    assert!(alive(&game, "coin template #1"));
    step_at(&mut game, &mut player, -9.0, 0.0);
    let mut events = Vec::new();
    for _ in 0..90 {
        events.extend(step_at(&mut game, &mut player, 0.0, 5.0));
    }
    assert!(events.is_empty() && !alive(&game, "coin template"), "{events:?}");
}

#[test]
fn the_world_waits_while_the_clock_is_paused() {
    let mut game = world("object maker\n  at 3 1 0\n  spawner 0.1 9 t\nobject t\n  shape box\n  template\n");
    let (mut player, mut settings) = (player_at(0.0, 5.0), RenderSettings::default());
    advance(&mut player, &mut game, &Input::default().press(Toggle::Pause), &mut settings);
    for _ in 0..30 {
        advance(&mut player, &mut game, &Input::default().hold(Key::W), &mut settings);
    }
    assert_eq!((game.steps(), game.things().count()), (0, 2), "the camera flies, the world stands still");
    advance(&mut player, &mut game, &Input::default().press(Toggle::Pause), &mut settings);
    assert_eq!(game.steps(), 1, "the step that starts the clock again is a world step");
}

#[test]
fn the_world_steps_every_step_at_a_late_start_time() {
    // At 600,000 s one step (1/60 s) is below the clock's f32 precision.
    let mut game = world("object maker\n  at 3 1 0\n  spawner 0.1 9 t\nobject t\n  shape box\n  template\n");
    let (mut player, mut settings) =
        (Player::new(Camera::new(Vec3::ZERO), 600_000.0, false), RenderSettings::default());
    for _ in 0..30 {
        advance(&mut player, &mut game, &Input::default(), &mut settings);
    }
    assert_eq!(game.steps(), 30);
}

#[test]
fn starting_inside_something_is_not_a_touch() {
    let mut game = world(&format!("object coin\n{COIN}  at 0 1 0\n"));
    let mut player = player_at(0.0, 0.0);
    assert!(step_at(&mut game, &mut player, 0.0, 0.0).is_empty());
    step_at(&mut game, &mut player, 0.0, 5.0);
    assert_eq!(step_at(&mut game, &mut player, 0.0, 0.0), ["collected coin"]);
}

#[test]
fn the_same_inputs_give_the_same_world() {
    let run = || {
        let mut game = world(&format!(
            "object a\n{COIN}  at 0 1 -3\n  spin 0 2 0\nobject b\n  shape box\n  at 2 1 -6\n  mover 2 3 -6 1\n  \
             trigger remove a\nobject s\n  at 0 1 -8\n  spawner 0.25 3 c\nobject c\n{COIN}  template\n"
        ));
        let (mut player, mut settings) = (player_at(0.0, 0.0), RenderSettings::default());
        for i in 0..600 {
            let input = if i % 200 < 100 { Input::default().hold(Key::W) } else { Input::default().hold(Key::S) };
            advance(&mut player, &mut game, &input, &mut settings);
        }
        (game.summary(), player)
    };
    let (a, b) = (run(), run());
    assert!(a.0.contains("score"), "{}", a.0);
    assert_eq!(a, b);
}

#[test]
fn the_still_scene_has_what_a_trigger_removes_by_name() {
    let game = world(
        "object wall\n  shape box\n  at 0 1 -3\nobject gate\n  shape box\n  at 0 1 -6\n\
         object button\n  shape box\n  at 2 1 0\n  trigger remove GATE\n",
    );
    let still: Vec<_> = game.still_scene().objects.iter().map(|o| o.name.to_string()).collect();
    assert_eq!(still, ["wall", "gate"], "the gate is solid until the button removes it (play knows when)");
}

#[test]
fn a_remade_scene_draws_each_object_by_its_own_name() {
    let mut game =
        world(&format!("object a\n{COIN}  at 0 1 0\nobject b\n{COIN}  at 5 1 0\nobject c\n{COIN}  at 9 1 0\n"));
    let names = |game: &mut Game| {
        game.sync();
        game.scene().objects.iter().map(|o| o.name.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(names(&mut game), ["a", "b", "c"]);
    let a = game.find("a").unwrap();
    let copy = game.get(a).unwrap().clone();
    // Removed and its slot taken again between two remakes: the slot was drawn as "a".
    game.remove(a);
    game.spawn(Thing { name: "new".into(), ..copy.clone() });
    assert_eq!(names(&mut game), ["new", "b", "c"], "the reused slot draws its new name, not the old one");
    game.remove(game.find("b").unwrap());
    assert_eq!(names(&mut game), ["new", "c"], "every later drawn object moved up one place");
}

#[test]
fn a_built_world_without_parts_draws_the_same_scene() {
    let scene = crate::demo::build_scene(None);
    let names: Vec<crate::scene::Name> = scene.objects.iter().map(|o| o.name.clone()).collect();
    let game = Game::from_scene(scene, crate::demo::default_camera());
    let after: Vec<crate::scene::Name> = game.scene().objects.iter().map(|o| o.name.clone()).collect();
    assert_eq!(after, names);
    assert!(!game.keeps_score() && game.still_scene().objects.len() == names.len());
}
