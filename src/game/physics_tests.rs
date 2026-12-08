//! Physics bodies in the running world: drawn between steps, pushed and
//! stood on by the walking player, never pushing it into walls, spawned and
//! woken like any object, and an exact replay of the example scene.

use super::*;
use crate::control::{Input, Key, Player};
use crate::render::RenderSettings;

const FLOOR: &str = "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n";

/// A world from scene lines (after the header and `start`).
fn world(start: &str, lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\n{start}\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

/// A player at the scene's start, walking if `walk`.
fn player(game: &Game, walk: bool) -> Player {
    let mut p = Player::new(game.start_camera(), 0.0, false);
    if walk {
        p.set_mode(crate::control::Mode::Walk);
    }
    p
}

fn steps(game: &mut Game, player: &mut Player, input: &Input, n: usize) {
    for _ in 0..n {
        advance(player, game, input, &mut RenderSettings::default());
    }
}

/// The object called `name` as drawn now, and its thing.
fn drawn<'a>(game: &'a Game, name: &str) -> &'a Object {
    game.scene().objects.iter().find(|o| &*o.name == name).unwrap()
}

/// Where the body called `name` is (its object's position after the last step).
fn at(game: &Game, name: &str) -> Vec3 {
    game.bodies().into_iter().find(|b| b.1 == name).unwrap().2
}

#[test]
fn a_body_falls_lands_and_frames_between_steps_show_an_in_between_pose() {
    let mut game =
        world("start 0 1 10 0 0", &format!("{FLOOR}object crate\n  shape box\n  at 0 3 0\n  turn 0 30 0\n  body\n"));
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 20);
    let o = drawn(&game, "crate");
    let s = o.slide.as_deref().unwrap();
    let (since, now) = (s.since.unwrap(), p.time());
    let (from, to) = (o.position_at(since), o.position_at(now));
    assert!(to.y < from.y, "falling: {from:?} then {to:?}");
    let half = o.model_matrix((since + now) * 0.5).transform_point(Vec3::ZERO);
    assert!((half - (from + to) * 0.5).length() < 1e-5, "half way between steps: {half:?}");
    assert_eq!(o.position_at(now), at(&game, "crate"), "the drawn pose is the body's");
    steps(&mut game, &mut p, &Input::default(), 100);
    let landed = at(&game, "crate");
    assert!((landed.y - 0.5).abs() < 0.02, "rests on the floor: {landed:?}");
    // Still turned 30 degrees about Y, drawn exactly as the scene turned it.
    let x_axis = drawn(&game, "crate").turn_matrix(p.time()).transform_point(Vec3::new(1.0, 0.0, 0.0));
    let want = crate::math::Mat4::rotation_y(30f32.to_radians()).transform_point(Vec3::new(1.0, 0.0, 0.0));
    assert!((x_axis - want).length() < 1e-3, "{x_axis:?} vs {want:?}");
    let (_, _, _, state) = game.bodies()[0];
    assert!(!state.awake, "asleep on the floor after two seconds");
}

/// Walks forward (-z) from z = 3 into a 1 m crate of `mass` kg for 2 seconds:
/// where the crate is, and where the player's eyes are.
fn push(mass: f32) -> (Vec3, Vec3) {
    let lines = format!("{FLOOR}object crate\n  shape box\n  at 0 0.5 0\n  body\n  mass {mass}\n");
    let mut game = world("player walk\nstart 0 1.6 3 0 0", &lines);
    let mut p = player(&game, true);
    steps(&mut game, &mut p, &Input::default().hold(Key::W), 120);
    (at(&game, "crate"), p.camera.position)
}

#[test]
fn the_walking_player_pushes_a_light_crate_and_not_a_heavy_one() {
    let (light, eyes) = push(20.0);
    assert!(light.z < -2.0 && light.x.abs() < 0.05, "a 20 kg crate goes ahead: {light:?}");
    // Touching is 0.85 m apart (half the crate and the body's radius); pushed, it may slide a little ahead.
    assert!(eyes.z - light.z < 1.5, "the player keeps up with it: {eyes:?}");
    let (heavy, eyes) = push(5000.0);
    assert!((heavy - Vec3::new(0.0, 0.5, 0.0)).length() < 0.01, "a 5 t crate holds: {heavy:?}");
    assert!(eyes.z > 0.84, "the player stops at it: {eyes:?}");
}

