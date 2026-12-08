//! The physics lines: `gravity` and `push` above the objects, `body`,
//! `mass`, `bounce` and `friction` inside them: reading, writing back the
//! same bytes, every range, and the checks for lines that do nothing.

use super::*;

const PHYSICS: &str = "\
lumel scene 1
player walk
gravity 0 -3.5 0.25  # a light, slanted pull
push 400

object floor
  shape box
  size 20 1 20
  friction 0.9

object crate
  shape box
  at 0 2 0
  turn 0 30 0
  body
  mass 12.5
  bounce 0.25
  friction 0.4
";

#[test]
fn physics_lines_read_and_write_back_the_same_bytes() {
    let (scene_file, problems) = parse(PHYSICS);
    assert_eq!(problems, []);
    assert_eq!((scene_file.gravity(), scene_file.push()), (Vec3::new(0.0, -3.5, 0.25), 400.0));
    let crate_ = scene_file.find("crate").unwrap();
    let values: Vec<&Property> = crate_.properties.iter().map(|p| &p.value).collect();
    assert!(values.contains(&&Property::Body) && values.contains(&&Property::Mass(12.5)));
    assert!(values.contains(&&Property::Bounce(0.25)) && values.contains(&&Property::Friction(0.4)));
    assert_eq!(scene_file.to_text(), PHYSICS);
    let (default, _) = parse("lumel scene 1\n");
    assert_eq!((default.gravity(), default.push()), (crate::physics::DEFAULT_GRAVITY, crate::physics::DEFAULT_PUSH));
}

#[test]
fn every_physics_value_is_checked_with_its_line_and_a_fix() {
    let head = "lumel scene 1\n";
    let object = |line: &str| format!("{head}object a\n  shape box\n  {line}\n");
    for (text, line, kind, wanted) in [
        (format!("{head}gravity 0 -9.81\n"), 2, "syntax", "this gravity line doesn't read"),
        (format!("{head}gravity 0 -2000 0\n"), 2, "out_of_range", "gravity is -2000"),
        (format!("{head}gravity 0 -1 0\ngravity 0 -2 0\n"), 3, "duplicate_property", "gravity is set twice"),
        (format!("{head}push -1\n"), 2, "out_of_range", "push is -1"),
        (format!("{head}push 1 2\n"), 2, "syntax", "this push line doesn't read"),
        (format!("{head}object a\n  shape box\npush 10\n"), 4, "syntax", "push must come before"),
        (object("body 3"), 4, "syntax", "this body line doesn't read"),
        (object("mass 0"), 4, "out_of_range", "mass is 0"),
        (object("mass 2000000"), 4, "out_of_range", "mass is 2000000"),
        (object("bounce 1.5"), 4, "out_of_range", "bounce is 1.5"),
        (object("friction -0.1"), 4, "out_of_range", "friction is -0.1"),
        (object("friction"), 4, "syntax", "this friction line doesn't read"),
        (format!("{head}object a\n  shape box\n  mover 0 1 0 2\n  body\n"), 5, "duplicate_property", "mover and body"),
    ] {
        let (_, problems) = parse(&text);
        let found = problems.iter().find(|p| p.kind == kind && p.what.contains(wanted));
        let p = found.unwrap_or_else(|| panic!("{text:?}: wanted {kind} '{wanted}', got {problems:?}"));
        assert_eq!((p.line, p.error), (line, true), "{text:?}: {p:?}");
        assert!(!p.fix.is_empty(), "{p}");
    }
}

#[test]
fn physics_lines_that_do_nothing_are_warned_about() {
    let text = "lumel scene 1\nobject ghost\n  body\nobject rock\n  shape box\n  mass 3\nobject ring\n  shape ring\n  friction 0.2\n";
    let (_, problems) = parse(text);
    let found: Vec<(usize, &str, bool)> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(found, [(3, "does_nothing", false), (6, "does_nothing", false), (9, "does_nothing", false)]);
    assert!(problems[0].what.contains("no shape") && problems[1].what.contains("not a body"), "{problems:?}");
}

#[test]
fn scenes_without_physics_lines_keep_their_fingerprint() {
    // The text written for a scene without gravity or push has no new lines.
    let (scene_file, _) = parse("lumel scene 1\nplayer walk\nobject a\n  shape box\n");
    assert_eq!(scene_file.to_text(), "lumel scene 1\nplayer walk\n\nobject a\n  shape box\n");
}
