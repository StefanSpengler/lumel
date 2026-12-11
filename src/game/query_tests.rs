//! Tags and the world's questions in the running world: inherited and
//! changed tags, every question kind, filters, ties by ID, turned, sized and
//! mesh objects, and answers that follow moves, spawns and destroys in the
//! same step.

use super::queries::{Ask, Filter, Found};
use super::*;
use crate::camera::Camera;
use crate::control::command::{ObjectValue, Value};

fn world(lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn ask(game: &mut Game, ask: Ask, filter: &Filter) -> Vec<Found> {
    game.ask(&ask, filter).unwrap().found
}

fn names(game: &Game, found: &[Found]) -> Vec<String> {
    found.iter().map(|f| game.get(f.id).unwrap().name.clone()).collect()
}

/// The names of what `a` finds.
fn hits(game: &mut Game, a: Ask, filter: &Filter) -> Vec<String> {
    let found = ask(game, a, filter);
    names(game, &found)
}

fn ray(from: Vec3, dir: Vec3) -> Ask {
    Ask::Ray { from, dir, max: 100.0 }
}

const ROW: &str =
    "object a\n  shape box\n  at 0 0 0\n  tag crate\nobject b\n  shape box\n  at 0 0 -5\n  tag crate red\n\
                   object c\n  shape ball\n  at 0 0 -10\n  tag red\n";

#[test]
fn a_ray_finds_the_nearest_and_every_object_in_order() {
    let mut game = world(ROW);
    let none = Filter::default();
    let hit = ask(&mut game, ray(v(0.0, 0.0, 10.0), v(0.0, 0.0, -2.0)), &none);
    assert_eq!(names(&game, &hit), ["a"]);
    assert_eq!(
        (hit[0].distance, hit[0].point, hit[0].normal, hit[0].inside),
        (9.5, v(0.0, 0.0, 0.5), v(0.0, 0.0, 1.0), false)
    );
    let all = ask(&mut game, Ask::RayAll { from: v(0.0, 0.0, 10.0), dir: v(0.0, 0.0, -1.0), max: 100.0 }, &none);
    assert_eq!(names(&game, &all), ["a", "b", "c"]);
    assert_eq!(all[2].distance, 19.0, "the ball is a ball of radius 1");
    // Starting inside: distance 0, normal against the ray.
    let inside = ask(&mut game, ray(v(0.0, 0.0, 0.2), v(0.0, 0.0, -1.0)), &none);
    assert_eq!((inside[0].distance, inside[0].normal, inside[0].inside), (0.0, v(0.0, 0.0, 1.0), true));
    assert!(ask(&mut game, ray(v(0.0, 5.0, 10.0), v(0.0, 0.0, -1.0)), &none).is_empty());
    assert!(game.ask(&ray(Vec3::ZERO, Vec3::ZERO), &none).unwrap_err().contains("vec(0, 0, 0)"));
}

#[test]
fn equal_hits_go_by_id() {
    let mut game = world("object z\n  shape box\nobject y\n  shape box\nobject x\n  shape box\n");
    let none = Filter::default();
    let hit = ask(&mut game, ray(v(0.0, 0.0, 10.0), v(0.0, 0.0, -1.0)), &none);
    assert_eq!(names(&game, &hit), ["z"]);
    let all = ask(&mut game, Ask::RayAll { from: v(0.0, 0.0, 10.0), dir: v(0.0, 0.0, -1.0), max: 100.0 }, &none);
    assert_eq!(names(&game, &all), ["z", "y", "x"]);
    let over = ask(&mut game, Ask::OverlapBall { center: Vec3::ZERO, radius: 0.1 }, &none);
    assert_eq!(names(&game, &over), ["z", "y", "x"]);
}

#[test]
fn turned_and_sized_objects_answer_as_placed() {
    // 4 m long along x, turned 90 degrees about y: now 4 m along z.
    let mut game = world("object long\n  shape box\n  size 4 1 1\n  turn 0 90 0\n  solid off\n");
    let none = Filter::default();
    let hit = ask(&mut game, ray(v(0.0, 0.0, 10.0), v(0.0, 0.0, -1.0)), &none);
    assert!((hit[0].distance - 8.0).abs() < 1e-5, "{hit:?}");
    let side = ask(&mut game, ray(v(10.0, 0.0, 0.0), v(-1.0, 0.0, 0.0)), &none);
    assert!((side[0].distance - 9.5).abs() < 1e-5, "{side:?}");
    // A stretched ball answers as its triangles, an even one as a ball.
    let mut game = world(
        "object egg\n  shape ball\n  size 1 3 1\n  solid off\nobject pea\n  shape ball\n  size 0.5\n  at 5 0 0\n",
    );
    let top = ask(&mut game, ray(v(0.0, 10.0, 0.0), v(0.0, -1.0, 0.0)), &none);
    assert!((top[0].distance - 7.0).abs() < 1e-3, "{top:?}");
    let pea = ask(&mut game, ray(v(5.0, 10.0, 0.0), v(0.0, -1.0, 0.0)), &none);
    assert_eq!(pea[0].distance, 9.5);
}

#[test]
fn a_turned_body_answers_where_its_turned_ends_are() {
    // A body keeps its turn apart from its object's: its ends at z = +-2 still count.
    let mut game = world("object plank\n  shape box\n  size 4 1 1\n  turn 0 90 0\n  body\n");
    let none = Filter::default();
    assert_eq!(hits(&mut game, ray(v(10.0, 0.0, 1.5), v(-1.0, 0.0, 0.0)), &none), ["plank"]);
    assert_eq!(hits(&mut game, Ask::OverlapBall { center: v(0.0, 0.0, 1.8), radius: 0.1 }, &none), ["plank"]);
    assert!(hits(&mut game, ray(v(1.8, 10.0, 0.0), v(0.0, -1.0, 0.0)), &none).is_empty());
}

#[test]
fn a_ring_answers_as_its_triangles() {
    let mut game = world("object ring\n  shape ring\n  turn 90 0 0\n");
    let none = Filter::default();
    assert!(ask(&mut game, ray(v(0.0, 0.0, 10.0), v(0.0, 0.0, -1.0)), &none).is_empty(), "through the hole");
    let tube = ask(&mut game, ray(v(1.0, 0.0, 10.0), v(0.0, 0.0, -1.0)), &none);
    let thick = crate::scene_file::RING_THICKNESS;
    assert!((tube[0].distance - (10.0 - thick)).abs() < 0.02, "{tube:?}");
    assert!(tube[0].normal.z > 0.9, "{tube:?}");
    // A script pays for every triangle tested, not one per mesh.
    let tested = game.ask(&ray(v(1.0, 0.0, 10.0), v(0.0, 0.0, -1.0)), &none).unwrap().tested;
    assert_eq!(
        tested,
        game.scene.meshes()[game.get(game.find("ring").unwrap()).unwrap().object.as_ref().unwrap().mesh.index()]
            .triangles
            .len()
    );
}

#[test]
fn balls_and_boxes_cast_overlap_and_the_nearest_is_found() {
    let mut game = world(ROW);
    let none = Filter::default();
    // 0.4 m above the top of box a: it grazes the top edge (and passes over b), touching at 9.2 m.
    let ball =
        ask(&mut game, Ask::Ball { from: v(0.0, 0.9, 10.0), radius: 0.5, dir: v(0.0, 0.0, -1.0), max: 100.0 }, &none);
    assert_eq!(names(&game, &ball), ["a"]);
    assert!((ball[0].distance - 9.2).abs() < 1e-4, "{ball:?}");
    assert!((ball[0].point - v(0.0, 0.5, 0.5)).length() < 1e-4, "{ball:?}");
    let higher = Ask::Ball { from: v(0.0, 1.2, 10.0), radius: 0.5, dir: v(0.0, 0.0, -1.0), max: 100.0 };
    assert_eq!(hits(&mut game, higher, &none), ["c"], "over both boxes, onto the ball of radius 1");
    let boxed = ask(
        &mut game,
        Ask::Box { from: v(3.0, 0.0, -5.0), half: v(0.5, 0.5, 0.5), dir: v(-1.0, 0.0, 0.0), max: 10.0 },
        &none,
    );
    assert_eq!(names(&game, &boxed), ["b"]);
    assert_eq!((boxed[0].distance, boxed[0].normal), (2.0, v(1.0, 0.0, 0.0)));
    let near = ask(&mut game, Ask::OverlapBox { center: v(0.0, 0.0, -2.5), half: v(1.0, 1.0, 2.0) }, &none);
    assert_eq!(names(&game, &near), ["a", "b"]);
    let nearest = ask(&mut game, Ask::Nearest { point: v(0.0, 3.0, -9.0), max: 10.0 }, &none);
    assert_eq!(names(&game, &nearest), ["c"]);
    assert!(ask(&mut game, Ask::Nearest { point: v(0.0, 30.0, 0.0), max: 10.0 }, &none).is_empty());
}

#[test]
fn filters_pick_by_tag_solidness_and_ignore() {
    let mut game = world(ROW);
    let all = Ask::RayAll { from: v(0.0, 0.0, 10.0), dir: v(0.0, 0.0, -1.0), max: 100.0 };
    let only = |tags: &[&str], without: &[&str]| Filter {
        tags: tags.iter().map(|s| s.to_string()).collect(),
        without: without.iter().map(|s| s.to_string()).collect(),
        ..Filter::default()
    };
    assert_eq!(hits(&mut game, all, &only(&["red"], &[])), ["b", "c"]);
    assert_eq!(hits(&mut game, all, &only(&["crate"], &["red"])), ["a"]);
    assert!(ask(&mut game, all, &only(&["nobody"], &[])).is_empty(), "a tag no one has keeps nothing");
    let a = game.find("a").unwrap();
    assert_eq!(hits(&mut game, all, &Filter { ignore: vec![a], ..Filter::default() }), ["b", "c"]);
    game.set_property(a, ObjectValue::Solid, Value::Switch(false), 0.0, Ease::Linear).unwrap();
    assert_eq!(hits(&mut game, all, &Filter { solid: Some(true), ..Filter::default() }), ["b", "c"]);
    assert_eq!(hits(&mut game, all, &Filter { solid: Some(false), ..Filter::default() }), ["a"]);
}

#[test]
fn copies_inherit_tags_and_changed_tags_show_at_once() {
    let mut game = world(&format!("{ROW}object rock\n  shape box\n  template\n  tag crate heavy\n"));
    let rock = game.find("rock").unwrap();
    assert_eq!(game.tagged("heavy"), [], "a template is not in the world");
    let copy = game.spawn_copy(rock, Some(v(0.0, 0.0, 5.0)), None).unwrap();
    assert_eq!(game.tagged("heavy"), [copy]);
    assert_eq!(game.tags_of(copy).unwrap(), ["crate", "heavy"]);
    let crates = |game: &mut Game| {
        let all = Ask::RayAll { from: v(0.0, 0.0, 10.0), dir: v(0.0, 0.0, -1.0), max: 100.0 };
        let found = ask(game, all, &Filter { tags: vec!["crate".into()], ..Filter::default() });
        names(game, &found)
    };
    assert_eq!(crates(&mut game), ["rock #1", "a", "b"]);
    game.tag(game.find("b").unwrap(), "crate", false).unwrap();
    assert_eq!(crates(&mut game), ["rock #1", "a"]);
    assert_eq!(game.tagged("CRATE").len(), 2, "any case");
    game.set_property(copy, ObjectValue::Tags, Value::Name("none".into()), 0.0, Ease::Linear).unwrap();
    assert_eq!(crates(&mut game), ["a"]);
    assert_eq!(game.property(copy, ObjectValue::Tags).unwrap(), Value::Name("none".into()));
    let a = game.find("a").unwrap();
    game.set_property(a, ObjectValue::Tags, Value::Name("Zed alpha".into()), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.property(a, ObjectValue::Tags).unwrap(), Value::Name("alpha zed".into()));
    let many: Vec<String> = (0..MAX_TAGS).map(|i| format!("t{i}")).collect();
    let e = game.set_property(a, ObjectValue::Tags, Value::Name(many.join(" ")), 0.0, Ease::Linear).unwrap_err();
    assert!(e.contains("at most 256 tag names"), "{e}");
}

#[test]
fn a_spawners_copies_get_the_templates_tags_and_a_freed_slot_none() {
    let mut game = world(
        "object bat\n  shape box\n  template\n  tag enemy flying\nobject cave\n  spawner 0.05 2 bat\n  at 0 0 -3\n",
    );
    let mut player = crate::control::Player::new(Camera::new(v(0.0, 1.0, 50.0)), 0.0, false);
    for _ in 0..6 {
        game.step(&mut player);
    }
    let bats = game.tagged("flying");
    assert_eq!(bats.len(), 2, "two copies, both tagged");
    assert_eq!(game.tags_of(bats[0]).unwrap(), ["enemy", "flying"]);
    // A plain object put into a freed slot carries nothing of the old one.
    game.destroy(bats[0]);
    game.step(&mut player);
    let fresh = game.spawn(game.get(game.find("cave").unwrap()).unwrap().clone());
    assert_eq!(fresh.index, bats[0].index);
    assert_eq!(game.tags_of(fresh).unwrap(), Vec::<String>::new());
    assert!(!game.tagged("enemy").contains(&fresh));
}

#[test]
fn answers_follow_moves_spawns_and_destroys_in_the_same_step() {
    let mut game = world(ROW);
    let mut player = crate::control::Player::new(Camera::new(v(0.0, 1.0, 50.0)), 0.0, false);
    let none = Filter::default();
    let down = ray(v(20.0, 10.0, 0.0), v(0.0, -1.0, 0.0));
    assert!(ask(&mut game, down, &none).is_empty());
    let a = game.find("a").unwrap();
    game.set_property(a, ObjectValue::At, Value::numbers(&[20.0, 0.0, 0.0]), 0.0, Ease::Linear).unwrap();
    assert_eq!(hits(&mut game, down, &none), ["a"], "moved after the index was made");
    // Destroyed: gone from answers at once, and after the step's removals.
    game.destroy(a);
    assert!(ask(&mut game, down, &none).is_empty());
    assert!(game.tagged("crate").iter().all(|&id| id != a));
    game.step(&mut player);
    assert!(ask(&mut game, down, &none).is_empty());
    // A copy into the freed slot is found where it is, not where the old one was.
    let c = game.find("c").unwrap();
    let copy = game.spawn_copy(c, Some(v(-20.0, 0.0, 0.0)), None).unwrap();
    assert_eq!(copy.index, a.index, "the freed slot is reused");
    assert!(ask(&mut game, down, &none).is_empty());
    let there = ask(&mut game, ray(v(-20.0, 10.0, 0.0), v(0.0, -1.0, 0.0)), &none);
    assert_eq!(there.first().map(|f| f.id), Some(copy));
}

#[test]
fn many_moves_rebuild_the_index_and_still_answer_right() {
    let mut lines = String::new();
    for i in 0..300 {
        lines += &format!("object o{i}\n  shape box\n  at {} 0 0\n", i * 2);
    }
    let mut game = world(&lines);
    let none = Filter::default();
    let up = |x: f32| ray(v(x, -10.0, 0.0), v(0.0, 1.0, 0.0));
    assert_eq!(hits(&mut game, up(100.0), &none), ["o50"]);
    for i in 0..200 {
        let id = game.find(&format!("o{i}")).unwrap();
        let to = Value::numbers(&[i as f32 * 2.0 + 1.0, 0.0, 0.0]);
        game.set_property(id, ObjectValue::At, to, 0.0, Ease::Linear).unwrap();
        if i % 50 == 0 {
            assert_eq!(hits(&mut game, up(i as f32 * 2.0 + 1.0), &none), [format!("o{i}")]);
        }
    }
    assert_eq!(hits(&mut game, up(101.0), &none), ["o50"]);
    assert_eq!(hits(&mut game, up(500.0), &none), ["o250"]);
}

#[test]
fn detailed_grid_rays_keep_edge_hits_and_script_charge() {
    let mut game = world("object ground\n  shape grid 64 128\n  solid off\n  at 0 3 0\n");
    for x in [-64.0, -0.5, 0.0, 0.125, 64.0] {
        let hit = game.ask(&ray(v(x, 10.0, x), -Vec3::UP), &Filter::default()).unwrap();
        assert_eq!(hit.found[0].point, v(x, 3.0, x));
        assert_eq!(hit.tested, 32768);
    }
}

#[test]
fn accelerated_mesh_casts_and_proximity_keep_hits_and_misses() {
    let mut game = world("object ground\n  shape grid 64 128\n  solid off\n  at 0 3 0\n");
    let from = v(1.25, 8.0, -4.25);
    for dir in [-Vec3::UP, Vec3::UP] {
        for ask in
            [Ask::Ball { from, dir, radius: 0.5, max: 10.0 }, Ask::Box { from, dir, half: Vec3::splat(0.5), max: 10.0 }]
        {
            let hits = game.ask(&ask, &Filter::default()).unwrap().found;
            assert_eq!(hits.len(), usize::from(dir.y < 0.0));
            if let Some(hit) = hits.first() {
                assert!((hit.distance - 4.5).abs() < 0.001);
            }
        }
    }
    for center in [from, v(1.25, 3.2, -4.25)] {
        for ask in [
            Ask::OverlapBall { center, radius: 0.5 },
            Ask::OverlapBox { center, half: Vec3::splat(0.5) },
            Ask::Nearest { point: center, max: 0.5 },
        ] {
            assert_eq!(game.ask(&ask, &Filter::default()).unwrap().found.len(), usize::from(center.y < 4.0));
        }
    }
}

#[test]
fn moving_tree_overrides_drop_stale_hits() {
    let mut text = String::new();
    for i in 0..1200 {
        text.push_str(&format!("object b{i}\n  shape box\n  at {i} 0 0\n"));
    }
    let mut g = world(&text);
    let at = |x| Ask::OverlapBall { center: v(x, 0.0, 0.0), radius: 0.1 };
    let f = Filter::default();
    g.ask(&at(0.0), &f).unwrap();
    let shift = |g: &mut Game, i: usize, x| {
        let id = g.find(&format!("b{i}")).unwrap();
        g.set_property(id, ObjectValue::At, Value::numbers(&[x, 0.0, 0.0]), 0.0, Ease::Linear).unwrap();
    };
    for i in 0..260 {
        shift(&mut g, i, -1000.0 - i as f32);
    }
    assert_eq!(g.ask(&at(-1000.0), &f).unwrap().found.len(), 1);
    shift(&mut g, 0, -2000.0);
    assert!(g.ask(&at(-1000.0), &f).unwrap().found.is_empty());
    assert_eq!(g.ask(&at(-2000.0), &f).unwrap().found.len(), 1);
    let id = g.find("b0").unwrap();
    assert!(g.remove(id));
    assert!(g.ask(&at(-2000.0), &f).unwrap().found.is_empty());
}
