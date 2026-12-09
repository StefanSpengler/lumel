//! Tests for camera lines in scene files: round trips, defaults, every problem.

use super::*;
use crate::math::Vec3;

const CAMERAS: &str = "\
lumel scene 1
start 0 1.6 8 0 0
player walk
mouse 0.25 invert-y
blend 0.5
blend * room 0       # cut into the room
blend follow top 1.5

# behind the player
camera follow
  mode orbit
  target player
  distance 4
  height 1.6
  shoulder 0.5
  pitch -15 -70 70
  fov 70
  smooth 0.08
  collide 0.2
  ease-out 0.5
  hold 0.25
  fade-near 0.5
  priority 10
  collides-with default

camera room
  mode fixed
  at 4 3 -4
  look-at statue
  priority 1

camera top
  mode top-down
  pitch -60 -60 -60
  distance 14

camera eyes
  mode first-person
  fov 75.5

object statue
  shape box
  at 2 1 -6

object glass
  shape box
  at 0 1 0
  layer glass

object mat
  shape box
  solid off
  trigger camera room
";

#[test]
fn camera_lines_read_and_save_back_byte_for_byte() {
    let (scene_file, problems) = parse(CAMERAS);
    assert_eq!(problems, []);
    assert_eq!(scene_file.cameras.len(), 4);
    assert_eq!(scene_file.blends.len(), 3);
    let mouse = Mouse { sensitivity: 0.25, sensitivity_y: 0.25, invert_x: false, invert_y: true };
    assert_eq!(scene_file.mouse.as_ref().unwrap().value, mouse);
    let both = parse("lumel scene 1\nmouse 0.3 0.15 invert-x invert-y\n").0.mouse.unwrap().value;
    assert_eq!(both, Mouse { sensitivity: 0.3, sensitivity_y: 0.15, invert_x: true, invert_y: true });
    assert_eq!(both.text(), "mouse 0.3 0.15 invert-x invert-y");
    assert_eq!(both.with_sensitivity(0.6).sensitivity_y, 0.3, "a new sensitivity keeps up and down's share");
    for bad in ["mouse invert-x", "mouse 0.3 0.2 0.1", "mouse 0.3 invert-y invert-y", "mouse 0.3 flip", "mouse 0 0.2"] {
        assert!(!parse(&format!("lumel scene 1\n{bad}\n")).1.is_empty(), "{bad}");
    }
    let text = scene_file.to_text();
    let again = parse(&text).0;
    assert_eq!(again.camera_setup(), scene_file.camera_setup(), "load, save, load gives the same cameras");
    assert_eq!(again.to_text(), text, "and the same bytes");
    assert!(text.contains("  look-at statue\n") && text.contains("  pitch -15 -70 70\n"), "{text}");
    assert!(text.contains("blend * room 0  # cut into the room"), "{text}");
    assert!(text.contains("  collides-with default\n") && scene_file.find("glass").unwrap().has("layer"));
}

#[test]
fn the_fingerprint_sees_camera_lines_but_not_their_comments() {
    let dir = std::path::Path::new(".");
    let base = parse(CAMERAS).0.fingerprint(dir);
    let commented = parse(&CAMERAS.replace("  distance 4\n", "  distance 4  # far\n")).0;
    assert_eq!(commented.fingerprint(dir), base);
    let moved = parse(&CAMERAS.replace("  distance 4\n", "  distance 5\n")).0;
    assert_ne!(moved.fingerprint(dir), base);
}

#[test]
fn rigs_fill_every_default_and_blends_pick_the_most_specific_rule() {
    let setup = parse(CAMERAS).0.camera_setup().unwrap();
    let follow = &setup.rigs[0];
    assert_eq!((follow.mode, follow.target.as_deref(), follow.priority), (CameraMode::Orbit, None, 10));
    assert_eq!((follow.distance, follow.shoulder, follow.hold), (4.0, 0.5, 0.25));
    assert_eq!(follow.pitch, Some(-15f64.to_radians() as f32));
    let room = &setup.rigs[1];
    assert_eq!(
        (room.look.clone(), room.at, room.collide),
        (Look::Object("statue".into()), Vec3::new(4.0, 3.0, -4.0), 0.0)
    );
    let top = &setup.rigs[2];
    assert_eq!(top.pitch_limits[0], top.pitch_limits[1], "top-down: the player can't change the pitch");
    assert_eq!((top.distance, top.collide), (14.0, 0.2));
    let eyes = &setup.rigs[3];
    assert_eq!((eyes.distance, eyes.pitch_limits), (0.0, [-1.5, 1.5]));
    assert_eq!(setup.blend_seconds("follow", "room"), 0.0, "* room beats the default");
    assert_eq!(setup.blend_seconds("follow", "top"), 1.5, "both names beat one");
    assert_eq!(setup.blend_seconds("room", "follow"), 0.5, "the default");
    assert_eq!(setup.find("ROOM"), Some(1));
    assert!(parse("lumel scene 1\n").0.camera_setup().is_none(), "no camera lines: no cameras");
}

