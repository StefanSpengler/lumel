//! The walk map in the running world: built from the scene's solids
//! (walkers and bodies left out), routes round walls, tag costs and
//! avoids from the scene and from the question, blockers followed at the
//! end of the step that moved them, and the debug drawing.

use super::props::{ObjectValue, Value};
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

/// A 30 m floor with a wall across x = 0 (a gap at z 4..6), a door that
/// can close the gap, a lava strip on the west and the lines given.
fn world(head: &str, more: &str) -> Game {
    let text = format!(
        "lumel scene 1\nstart 0 1 50 0 0\n{head}\
         object floor\n  shape box\n  at 0 -0.5 0\n  size 30 1 30\n\
         object wall a\n  shape box\n  at 0 1.5 -5.5\n  size 0.4 3 19\n\
         object wall b\n  shape box\n  at 0 1.5 10.5\n  size 0.4 3 9\n\
         object door\n  shape box\n  at 3 1.5 5\n  size 0.4 3 2\n  tag blocker\n\
         object lava\n  shape box\n  at -8 -0.05 0\n  size 2 0.1 30\n  tag lava\n{more}"
    );
    let (scene_file, problems) = crate::scene_file::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

const FROM: Vec3 = Vec3::new(-12.0, 0.0, -10.0);
const TO: Vec3 = Vec3::new(10.0, 0.0, -10.0);

fn through_gap(points: &[Vec3]) -> bool {
    points.iter().any(|p| p.x.abs() < 1.0 && p.z > 4.0 && p.z < 6.0)
}

#[test]
fn routes_go_through_the_gap_and_scenes_without_a_map_say_so() {
    let mut game = world("walkmap\n", "");
    let route = game.route(FROM, TO, &[]).unwrap();
    assert!(route.reached && through_gap(&route.points), "{:?}", route.points);
    assert!(game.reachable(FROM, TO).unwrap());
    let p = game.closest_walkable(Vec3::new(0.1, 0.5, -3.0)).unwrap().unwrap();
    assert!(p.x.abs() > 0.2 + 0.35 - 0.01 && p.y == 0.0, "off the wall by the radius: {p:?}");
    let (settings, cells) = game.walkmap_info().unwrap();
    assert!(settings.cell == 0.25 && cells > 10_000, "{cells}");
    let mut plain = world("", "");
    assert!(plain.route(FROM, TO, &[]).unwrap_err().contains("no walk map"));
    assert!(plain.walkmap_info().is_none());
}

#[test]
fn avoided_and_dear_tags_from_the_scene_and_the_question() {
    let mut game = world("walkmap avoid lava\n", "");
    let route = game.route(FROM, Vec3::new(-5.0, 0.0, -10.0), &[]).unwrap();
    assert!(route.points.iter().all(|p| p.x < -9.0 - 0.1 || p.x > -7.0 + 0.1), "never on lava: {:?}", route.points);
    assert!(!route.reached, "the lava strip runs the whole floor: no way across");
    let mut game = world("walkmap cost lava 4\n", "");
    let route = game.route(FROM, Vec3::new(-5.0, 0.0, -10.0), &[]).unwrap();
    assert!(route.reached, "across, paying for it");
    let route = game.route(FROM, Vec3::new(-5.0, 0.0, -10.0), &["lava".into()]).unwrap();
    assert!(!route.reached, "the question's own avoid");
    // Regions don't know a question's avoid, so this search can't be skipped: it is capped lower.
    assert!(route.looked <= crate::nav::MAX_NODES / 4, "no hitch: {} cells", route.looked);
}

#[test]
fn a_moved_blocker_is_routed_round_from_the_next_step_and_walkers_and_bodies_are_not_in_the_map() {
    let walker = "object npc\n  shape box\n  size 0.7 1.8 0.7\n  at 0 0.9 5\n  walker\n";
    let crate_ = "object crate\n  shape box\n  at -0.1 0.5 4.6\n  size 0.5 1 0.5\n  body\n";
    let mut game = world("walkmap\n", &format!("{walker}{crate_}"));
    let route = game.route(FROM, TO, &[]).unwrap();
    assert!(route.reached && through_gap(&route.points), "a walker and a body in the gap block nothing");
    // Close the gap with the door: from the next step on, no way through.
    let door = game.find("door").unwrap();
    game.set_property(door, ObjectValue::At, Value::numbers(&[0.0, 1.5, 5.0]), 0.0, Ease::Linear).unwrap();
    assert!(game.reachable(FROM, TO).unwrap(), "between steps the map is as it was");
    let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
    assert!(!game.reachable(FROM, TO).unwrap(), "closed");
    let route = game.route(FROM, TO, &[]).unwrap();
    assert!(!route.reached && route.points.last().unwrap().x < 0.0, "ends on its own side: {:?}", route.points);
    game.set_property(door, ObjectValue::At, Value::numbers(&[3.0, 1.5, 5.0]), 0.0, Ease::Linear).unwrap();
    advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
    assert!(game.reachable(FROM, TO).unwrap(), "open again where it was");
    let fresh = world("walkmap\n", &format!("{walker}{crate_}")).walkmap_info().unwrap().1;
    assert_eq!(game.walkmap_info().unwrap().1, fresh, "the same cells as a map built afresh");
}

#[test]
fn scripts_ask_route_reachable_closest_walkable_and_player_at() {
    let dir = std::env::temp_dir().join("lumel-walkmap-script-test");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_start()\n\
                  local way = route(vec(-12, 0, -10), vec(10, 0, -10), {avoid = [\"nothing\"]})\n\
                  set_value(\"points\", len(way))\n\
                  set_value(\"end_x\", way[len(way)].x)\n\
                  set_value(\"ok\", reachable(vec(-12, 0, -10), vec(10, 0, -10)))\n\
                  set_value(\"x\", closest_walkable(vec(0.1, 0.5, -3)).x)\n\
                  set_value(\"off\", len(route(vec(500, 0, 0), vec(0, 0, 0))))\n\
                  set_value(\"pz\", player_at().z + player_at().y)\n\
                  end\n";
    std::fs::write(dir.join("ask.script"), script).unwrap();
    let text = "lumel scene 1\nstart 0 1 50 0 0\nwalkmap\nscript ask.script\n\
                object floor\n  shape box\n  at 0 -0.5 0\n  size 30 1 30\n\
                object wall\n  shape box\n  at 0 1.5 -5\n  size 0.4 3 20\n";
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    let events = advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
    assert!(events.iter().all(|e| !e.to_string().contains("error")), "{events:?}");
    let num = |name: &str| match game.value(name) {
        Some(crate::script::Value::Num(n)) => *n,
        other => panic!("{name}: {other:?}"),
    };
    assert!(num("points") >= 3.0 && (num("end_x") - 10.0).abs() < 0.2, "round the wall's end");
    assert!(matches!(game.value("ok"), Some(crate::script::Value::Bool(true))));
    assert!(num("x") > 0.5, "{}", num("x"));
    assert_eq!(num("off"), 0.0, "off the map: no points");
    assert_eq!(num("pz"), 51.0, "the flying player's eyes, at 0 1 50");
    let check = crate::script::check(script, &crate::script::host::SCHEMA);
    assert!(check.iter().all(|p| !p.error), "{check:?}");
}

#[test]
fn the_debug_drawing_adds_the_cells_and_the_route() {
    let mut game = world("walkmap cost lava 3\n", "");
    let before = game.scene().objects.len();
    let route = game.show_walkmap(Some((FROM, TO))).unwrap().unwrap();
    assert!(route.reached);
    let added: Vec<_> = game.scene().objects[before..].iter().map(|o| o.material.color).collect();
    assert_eq!(added.len(), 3, "plain cells, dear cells, the route");
    // The drawn scene is made again when something changes: the drawing stays in it.
    let door = game.find("door").unwrap();
    game.destroy(door);
    let mut p = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
    let shown = game.scene().objects.iter().filter(|o| &*o.name == "walkmap").count();
    assert_eq!(shown, 3, "still drawn after the scene was made again");
}
