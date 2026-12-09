//! Objects playing clips in the running world: clip lines, posing in the
//! step only, own meshes per object, blends, scripts, copies and their
//! meshes kept, riding a bone, and same input, same vertices.

use super::clip_values::ClipValue;
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

const FIGURE: &str = "object hero\n  shape model figure.gltf\n";

fn world_in(test: &str, lines: &str, scripts: &[(&str, &str)]) -> Game {
    let dir = std::env::temp_dir().join(format!("lumel-anim-tests-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    let figure = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/models/figure.gltf");
    std::fs::copy(figure, dir.join("figure.gltf")).unwrap();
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

/// The drawn vertices of object `name`'s parts.
fn drawn(game: &Game, name: &str) -> Vec<Vec3> {
    let scene = game.scene();
    let i = scene.find(name).unwrap();
    scene.parts_of(scene.objects[i].mesh).iter().flat_map(|&m| scene.mesh(m).vertices.iter().map(|v| v.pos)).collect()
}

#[test]
fn a_copy_of_a_posed_object_never_shares_its_meshes() {
    let mut game =
        world_in("live-copy", &format!("{FIGURE}  clip walk\nobject still\n  shape model figure.gltf\n"), &[]);
    steps(&mut game, 10);
    let hero = game.find("hero").unwrap();
    game.set_clip(hero, "walk", ClipValue::Weight, 0.0, 0.0, Ease::Linear).unwrap();
    steps(&mut game, 2);
    let copy = game.spawn_copy(hero, Some(Vec3::new(3.0, 0.0, 0.0)), None).unwrap();
    let copy_name = game.get(copy).unwrap().name.clone();
    game.set_clip(hero, "walk", ClipValue::Weight, 1.0, 0.0, Ease::Linear).unwrap();
    steps(&mut game, 7);
    // Its clips weigh 0: the rest pose, like an object without clips.
    assert_eq!(drawn(&game, &copy_name), drawn(&game, "still"), "the copy rides its own (rest) meshes");
    assert_ne!(drawn(&game, "hero"), drawn(&game, "still"), "the original walks");
}

/// The lowest point of the left foot's part of the figure: where its leg swings to.
fn left_foot_z(game: &Game, name: &str) -> f32 {
    let v = drawn(game, name);
    v.iter().filter(|p| p.x > 0.05 && p.y < 0.3).map(|p| p.z).sum::<f32>() / v.len() as f32
}

#[test]
fn a_clip_line_poses_the_object_on_its_own_meshes_in_the_step_only() {
    let lines = format!("{FIGURE}  clip walk\nobject still\n  shape model figure.gltf\n  at 3 0 0\n");
    let mut game = world_in("lines", &lines, &[]);
    let rest = drawn(&game, "hero");
    assert_eq!(rest, drawn(&game, "still"), "before the first step: the rest pose, shared meshes");
    let hero = game.find("hero").unwrap();
    assert_eq!(game.clip_value(hero, "walk", ClipValue::Weight), Ok(1.0));
    assert_eq!(game.clip_value(hero, "WAVE", ClipValue::Weight), Ok(0.0), "clips without a line weigh 0");
    steps(&mut game, 15); // a quarter of the stride: the left leg forward
    let posed = drawn(&game, "hero");
    assert_eq!(posed.len(), rest.len());
    assert!(posed != rest, "the walk moved the vertices");
    assert_eq!(drawn(&game, "still"), rest, "an object without clips keeps the file's meshes");
    let (s, h) = (game.scene(), game.scene().find("hero").unwrap());
    assert_ne!(s.objects[h].mesh, s.objects[s.find("still").unwrap()].mesh, "its own copy");
    assert!((game.clip_value(hero, "walk", ClipValue::Time).unwrap() - 0.25).abs() < 1e-4);
    assert!(left_foot_z(&game, "hero") > left_foot_z(&game, "still") + 0.001, "the left foot swung forward");
}

#[test]
fn same_steps_give_the_same_vertices_bit_for_bit() {
    let lines = format!("{FIGURE}  clip walk weight 0.7 speed 1.3\n  clip wave weight 0.6\n");
    let run = || {
        let mut game = world_in("same", &lines, &[]);
        steps(&mut game, 47);
        drawn(&game, "hero").iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u32>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn scripts_blend_weights_read_lengths_and_ride_bones() {
    let script = "function on_start()\n  set_clip(self, \"wave\", \"weight\", 1, 0.5, \"in-out\")\n  \
                  set_value(\"length\", get_clip(self, \"walk\", \"length\"))\n  \
                  set_value(\"clips\", len(clips(self)))\n  set_value(\"bones\", len(bones(self)))\n  \
                  local rod = find(\"rod\")\n  rod.at = bone(self, \"hand.R\")\n  attach(rod, self, \"hand.R\")\nend\n";
    let lines = format!("{FIGURE}  script hero.script\nobject rod\n  shape box\n  size 0.05 0.5 0.05\n  solid off\n");
    let mut game = world_in("script", &lines, &[("hero.script", script)]);
    steps(&mut game, 1);
    assert!(game.lines.errors.is_empty(), "{:?}", game.lines.errors);
    let value = |game: &Game, name: &str| game.values.iter().find(|(n, _)| n == name).map(|(_, v)| format!("{v:?}"));
    assert_eq!(value(&game, "length"), Some("Num(1.0)".into()));
    assert_eq!(value(&game, "clips"), Some("Num(3.0)".into()));
    assert_eq!(value(&game, "bones"), Some("Num(17.0)".into()));
    let (hero, rod) = (game.find("hero").unwrap(), game.find("rod").unwrap());
    let hand = |game: &Game| game.bone_at(hero, "hand.r").unwrap();
    let rod_at = |game: &Game| game.get(rod).unwrap().object.as_ref().unwrap().position;
    assert!((rod_at(&game) - hand(&game)).length() < 1e-4, "attached at the hand");
    steps(&mut game, 30);
    let wave = game.clip_value(hero, "wave", ClipValue::Weight).unwrap();
    assert_eq!(wave, 1.0, "the half-second blend is done");
    assert!(hand(&game).y > 1.5, "the hand is up: {:?}", hand(&game));
    assert!((rod_at(&game) - hand(&game)).length() < 1e-4, "the rod rode the hand up: {:?}", rod_at(&game));
}

#[test]
fn clip_mistakes_say_what_and_list_what_there_is() {
    let mut game = world_in("mistakes", &format!("{FIGURE}object crate\n  shape box\n"), &[]);
    let (hero, crate_) = (game.find("hero").unwrap(), game.find("crate").unwrap());
    let set =
        |game: &mut Game, id, clip: &str, which, v: f32, s: f32| game.set_clip(id, clip, which, v, s, Ease::Linear);
    use ClipValue::*;
    let e = set(&mut game, hero, "run", Weight, 1.0, 0.0).unwrap_err();
    assert!(e.contains("no clip 'run'") && e.contains("idle, walk, wave"), "{e}");
    assert!(set(&mut game, hero, "walk", Weight, 2.0, 0.0).unwrap_err().contains("0 to 1"));
    assert!(set(&mut game, hero, "walk", Time, 0.5, 1.0).unwrap_err().contains("at once"));
    assert!(set(&mut game, hero, "walk", Time, 9.0, 0.0).unwrap_err().contains("from 0 to 1"));
    assert!(set(&mut game, hero, "walk", Length, 1.0, 0.0).unwrap_err().contains("read-only"));
    assert!(set(&mut game, crate_, "walk", Weight, 1.0, 0.0).unwrap_err().contains("not a glTF model"));
    let e = game.attach_to(crate_, hero, Some("tail")).unwrap_err();
    assert!(e.contains("no bone 'tail'") && e.contains("hand.R"), "{e}");
}

#[test]
fn copies_play_their_own_clips_and_reuse_the_meshes_of_the_gone() {
    let lines = format!("object maker\n  spawner 0.1 1 walker\n{FIGURE}  template\n  clip walk\n")
        .replace("object hero", "object walker");
    let mut game = world_in("copies", &lines, &[]);
    steps(&mut game, 8); // the first copy comes at step 6 and poses
    let meshes = game.scene().meshes().len();
    for _ in 0..4 {
        let copy = game.things().find(|(_, t)| t.name.starts_with("walker #")).map(|(id, _)| id).unwrap();
        game.remove(copy);
        steps(&mut game, 8);
    }
    assert!(game.things().any(|(_, t)| t.name == "walker #5"), "a fifth copy came");
    assert_eq!(game.scene().meshes().len(), meshes, "every copy reused the meshes of the one before");
}

#[test]
fn attached_again_to_a_bone_of_the_same_parent_it_rides_the_bone() {
    // The rod hangs from the still hero (a parent line), then from its hand.
    let lines = format!("{FIGURE}object rod\n  parent hero\n  shape box\n  size 0.05 0.5 0.05\n  solid off\n");
    let mut game = world_in("reattach-bone", &lines, &[]);
    let (hero, rod) = (game.find("hero").unwrap(), game.find("rod").unwrap());
    let hand = |game: &Game| game.bone_at(hero, "hand.r").unwrap();
    let rod_at = |game: &Game| game.get(rod).unwrap().object.as_ref().unwrap().position;
    let h = hand(&game);
    use crate::control::command::{ObjectValue, Value};
    game.set_property(rod, ObjectValue::At, Value::numbers(&[h.x, h.y, h.z]), 0.0, Ease::Linear).unwrap();
    steps(&mut game, 2);
    assert!((rod_at(&game) - hand(&game)).length() < 1e-4, "at the hand, on the hero");
    game.attach_to(rod, hero, Some("hand.R")).unwrap();
    game.set_clip(hero, "wave", ClipValue::Weight, 1.0, 0.5, Ease::InOut).unwrap();
    steps(&mut game, 31);
    assert!(hand(&game).y > 1.5, "the hand is up: {:?}", hand(&game));
    assert!((rod_at(&game) - hand(&game)).length() < 1e-4, "rod {:?} hand {:?}", rod_at(&game), hand(&game));
}