#[test]
fn every_camera_problem_names_its_line_kind_and_fix() {
    let head = "lumel scene 1\n";
    for (text, line, kind, error) in [
        ("camera\n", 2, "syntax", true),
        ("camera a b\n", 2, "syntax", true),
        ("camera a\n  distance 3\n", 2, "syntax", true),
        ("camera a\n  mode sideways\n", 3, "syntax", true),
        ("camera a\n  mode orbit\n  wobble 2\n", 4, "unknown_property", true),
        ("camera a\n  mode orbit\n  distance -1\n", 4, "out_of_range", true),
        ("camera a\n  mode orbit\n  pitch 10 -10\n", 4, "out_of_range", true),
        ("camera a\n  mode orbit\n  pitch 0 -90 90\n", 4, "out_of_range", true),
        ("camera a\n  mode orbit\n  fov 200\n", 4, "out_of_range", true),
        ("camera a\n  mode orbit\n  fov 60\n  fov 70\n", 5, "duplicate_property", true),
        ("camera a\n  mode fixed\n  at 0 1 0\n", 2, "syntax", true),
        ("camera a\n  mode fixed\n  at 0 0 0\n  look 0 0 -1\n  look-at x\n", 6, "duplicate_property", true),
        ("camera a\n  mode orbit\n  target ghost\n", 4, "missing_object", true),
        ("camera a\n  mode orbit\n  at 1 2 3\n", 4, "unused_camera_line", false),
        ("camera a\n  mode first-person\n  distance 3\n", 4, "unused_camera_line", false),
        ("camera a\n  mode orbit\ncamera A\n  mode orbit\n", 4, "duplicate_name", true),
        ("blend 2 3\n", 2, "syntax", true),
        ("blend 99\n", 2, "out_of_range", true),
        ("camera a\n  mode orbit\nblend a b 1\n", 4, "missing_camera", true),
        ("mouse 0\n", 2, "out_of_range", true),
        ("mouse 1\nmouse 2\n", 3, "duplicate_property", true),
        ("mouse 1 sideways\n", 2, "syntax", true),
        ("object a\n  shape box\ncamera b\n", 4, "syntax", true),
        ("object a\n  shape box\n  trigger camera nowhere\n", 4, "missing_camera", true),
        ("object a\n  shape box\n  see-through\n", 4, "old_line", true),
        ("camera a\n  mode orbit\n  recenter 1 0.3\n", 4, "old_line", true),
        (
            "camera a\n  mode orbit\n  collides-with glas\nobject g\n  shape box\n  layer glass\n",
            4,
            "unknown_layer",
            false,
        ),
        ("camera a\n  mode first-person\n  collides-with default\n", 4, "unused_camera_line", false),
    ] {
        let problems = parse(&format!("{head}{text}")).1;
        let p = problems.iter().find(|p| (p.kind, p.line) == (kind, line));
        let p = p.unwrap_or_else(|| panic!("{text:?}: {problems:?}"));
        assert_eq!(p.error, error, "{text:?}: {p:?}");
        assert!(!p.fix.is_empty(), "{text:?}");
    }
}

#[test]
fn offset_rotate_and_turn_with_read_save_back_and_fill_the_rig() {
    let text = "lumel scene 1\n\ncamera ride\n  mode fixed\n  target cart\n  turn-with on\n  offset 0.5 1.25 -2\n  \
                rotate 10 -5 12.5\n\ncamera eyes\n  mode first-person\n  rotate 0 0 -15\n\nobject cart\n  shape box\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    assert_eq!(scene_file.to_text(), text, "saved in the fixed order, byte for byte");
    let setup = scene_file.camera_setup().unwrap();
    let ride = &setup.rigs[0];
    assert_eq!((ride.shoulder, ride.height, ride.back, ride.turn_with, ride.rides), (0.5, 1.25, -2.0, true, true));
    assert_eq!(ride.look, Look::Ahead, "no look line: it looks where the cart faces");
    assert!((ride.rotate.z - 12.5f32.to_radians()).abs() < 1e-7);
    let old = parse("lumel scene 1\ncamera f\n  mode orbit\n  shoulder 0.5\n").0.camera_setup().unwrap();
    let new = parse("lumel scene 1\ncamera f\n  mode orbit\n  offset 0.5 1.6 0\n").0.camera_setup().unwrap();
    assert_eq!(old.rigs[0], new.rigs[0], "shoulder and height read as an offset");
    let head = "lumel scene 1\ncamera a\n";
    for (text, line, kind) in [
        ("  mode orbit\n  height 2\n  offset 0 1 0\n", 5, "duplicate_property"),
        ("  mode orbit\n  offset 0 1\n", 4, "syntax"),
        ("  mode orbit\n  offset 0 101 0\n", 4, "out_of_range"),
        ("  mode orbit\n  rotate 0 0 400\n", 4, "out_of_range"),
        ("  mode orbit\n  turn-with maybe\n", 4, "syntax"),
        ("  mode first-person\n  turn-with on\n", 4, "unused_camera_line"),
        ("  mode fixed\n  turn-with on\n", 2, "syntax"),
    ] {
        let problems = parse(&format!("{head}{text}")).1;
        let p = problems.iter().find(|p| (p.kind, p.line) == (kind, line));
        let p = p.unwrap_or_else(|| panic!("{text:?}: {problems:?}"));
        assert!(!p.fix.is_empty(), "{text:?}");
    }
}

#[test]
fn a_camera_named_by_a_trigger_is_not_an_object() {
    let text = "lumel scene 1\ncamera room\n  mode orbit\nobject mat\n  shape box\n  trigger camera ROOM\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    let trigger = &scene_file.objects[0].properties[1].value;
    assert_eq!(trigger.names(), None, "check must not look for an object called room");
    assert_eq!(trigger.keyword(), "trigger");
}
