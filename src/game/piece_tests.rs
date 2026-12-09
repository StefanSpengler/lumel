//! Pieces in the running world: parts hanging from their parents, spawning
//! a piece by file (names in spawn order, links, shared templates), `part`
//! in scripts, a hidden part, and an edit to a piece file reaching every
//! placement.

use super::*;
use crate::control::command::{ObjectValue, Value};
use crate::control::{Input, Player};
use crate::render::RenderSettings;

/// A door: the sill is the root, the panel hangs from the hinge.
const DOOR: &str = "lumel piece 1\n\
    object sill\n  shape box\n  size 1.3 0.02 0.3\n\n\
    object hinge\n  shape box\n  at -0.5 1 0\n  size 0.04 2 0.04\n\n\
    object panel\n  parent hinge\n  shape box\n  at 0.5 0 0\n  size 1 2 0.05\n  color 0.5 0.3 0.2\n";

/// A folder of its own with `files`, and the world of the scene `lines` there.
fn world(test: &str, lines: &str, files: &[(&str, &str)]) -> (Game, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("lumel-game-pieces-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    (Game::from_scene_file(&scene_file, &dir).unwrap(), dir)
}

fn steps(game: &mut Game, n: usize) -> Vec<String> {
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    let mut out = Vec::new();
    for _ in 0..n {
        let events = advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
        out.extend(events.iter().map(|e| e.to_string()));
    }
    out
}

fn get(game: &Game, name: &str, prop: ObjectValue) -> Value {
    let id = game.find(name).unwrap_or_else(|| panic!("no {name}"));
    game.property(id, prop).unwrap()
}

fn at(game: &Game, name: &str) -> Vec3 {
    match get(game, name, ObjectValue::At) {
        Value::Numbers([x, y, z, _]) => Vec3::new(x, y, z),
        other => panic!("{other:?}"),
    }
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn a_part_hangs_from_its_parent_and_turns_with_it() {
    let (mut game, _) = world("hang", "object d\n  use door.piece\n  at 2 0 0\n", &[("door.piece", DOOR)]);
    assert_eq!(get(&game, "d.panel", ObjectValue::Parent), Value::Name("d.hinge".into()));
    assert_eq!(get(&game, "d.hinge", ObjectValue::Parent), Value::Name("d".into()));
    assert!(near(at(&game, "d.panel"), Vec3::new(2.0, 1.0, 0.0)), "{:?}", at(&game, "d.panel"));
    let hinge = game.find("d.hinge").unwrap();
    game.set_property(hinge, ObjectValue::Turn, Value::numbers(&[0.0, -90.0, 0.0]), 0.0, Ease::Linear).unwrap();
    steps(&mut game, 1);
    // Swung a quarter about the hinge at (1.5, 1, 0): from +x of it to +z of it.
    assert!(near(at(&game, "d.panel"), Vec3::new(1.5, 1.0, 0.5)), "{:?}", at(&game, "d.panel"));
    let root = game.find("d").unwrap();
    game.set_property(root, ObjectValue::At, Value::numbers(&[2.0, 3.0, 0.0]), 0.0, Ease::Linear).unwrap();
    steps(&mut game, 1);
    assert!(near(at(&game, "d.panel"), Vec3::new(1.5, 4.0, 0.5)), "the whole door moves: {:?}", at(&game, "d.panel"));
}

#[test]
fn placing_only_what_moved_gives_the_same_world_bit_for_bit() {
    // A door whose hinge swings, one spinning, one on a mover, a box hanging
    // from a falling body, and two that stand still: each step and each frame
    // between steps must match placing every attached object every time.
    let lines = "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n\n\
        object d\n  use door.piece\n  at 2 0 0\n\n\
        object s\n  use door.piece\n  at -3 0 0\n  spin 0 1 0\n\n\
        object m\n  use door.piece\n  at 0 0 -4\n  mover 0 0 -8 2\n\n\
        object still\n  use door.piece\n  at 8 0 0\n\n\
        object c\n  shape box\n  at 6 3 0\n  size 0.5\n  body\n\n\
        object rider\n  parent c\n  shape box\n  at 0 0.5 0\n  size 0.2\n";
    let (mut fast, _) = world("same", lines, &[("door.piece", DOOR)]);
    let (mut all, _) = world("same-all", lines, &[("door.piece", DOOR)]);
    let bits = |game: &Game| -> Vec<(String, [u32; 9])> {
        let v = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        let one = |o: &crate::scene::Object| {
            let [p, r, s] = [v(o.position), v(o.rotation), v(o.scale)];
            [p[0], p[1], p[2], r[0], r[1], r[2], s[0], s[1], s[2]]
        };
        let mut out: Vec<_> = game.scene().objects.iter().map(|o| (format!("drawn {}", o.name), one(o))).collect();
        out.extend(game.things().filter_map(|(_, t)| Some((t.name.clone(), one(t.object.as_ref()?)))));
        out
    };
    for step in 0..120 {
        if step == 10 {
            for game in [&mut fast, &mut all] {
                let hinge = game.find("d.hinge").unwrap();
                game.set_property(hinge, ObjectValue::Turn, Value::numbers(&[0.0, -90.0, 0.0]), 1.0, Ease::Linear)
                    .unwrap();
            }
        }
        all.place_all_next();
        steps(&mut fast, 1);
        steps(&mut all, 1);
        assert_eq!(bits(&fast), bits(&all), "after step {step}");
        let time = (step + 1) as f32 / 60.0 + 0.5 / 60.0;
        all.place_all_next();
        fast.blend_frame(0.5, time);
        all.blend_frame(0.5, time);
        assert_eq!(bits(&fast), bits(&all), "in the frame after step {step}");
    }
    assert!(at(&fast, "c").y < 2.5, "the body fell, carrying its rider");
    assert!(at(&fast, "d.panel").z > 0.4, "the door swung");
}

#[test]
fn a_still_world_of_parts_is_placed_at_load_so_the_first_step_moves_nothing() {
    // Placing a part works its place out again from its parent's, which can
    // land a bit off the built numbers: done at load, the first step and the
    // first frame's rows find nothing changed (a city of thousands of parts).
    let lines = "object d\n  use door.piece\n  at 2 0 0\n  turn 0 90 0\n  size 1.6\n\n\
        object e\n  use door.piece\n  at -3 0 1\n  turn 0 -90 0\n  size 0.8 1.2 0.8\n";
    let (mut game, _) = world("still", lines, &[("door.piece", DOOR)]);
    let bits = |game: &Game| -> Vec<[u32; 9]> {
        let v = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        let one = |o: &crate::scene::Object| {
            let [p, r, s] = [v(o.position), v(o.rotation), v(o.scale)];
            [p[0], p[1], p[2], r[0], r[1], r[2], s[0], s[1], s[2]]
        };
        game.scene().objects.iter().map(one).collect()
    };
    let loaded = bits(&game);
    steps(&mut game, 1);
    assert_eq!(bits(&game), loaded, "the first step moved a still part");
}

#[test]
fn a_world_made_from_the_scene_as_written_holds_every_part() {
    // An editor or a reload hands over the scene as written, its use lines unplaced.
    let lines = "script s.script\nobject d\n  use door.piece\n  at 2 0 0\n";
    let script = "function on_start()\n  spawn(\"door.piece\", vec(0, 0, 0))\nend\n";
    let (_, dir) = world("written", lines, &[("door.piece", DOOR), ("s.script", script)]);
    let (written, _) = crate::scene_file::parse(&format!("lumel scene 1\n{lines}"));
    let textures = SceneFileTextures::load(&written, &dir);
    let mut game = Game::from_scene_file_with(&written, &dir, &textures).unwrap();
    assert!(near(at(&game, "d.panel"), Vec3::new(2.0, 1.0, 0.0)));
    steps(&mut game, 1);
    assert!(game.find("door@1.panel").is_some(), "{:?}", game.script_lines().errors);
}

#[test]
fn spawned_pieces_are_named_in_spawn_order_and_hang_together() {
    let lines = "on start spawn door.piece at 0 0 -3\n\
        object door@2\n  shape box\n  at 9 0 0\n\
        object maker\n  shape box\n  at 0 0 9\n  on event more spawn door.piece at 4 0 -3\n";
    let (mut game, _) = world("spawn", lines, &[("door.piece", DOOR)]);
    let events = steps(&mut game, 1);
    assert!(
        events.iter().any(|e| e == "spawned door@1") && events.iter().any(|e| e == "spawned door@1.panel"),
        "{events:?}"
    );
    game.emit_event("more", None);
    steps(&mut game, 1);
    assert!(game.find("door@3.panel").is_some(), "door@2 is a scene object's name, so the next copy is door@3");
    assert_eq!(get(&game, "door@3.panel", ObjectValue::Parent), Value::Name("door@3.hinge".into()));
    assert!(
        near(at(&game, "door@1.panel"), Vec3::new(0.0, 1.0, -3.0))
            && near(at(&game, "door@3"), Vec3::new(4.0, 0.0, -3.0))
    );
    // The templates stay out of the world, and every copy shares their meshes.
    let template = game.find("door.piece").expect("the template root");
    assert!(game.get(template).unwrap().template);
    let mesh = |name: &str| game.get(game.find(name).unwrap()).unwrap().object.as_ref().unwrap().mesh;
    assert_eq!(mesh("door@1.panel"), mesh("door@3.panel"));
    let unknown = game.spawn_piece("other.piece", None, None).unwrap_err();
    assert!(
        unknown.contains("other.piece was not made ready") && unknown.contains("spawn(\"other.piece\""),
        "{unknown}"
    );
}

#[test]
fn a_spawned_pieces_own_lines_name_its_own_parts() {
    // The root swings its hinge and spawns another piece; coin is a template in the piece.
    let swing = "lumel piece 1\nobject sill\n  shape box\n  on event swing set object hinge turn 0 -90 0\n  \
        on event more spawn coin.piece at 9 0 0\n\n\
        object hinge\n  shape box\n  at 0 1 0\n\n\
        object coin\n  shape ball\n  at 0 3 0\n  template\n";
    let coin = "lumel piece 1\nobject c\n  shape ball\n";
    // The piece's spawn is relative to the piece file, as its other paths are.
    let lines = "on start spawn parts/swing.piece at 4 0 0\n";
    let (mut game, _) = world("own", lines, &[("parts/swing.piece", swing), ("parts/coin.piece", coin)]);
    steps(&mut game, 1);
    assert!(game.find("swing@1.hinge").is_some());
    assert!(game.find("swing@1.coin").is_none(), "a template part stays a template");
    game.emit_event("swing", None);
    game.emit_event("more", None);
    steps(&mut game, 1);
    assert_eq!(get(&game, "swing@1.hinge", ObjectValue::Turn), Value::numbers(&[0.0, -90.0, 0.0]));
    assert_eq!(
        get(&game, "parts/swing.piece.hinge", ObjectValue::Turn),
        Value::numbers(&[0.0, 0.0, 0.0]),
        "not the template"
    );
    assert!(game.find("coin@1").is_some(), "spawn coin.piece names a file, not the part coin");
}

#[test]
fn a_script_spawns_a_piece_and_turns_a_part_it_finds_by_name() {
    let script = "function on_start()\n\
          local d = spawn(\"parts/door.piece\", vec(1, 0, -2))\n\
          print(d.name .. \" \" .. part(d, \"panel\").name)\n\
          set(part(d, \"hinge\"), \"turn\", vec(0, -90, 0))\n\
          print(alive(find(\"door@1.panel\")))\n\
          part(d, \"hnge\")\n\
        end\n";
    let lines = "script s.script\nobject floor\n  shape box\n  at 0 -0.5 0\n";
    let (mut game, _) = world("script", lines, &[("parts/door.piece", DOOR), ("s.script", script)]);
    steps(&mut game, 2);
    let lines = game.script_lines();
    assert_eq!(lines.log, ["door@1 door@1.panel", "true"], "{:?}", lines.errors);
    assert!(lines.errors.iter().any(|e| e.contains("'door@1' has no part 'hnge'")), "{:?}", lines.errors);
    assert!(near(at(&game, "door@1.panel"), Vec3::new(0.5, 1.0, -1.5)), "{:?}", at(&game, "door@1.panel"));
}

#[test]
fn an_edit_to_the_piece_reaches_every_placement_but_not_an_override() {
    let lines = "object a\n  use door.piece\n\nobject b\n  use door.piece\n  at 3 0 0\n\n\
        object c\n  use door.piece\n  at 6 0 0\n  panel.color 0 1 0\n";
    let (game, dir) = world("edit", lines, &[("door.piece", DOOR)]);
    assert_eq!(get(&game, "b.panel", ObjectValue::Color), Value::numbers(&[0.5, 0.3, 0.2]));
    std::fs::write(dir.join("door.piece"), DOOR.replace("color 0.5 0.3 0.2", "color 0.1 0.2 0.9")).unwrap();
    let (scene_file, _) = crate::scene_file::parse(&format!("lumel scene 1\n{lines}"));
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    for name in ["a.panel", "b.panel"] {
        assert_eq!(get(&game, name, ObjectValue::Color), Value::numbers(&[0.1, 0.2, 0.9]), "{name}");
    }
    assert_eq!(get(&game, "c.panel", ObjectValue::Color), Value::numbers(&[0.0, 1.0, 0.0]), "the override wins");
}

#[test]
fn a_hidden_part_is_not_drawn_and_a_body_in_a_piece_falls_on_its_own() {
    let crate_piece = "lumel piece 1\nobject shelf\n  shape box\n  size 2 0.1 1\n\n\
        object box\n  shape box\n  at 0 2 0\n  size 0.3\n  body\n";
    let lines = "object floor\n  shape box\n  at 0 -0.5 0\n  size 20 1 20\n\n\
        object d\n  use door.piece\n  panel.visible off\n\n\
        object s\n  use crate.piece\n  at 5 1 0\n";
    let (mut game, _) = world("hidden", lines, &[("door.piece", DOOR), ("crate.piece", crate_piece)]);
    assert_eq!(get(&game, "d.panel", ObjectValue::Visible), Value::Switch(false));
    assert!(game.scene().objects.iter().all(|o| &*o.name != "d.panel"), "not drawn");
    assert!(near(at(&game, "s.box"), Vec3::new(5.0, 3.0, 0.0)), "placed from the piece's root");
    assert_eq!(get(&game, "s.box", ObjectValue::Parent), Value::Name("none".into()), "a body hangs from nothing");
    steps(&mut game, 30);
    assert!(at(&game, "s.box").y < 3.0, "it fell: {:?}", at(&game, "s.box"));
}