#[test]
fn the_player_stands_on_a_body_and_rides_it() {
    // A platform sliding 6 m along x over 3 s, a crate on it, the player on the crate.
    let lines = format!(
        "{FLOOR}object platform\n  shape box\n  at 0 0.25 0\n  size 4 0.5 4\n  mover 6 0.25 0 3\n\
         object crate\n  shape box\n  at 0 1 0\n  size 2 1 2\n  body\n"
    );
    let mut game = world("player walk\nstart 0 3.1 0 0 0", &lines);
    let mut p = player(&game, true);
    // Half a second for the crate to catch up with the platform (it slips first).
    steps(&mut game, &mut p, &Input::default(), 40);
    let offset = |game: &Game, p: &Player| p.camera.position.x - at(game, "crate").x;
    let (start, was) = (offset(&game, &p), at(&game, "crate").x);
    steps(&mut game, &mut p, &Input::default(), 60);
    // A second at the platform's 2 m/s.
    let moved = at(&game, "crate").x - was;
    assert!((moved - 2.0).abs() < 0.02, "the platform carried the crate {moved} m");
    assert!((offset(&game, &p) - start).abs() < 0.02, "the crate carried the player");
    let on = p.walker.standing_on.and_then(|slot| game.slot_name(slot));
    assert_eq!(on, Some("crate"));
}

#[test]
fn a_body_never_pushes_the_player_into_a_wall() {
    // Sideways gravity slides a heavy box into the player, who stands against a wall.
    let lines = format!(
        "{FLOOR}object wall\n  shape box\n  at -1 2 0\n  size 1 4 4\n\
         object block\n  shape box\n  at 3 0.6 0\n  size 1.2\n  body\n  mass 1000\n  friction 0\n"
    );
    let mut game = world("player walk\ngravity -20 -9.81 0\nstart 0 1.6 0 0 0", &lines);
    let mut p = player(&game, true);
    let wall = game.find("wall").unwrap();
    for _ in 0..180 {
        steps(&mut game, &mut p, &Input::default(), 1);
        let body = crate::collision::Capsule::body(p.camera.position);
        let gap = separation(&body, &game.shape_of(wall, p.time()).unwrap()).gap;
        assert!(gap > -1e-3, "inside the wall by {gap}");
    }
    assert!(at(&game, "block").x < 1.5, "the block came up to the player");
}

#[test]
fn a_spawned_copy_of_a_body_falls_and_a_removed_floor_wakes_what_slept_on_it() {
    let lines = format!(
        "{FLOOR}object shelf\n  shape box\n  at 5 1 0\n  size 2 0.2 2\n\
         object box template\n  shape box\n  size 0.5\n  body\n  template\n\
         object dropper\n  at 0 4 0\n  spawner 0.5 1 box template\n\
         object sleeper\n  shape box\n  at 5 1.35 0\n  size 0.5\n  body\n\
         object button\n  shape box\n  at 0 1 8\n  size 1\n  trigger remove shelf\n"
    );
    let mut game = world("start 0 1 20 0 0", &lines);
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 120);
    let copy = at(&game, "box template #1");
    assert!((copy.y - 0.25).abs() < 0.02 && copy.x.abs() < 0.01, "the copy fell to the floor: {copy:?}");
    let asleep = |game: &Game| game.bodies().iter().find(|b| b.1 == "sleeper").unwrap().3.awake;
    assert!(!asleep(&game), "the sleeper sleeps on its shelf");
    // Touch the button: the shelf goes, the sleeper wakes and falls.
    p.camera.position = Vec3::new(0.0, 1.0, 8.0);
    steps(&mut game, &mut p, &Input::default(), 60);
    assert!(at(&game, "sleeper").y < 0.3, "it fell when its shelf went: {:?}", at(&game, "sleeper"));
}

#[test]
fn a_copy_in_a_removed_solids_slot_does_not_hit_itself() {
    // The player touches the button at once, so the door goes before the
    // first copy, which then takes the door's slot, inside where the door was.
    let lines = format!(
        "{FLOOR}object door\n  shape box\n  at 0 3 0\n  size 6\n\
         object box template\n  shape box\n  size 0.5\n  body\n  template\n\
         object dropper\n  at 0 4 0\n  spawner 0.5 1 box template\n\
         object button\n  shape box\n  at 0 1 8\n  size 1\n  trigger remove door\n"
    );
    let mut game = world("start 0 1 20 0 0", &lines);
    let door = game.find("door").unwrap();
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 1);
    p.camera.position = Vec3::new(0.0, 1.0, 8.0);
    steps(&mut game, &mut p, &Input::default(), 150);
    assert!(game.find("door").is_none(), "the button removed the door");
    let copy = game.bodies().into_iter().find(|b| b.1 == "box template #1").unwrap();
    assert_eq!(copy.0.index, door.index, "the copy reused the door's slot");
    assert!((copy.2.y - 0.25).abs() < 0.02 && copy.2.x.abs() < 0.01, "fell straight down: {:?}", copy.2);
}

#[test]
fn a_moving_solid_has_a_velocity_even_when_two_steps_read_the_same_time() {
    let lines = format!("{FLOOR}object platform\n  shape box\n  at 0 0.25 0\n  size 4 0.5 4\n  mover 6 0.25 0 3\n");
    let game = world("start 0 1 10 0 0", &format!("{lines}object crate\n  shape box\n  at 0 1 0\n  body\n"));
    let platform = game.find("platform").unwrap().index;
    let around = physics::Around { game: &game, time: 1.0, since: 1.0, movers: &[] };
    let v = crate::physics::Statics::velocity(&around, platform, Vec3::new(0.0, 0.5, 0.0));
    assert!(v.x.is_finite() && v.y.is_finite() && v.z.is_finite(), "{v:?}");
}

