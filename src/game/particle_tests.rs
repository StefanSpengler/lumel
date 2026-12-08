//! Objects that give particles in the running world: scene lines, rules
//! and scripts that burst, start and stop them, copies, hidden and removed
//! objects, local space riding a mover, and same input, same particles.

use super::props::{ObjectValue, Value};
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

fn world_in(test: &str, lines: &str, scripts: &[(&str, &str)]) -> Game {
    let dir = std::env::temp_dir().join(format!("lumel-particle-tests-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in scripts {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

fn steps(game: &mut Game, n: usize) {
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    for _ in 0..n {
        advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
    }
}

fn count(game: &Game, name: &str) -> usize {
    game.scene().particles.iter().find(|s| &*s.name == name).map_or(0, |s| s.particles.len())
}

const SMOKE: &str = "object chimney\n  shape box\n  at 0 2 0\n  particles on\n  particle-rate 60\n  \
                     particle-life 2 2\n  particle-burst 5\n\
                     object sparks\n  at 4 1 0\n  particles off\n  particle-burst 20\n  particle-speed 2 4\n  \
                     particle-spread 180\n";

#[test]
fn particle_lines_make_swarms_that_flow_and_wait_for_bursts() {
    let mut game = world_in("lines", SMOKE, &[]);
    assert_eq!(game.scene().particles.len(), 2, "one per object with a particles line, a shape or none");
    steps(&mut game, 60);
    assert_eq!(count(&game, "chimney"), 5 + 60, "its start burst and a second of flow");
    assert_eq!(count(&game, "sparks"), 0, "off: nothing until a burst");
    let sparks = game.find("sparks").unwrap();
    assert_eq!(game.property(sparks, ObjectValue::Particles).unwrap(), Value::Name("off".into()));
    game.set_property(sparks, ObjectValue::Particles, Value::Name("burst".into()), 0.0, Ease::Linear).unwrap();
    steps(&mut game, 1);
    assert_eq!(count(&game, "sparks"), 20);
    assert_eq!(game.property(sparks, ObjectValue::Particles).unwrap(), Value::Name("off".into()), "still off");
    let live = game.property(sparks, ObjectValue::ParticleCount).unwrap();
    assert_eq!(live, Value::numbers(&[20.0]), "the count reads the live particles");
    let err = game.set_property(sparks, ObjectValue::ParticleCount, Value::numbers(&[3.0]), 0.0, Ease::Linear);
    assert!(err.unwrap_err().contains("read-only"));
    let none = game.property(game.find("chimney").unwrap(), ObjectValue::ParticleColorEnd).unwrap();
    assert_eq!(none, Value::numbers(&[1.0, 1.0, 1.0]), "the end colour follows the start colour");
}

#[test]
fn a_rule_and_a_script_burst_start_and_stop_them() {
    let lines = "script scene.script\n\
                 on event pop set object sparks particles burst\n\
                 object sparks\n  particles off\n  particle-burst 10\n  particle-rate 120\n  particle-life 5 5\n";
    let script = "function on_step()\n  if step() == 3 then\n    find(\"sparks\").particles = \"burst\"\n  end\n  \
                  if step() == 10 then\n    find(\"sparks\").particles = \"on\"\n  end\nend\n";
    let mut game = world_in("rules", lines, &[("scene.script", script)]);
    game.emit_event("pop", None);
    steps(&mut game, 5);
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    assert_eq!(count(&game, "sparks"), 20, "the rule's burst, then the script's");
    steps(&mut game, 5);
    let on = count(&game, "sparks");
    assert_eq!(on, 30 + 2, "turning on fires its burst too, and that step flows 2");
    steps(&mut game, 30);
    assert_eq!(count(&game, "sparks"), on + 60, "half a second at 120 a second");
    let sparks = game.find("sparks").unwrap();
    game.set_property(sparks, ObjectValue::Particles, Value::Name("none".into()), 0.0, Ease::Linear).unwrap();
    assert!(game.scene().particles.is_empty(), "none takes them away");
    let err = game.property(sparks, ObjectValue::ParticleRate).unwrap_err();
    assert!(err.contains("gives no particles"), "{err}");
}

#[test]
fn copies_get_the_settings_and_removed_or_hidden_objects_stop_drawing() {
    let mut game = world_in("copies", SMOKE, &[]);
    let chimney = game.find("chimney").unwrap();
    steps(&mut game, 10);
    let copy = game.spawn_copy(chimney, Some(Vec3::new(9.0, 0.0, 0.0)), None).unwrap();
    steps(&mut game, 1);
    let swarms: Vec<&str> = game.scene().particles.iter().map(|s| &*s.name).collect();
    assert_eq!(swarms, ["chimney", "sparks", "chimney #1"]);
    assert_eq!(count(&game, "chimney #1"), 5 + 1, "its own start burst and one step");
    game.set_property(chimney, ObjectValue::Visible, Value::Switch(false), 0.0, Ease::Linear).unwrap();
    steps(&mut game, 1);
    assert!(game.scene().particles[0].hidden, "hidden: still stepping, not drawn");
    assert!(game.destroy(copy));
    steps(&mut game, 1);
    assert_eq!(game.scene().particles.len(), 2, "its particles go with it");
}

#[test]
fn local_particles_ride_a_mover_and_world_ones_stay() {
    let lines = "object cart\n  shape box\n  mover 10 0 0 1\n  particles on\n  particle-rate 0\n  particle-burst 1\n  \
                 particle-speed 0 0\n  particle-life 9 9\n  particle-space local\n\
                 object trail\n  shape box\n  mover 10 0 0 1\n  particles on\n  particle-rate 0\n  particle-burst 1\n  \
                 particle-speed 0 0\n  particle-life 9 9\n";
    let mut game = world_in("local", lines, &[]);
    steps(&mut game, 1);
    steps(&mut game, 30);
    let (cart, trail) = (&game.scene().particles[0], &game.scene().particles[1]);
    let now = |s: &crate::particles::Swarm| crate::particles::place(s, &s.frame, &s.particles[0], 0.0).0;
    assert!((now(cart).x - 5.0).abs() < 0.3, "rides the cart halfway: {:?}", now(cart));
    assert!(now(trail).x < 0.5, "born at the start, stays there: {:?}", now(trail));
}

#[test]
fn changing_space_keeps_live_particles_where_they_are() {
    let lines = "object fountain\n  at 10 0 0\n  turn 0 90 0\n  particles on\n  particle-rate 30\n  \
                 particle-life 5 5\n  particle-speed 1 1\n";
    let mut game = world_in("space", lines, &[]);
    steps(&mut game, 60);
    let fountain = game.find("fountain").unwrap();
    let all = |game: &Game| -> Vec<(Vec3, Vec3)> {
        let s = &game.scene().particles[0];
        s.particles.iter().map(|p| crate::particles::place(s, &s.frame, p, 0.0)).collect()
    };
    let before = all(&game);
    for space in ["local", "world"] {
        game.set_property(fountain, ObjectValue::ParticleSpace, Value::Name(space.into()), 0.0, Ease::Linear).unwrap();
        for ((a, va), (b, vb)) in before.iter().zip(all(&game)) {
            assert!(
                (*a - b).length() < 1e-4 && (*va - vb).length() < 1e-4,
                "{space}: {a:?} {va:?} moved to {b:?} {vb:?}"
            );
        }
    }
}

#[test]
fn particle_life_and_speed_read_back_smallest_first() {
    let mut game = world_in("order", "object fire\n  particles on\n", &[]);
    let fire = game.find("fire").unwrap();
    game.set_property(fire, ObjectValue::ParticleLife, Value::numbers(&[3.0, 1.0]), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.property(fire, ObjectValue::ParticleLife).unwrap(), Value::numbers(&[1.0, 3.0]));
}

#[test]
fn the_same_world_makes_the_same_particles() {
    let lines = format!("{SMOKE}  particle-area 2 1 2\n  particle-area-shape ball\n");
    let run = || {
        let mut game = world_in("same", &lines, &[]);
        steps(&mut game, 90);
        game.scene().particles.clone()
    };
    assert_eq!(run(), run());
}
