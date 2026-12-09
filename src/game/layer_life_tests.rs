//! Layers over an object's life: the player's push and a walker against
//! the player follow the masks both ways, copies keep them, and spawning,
//! destroying and switching layers many times leaves every count flat.

use super::layer_tests::{body_at, read, set, steps, world, FLOOR};
use super::props::ObjectValue;
use super::*;
use crate::control::{Input, Key, Player};

/// A walking player at the scene's start.
fn walker_player(game: &Game) -> Player {
    let mut p = Player::new(game.start_camera(), 0.0, false);
    p.set_mode(crate::control::Mode::Walk);
    p
}

#[test]
fn the_player_neither_stops_at_nor_pushes_a_body_whose_mask_leaves_it_out() {
    for (mask, meets) in [("", true), ("  collides-with ground\n", false)] {
        let lines = format!(
            "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n  layer ground\n\
             object crate\n  shape box\n  at 0 0.5 4\n  body\n  mass 15\n{mask}"
        );
        let mut game = world("start 0 1.601 8 0 0", &lines);
        let mut p = walker_player(&game);
        steps(&mut game, &mut p, &Input::default().hold(Key::W), 120);
        let (crate_z, eyes_z) = (body_at(&game, "crate").z, p.camera.position.z);
        assert_eq!(crate_z < 3.0, meets, "{mask:?}: pushed along: crate at {crate_z}");
        assert_eq!(eyes_z > crate_z, meets, "{mask:?}: kept behind it: eyes at {eyes_z}, crate at {crate_z}");
    }
}

#[test]
fn a_walker_walks_through_the_player_only_when_its_mask_leaves_default_out() {
    let dir = std::env::temp_dir().join("lumel-layer-life-tests-go");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("go.script"), "function on_step()\n  set(self, \"walk\", vec(0, 0, 2))\nend\n").unwrap();
    for (mask, through) in [("", false), ("  collides-with ground\n", true)] {
        let lines = format!(
            "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n  layer ground\n\
             object npc\n  shape box\n  size 0.7 1.8 0.7\n  at 0 0.901 0\n  walker\n  script go.script\n{mask}"
        );
        let text = format!("lumel scene 1\nstart 0 1.601 3 0 0\n{lines}");
        let (scene_file, problems) = crate::scene_file::parse(&text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
        let mut p = walker_player(&game);
        steps(&mut game, &mut p, &Input::default(), 120);
        let z = match game.property(game.find("npc").unwrap(), ObjectValue::At).unwrap() {
            Value::Numbers([_, _, z, _]) => z,
            v => panic!("{v:?}"),
        };
        assert_eq!(z > 3.5, through, "{mask:?}: the walker reached z {z} (the player stands at 3)");
    }
}

#[test]
fn copies_keep_their_layers_and_masks() {
    let lines = format!(
        "{FLOOR}object box\n  shape box\n  at 0 3 0\n  layer crates\n  collides-with crates\n  touched-by none\n  \
         touch-reach 2\n  template\n"
    );
    let mut game = world("start 0 1 10 0 0", &lines);
    let copy = game.spawn_copy(game.find("box").unwrap(), None, None).unwrap();
    let name = game.get(copy).unwrap().name.clone();
    let wanted = [
        (ObjectValue::Layers, "crates"),
        (ObjectValue::CollidesWith, "crates"),
        (ObjectValue::TouchedBy, "none"),
        (ObjectValue::TouchReach, "2"),
    ];
    for (p, text) in wanted {
        assert_eq!(read(&game, &name, p), text, "{}", p.name());
    }
}

/// Every count that could grow with objects coming and going or changing layers.
fn counts(game: &Game) -> [usize; 6] {
    let bodies = game.bodies().len();
    [
        game.slots.len(),
        game.things().count(),
        game.scene().objects.len(),
        game.scene().layers.len(),
        bodies,
        game.active.len(),
    ]
}

#[test]
fn spawning_destroying_and_switching_layers_leaves_every_count_flat() {
    let lines = format!(
        "{FLOOR}object box\n  shape box\n  at 0 3 0\n  body\n  layer crates\n  collectible\n  template\n\
         object wall\n  shape box\n  at 5 1 0\n  layer walls\n"
    );
    let mut game = world("start 0 1 10 0 0", &lines);
    let mut p = Player::new(game.start_camera(), 0.0, false);
    let template = game.find("box").unwrap();
    let mut warm = None;
    for i in 0..600 {
        let copy = game.spawn_copy(template, None, None).unwrap();
        let name = game.get(copy).unwrap().name.clone();
        let (layer, mask) = [("crates", "all"), ("walls", "default walls"), ("default", "none")][i % 3];
        set(&mut game, &name, ObjectValue::Layers, layer).unwrap();
        set(&mut game, &name, ObjectValue::CollidesWith, mask).unwrap();
        set(&mut game, "wall", ObjectValue::TouchedBy, mask).unwrap();
        steps(&mut game, &mut p, &Input::default(), 1);
        game.destroy(copy);
        steps(&mut game, &mut p, &Input::default(), 1);
        if i == 100 {
            warm = Some(counts(&game));
        }
    }
    assert_eq!(Some(counts(&game)), warm, "slots, things, drawn objects, layer names, bodies, active slots");
}
