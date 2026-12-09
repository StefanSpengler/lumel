//! The patched drawn scene is the one a rebuild makes, through many spawns
//! and removals of plain objects, models with parts, hidden objects and
//! templates, with the player's body after them.

use super::*;

/// A world with a camera (so the player's body is drawn last) and a model.
fn world() -> Game {
    let lines = "lumel scene 1\nstart 0 1 50 0 0\nplayer walk\ncamera follow\n  mode orbit\n  distance 4\n\
                 object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n\
                 object crate\n  shape box\n  at 2 1 0\n\
                 object hero\n  shape model figure.gltf\n  at 4 0 0\n\
                 object ghost\n  shape ball\n  at 6 1 0\n  visible off\n\
                 object coin\n  shape box\n  size 0.3\n  template\n\
                 object gun\n  shape box\n  at 0 3 0\n  size 0.1\n  spawner 1 3 coin\n";
    let (scene_file, problems) = crate::scene_file::parse(lines);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/models");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

/// Every drawn object in full, and each slot's place.
fn drawn(game: &Game) -> (Vec<String>, Vec<u32>) {
    (game.scene.objects.iter().map(|o| format!("{o:?}")).collect(), game.drawn.clone())
}

#[test]
fn a_patched_scene_is_the_rebuilt_one() {
    let mut game = world();
    game.sync();
    assert!(game.body.is_some() && game.scene.objects.len() > 6, "a body and a model's parts to keep in place");
    let originals: Vec<Thing> = game.things().map(|(_, t)| t.clone()).collect();
    let mut seed = 99u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n
    };
    let (mut patched, mut rebuilt) = (0, 0);
    for round in 0..300 {
        // A few changes a round, and now and then more than a patch takes.
        let changes = if round % 37 == 5 { 40 } else { 1 + next(4) };
        for k in 0..changes {
            let live: Vec<ObjectId> = game.things().map(|(id, _)| id).collect();
            if next(3) == 0 && live.len() > 2 {
                game.remove(live[next(live.len())]);
            } else {
                let mut t = originals[next(originals.len())].clone();
                t.name = format!("copy {round} {k}");
                t.hidden = next(5) == 0;
                game.spawn(t);
            }
        }
        let many = game.pending.len() > super::drawn::MOST;
        game.sync();
        let patch = drawn(&game);
        game.dirty = true;
        game.sync();
        assert_eq!(patch, drawn(&game), "round {round}");
        *(if many { &mut rebuilt } else { &mut patched }) += 1;
    }
    assert!(patched > 250 && rebuilt > 5, "{patched} patched, {rebuilt} rebuilt");
}