#[test]
fn a_world_without_bodies_has_no_physics() {
    let mut game = world("start 0 1 10 0 0", FLOOR);
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 5);
    assert!(game.physics.is_none() && game.bodies().is_empty() && game.hits().is_empty());
    assert_eq!(game.physics_hash(), 0);
}

#[test]
fn hits_name_objects_by_id_lower_first() {
    let mut game =
        world("start 0 1 10 0 0", &format!("{FLOOR}object ball\n  shape ball\n  at 0 2 0\n  size 0.3\n  body\n"));
    let mut p = player(&game, false);
    let mut hits = Vec::new();
    for _ in 0..90 {
        steps(&mut game, &mut p, &Input::default(), 1);
        hits.extend(game.hits());
    }
    let (floor, ball) = (game.find("floor").unwrap(), game.find("ball").unwrap());
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!((hits[0].a, hits[0].b), (floor, ball));
    assert!((hits[0].normal - Vec3::UP).length() < 1e-4, "from the floor up to the ball");
}

#[test]
fn setting_a_bodys_at_or_turn_moves_the_body_itself_and_wakes_it() {
    use super::props::{ObjectValue, Value};
    let mut game = world("start 0 1 10 0 0", &format!("{FLOOR}object crate\n  shape box\n  at 0 0.5 0\n  body\n"));
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 150);
    assert!(!game.bodies()[0].3.awake, "asleep on the floor");
    let id = game.find("crate").unwrap();
    let set = |game: &mut Game, prop, v: &[f32]| {
        game.set_property(id, prop, Value::numbers(v), 0.0, Ease::Linear).unwrap();
    };
    set(&mut game, ObjectValue::At, &[5.0, 3.0, 0.0]);
    let (_, _, now, state) = game.bodies()[0];
    assert!((now - Vec3::new(5.0, 3.0, 0.0)).length() < 1e-5, "the body jumped: {now:?}");
    assert!(state.awake && state.velocity == Vec3::ZERO, "{state:?}");
    steps(&mut game, &mut p, &Input::default(), 120);
    let landed = at(&game, "crate");
    assert!((landed - Vec3::new(5.0, 0.5, 0.0)).length() < 0.02, "fell from there: {landed:?}");
    assert_eq!(drawn(&game, "crate").position_at(p.time()), landed, "drawn where the body is");
    set(&mut game, ObjectValue::Turn, &[0.0, 90.0, 0.0]);
    let x_axis = drawn(&game, "crate").turn_matrix(p.time()).transform_point(Vec3::new(1.0, 0.0, 0.0));
    assert!((x_axis - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5, "turned a quarter: {x_axis:?}");
    let turn = game.property(id, ObjectValue::Turn).unwrap();
    let Value::Numbers([x, y, z, _]) = turn else { panic!("{turn:?}") };
    assert!(x.abs() < 1e-3 && (y - 90.0).abs() < 1e-3 && z.abs() < 1e-3, "reads back: {turn:?}");
    assert!((at(&game, "crate") - landed).length() < 1e-5, "turning keeps it where it is");
}

#[test]
fn a_sized_body_collides_at_its_new_size_and_a_body_cannot_be_attached() {
    use super::props::{ObjectValue, Value};
    let lines =
        format!("{FLOOR}object crate\n  shape box\n  at 0 0.5 0\n  body\nobject cart\n  shape box\n  at 4 0.5 0\n");
    let mut game = world("start 0 1 10 0 0", &lines);
    let mut p = player(&game, false);
    steps(&mut game, &mut p, &Input::default(), 10);
    let id = game.find("crate").unwrap();
    game.set_property(id, ObjectValue::Size, Value::numbers(&[3.0, 3.0, 3.0]), 0.0, Ease::Linear).unwrap();
    steps(&mut game, &mut p, &Input::default(), 120);
    let rests = at(&game, "crate");
    assert!((rests.y - 1.5).abs() < 0.02, "a 3 m crate rests on the floor, not in it: {rests:?}");
    let cart = game.find("cart").unwrap();
    let no = game.attach(id, cart).unwrap_err();
    assert!(no.contains("physics body"), "{no}");
}

#[test]
fn the_example_scene_replays_to_the_same_bits() {
    let run = || {
        let (scene_file, _) = crate::scene_file::read("scenes/physics.scene").unwrap();
        let mut game = Game::from_scene_file(&scene_file, Path::new("scenes")).unwrap();
        let mut p = player(&game, false);
        steps(&mut game, &mut p, &Input::default(), 600);
        game.physics_hash()
    };
    let first = run();
    assert_eq!(first, run());
    assert_eq!(first, 11312063119131982656, "the pinned hash of 10 s of scenes/physics.scene");
}
