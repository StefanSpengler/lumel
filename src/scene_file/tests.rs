//! Tests for scene files: round trips, exact numbers, every problem kind, building.

use super::write::{degrees, number};
use super::*;
use crate::math::Vec3;
use crate::mesh::Mesh;
use std::path::Path;

/// The example from the design, with every part keyword.
const EXAMPLE: &str = "\
# comments start with #
lumel scene 1
start 0 3.2 9.5 0 -13          # camera X Y Z, yaw and pitch in degrees

object floor
  checker 0.5 0.48 0.45 0.11 0.12 0.14 2
  shape grid 120 48
  roughness 0.7
  shadow off

object coin 1
  spin 0 2 0
  shape ring
  at 2 1 0
  size 0.5
  color 0.95 0.58 0.1
  metallic 1
  roughness 0.3
  collectible

object door
  shape box
  at 0 1.5 -6
  size 2 3 0.3
  mover 0 4.5 -6 2 waiting      # slides to (0,4.5,-6) over 2 s when started

object button
  shape box
  at 3 0.1 -4
  size 1 0.2 1
  trigger start door            # the object's name always comes last on a line
  trigger remove Coin 1

object lava
  shape box
  at -4 0.05 0
  size 3 0.1 3
  color 1 0.2 0
  opacity 0.75
  shadow-opacity 0.5
  order -2
  kill

object coin template
  shape ring 0.2 16 8
  template                      # not in the world; spawners copy it

object coin spawner
  at 0 1 4
  spawner 3 5 coin template     # every 3 s a copy, at most 5 alive; template name last
";

fn problems_of(text: &str) -> Vec<Problem> {
    parse(text).1
}

#[test]
fn the_example_reads_without_problems_and_keeps_every_part() {
    let (scene_file, problems) = parse(EXAMPLE);
    assert_eq!(problems, []);
    assert_eq!(scene_file.objects.len(), 7);
    let button = scene_file.find("BUTTON").unwrap();
    let triggers: Vec<_> = button.properties.iter().filter_map(|p| p.value.names()).collect();
    assert_eq!(triggers, ["door", "Coin 1"], "names keep their spaces and case");
    let door = scene_file.find("door").unwrap();
    assert_eq!(door.get(|p| if let Property::Mover { waiting, .. } = p { Some(*waiting) } else { None }), Some(true));
    assert!(scene_file.find("coin 1").unwrap().has("collectible") && scene_file.find("lava").unwrap().has("kill"));
    assert!(scene_file.find("coin template").unwrap().has("template"));
    let spawner = scene_file.find("coin spawner").unwrap();
    let wanted = Property::Spawner { seconds: 3.0, max: 5, template: "coin template".into() };
    assert_eq!(spawner.properties[1].value, wanted);
}

#[test]
fn saving_sorts_lines_keeps_comments_and_reads_back_to_the_same_bytes() {
    let (scene_file, _) = parse(EXAMPLE);
    let saved = scene_file.to_text();
    assert!(saved.starts_with("# comments start with #\nlumel scene 1\nstart 0 3.2 9.5 0 -13  # camera X Y Z"));
    assert!(saved.contains("object coin 1\n  shape ring\n  at 2 1 0\n  size 0.5\n"), "{saved}");
    assert!(saved.contains("  spin 0 2 0\n  collectible\n"), "parts after the look, in the fixed order: {saved}");
    assert!(saved.contains("  shape ring 0.2 16 8\n"), "{saved}");
    assert!(saved.contains("trigger start door  # the object's name always comes last on a line\n"));
    let (again, problems) = parse(&saved);
    assert_eq!(problems, []);
    assert_eq!(again.to_text(), saved, "load then save gives the same bytes");
    let mut messy = String::from("\u{feff}");
    messy += &saved.replace("\n  ", "\n\t\t").replace('\n', "\r\n");
    assert_eq!(parse(&messy).0.to_text(), saved, "tabs, CRLF and a byte-order mark make no difference");
}

#[test]
fn a_name_may_hold_a_hash_and_a_number_like_a_spawned_copy() {
    let text = "lumel scene 1\n\nobject coin #2  # the second\n  shape box\n  trigger remove coin #2\n";
    let (scene_file, problems) = parse(text);
    assert_eq!((problems, scene_file.objects[0].name.as_str()), (vec![], "coin #2"));
    assert_eq!(scene_file.to_text(), text);
}

#[test]
fn the_fingerprint_is_fnv1a_of_the_saved_text_without_comments() {
    // The published FNV-1a test values.
    assert_eq!(super::write::fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(super::write::fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(super::write::fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    let print = |text: &str| parse(text).0.fingerprint(Path::new("."));
    let text = "lumel scene 1\n\nobject box\n  shape box\n  at 0 1 0\n";
    assert_eq!(parse(text).0.to_text(), text, "already in the fixed order");
    assert_eq!(super::write::fnv1a(text.as_bytes()), print(text));
    assert_eq!(print(text), PINNED, "pinned: recordings made before must keep matching");
    let messy = "# a box\nlumel scene 1\r\n\nobject box   # mine\n\tat 0 1.0 0\n  shape  box\n# end\n";
    assert_eq!(print(messy), PINNED, "comments, spacing and line order don't count");
    let moved = "lumel scene 1\nobject box\n  shape box\n  at 0 1.5 0\n";
    assert_ne!(print(moved), PINNED);
}

#[test]
fn the_fingerprint_counts_the_models_a_scene_uses() {
    let dir = std::env::temp_dir().join(format!("lumel-print-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    std::fs::write(dir.join("tri.obj"), obj).unwrap();
    let scene_file = parse("lumel scene 1\nobject tri\n  shape model tri.obj\n").0;
    let before = scene_file.fingerprint(&dir);
    assert_eq!(before, scene_file.fingerprint(&dir), "the same files, the same fingerprint");
    std::fs::write(dir.join("tri.obj"), obj.replace("v 0 1 0", "v 0 2 0")).unwrap();
    let after = scene_file.fingerprint(&dir);
    std::fs::remove_file(dir.join("tri.obj")).unwrap();
    let missing = scene_file.fingerprint(&dir);
    let _ = std::fs::remove_dir(&dir);
    assert_ne!(before, after, "a changed model changes the scene");
    assert!(missing != before && missing != after, "so does a missing one");
}

#[test]
fn a_model_used_by_many_objects_is_hashed_once() {
    let dir = std::env::temp_dir().join(format!("lumel-print-once-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    std::fs::write(dir.join("tri.obj"), obj).unwrap();
    let objects: String = (0..3).map(|i| format!("object tri {i}\n  shape model tri.obj\n")).collect();
    let scene_file = parse(&format!("lumel scene 1\n{objects}")).0;
    let print = scene_file.fingerprint(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    // The text, then the model's path and bytes once.
    let text = super::write::fnv1a(scene_file.to_text().as_bytes());
    let once = super::write::fnv1a_more(super::write::fnv1a_more(text, b"\nmodel tri.obj\n"), obj.as_bytes());
    assert_eq!(print, once);
}

/// The fingerprint of the box scene in the test above (its fnv1a is checked there too).
const PINNED: u64 = 0xca5b_dc33_737a_b775;

#[test]
fn comments_stay_with_their_line_and_at_the_end() {
    let text = "lumel scene 1\n# about the box\n\nobject box\n  # why so big\n  size 3\n  shape box\n# the end\n";
    let saved = parse(text).0.to_text();
    let wanted = "lumel scene 1\n\n# about the box\nobject box\n  shape box\n  # why so big\n  size 3\n\n# the end\n";
    assert_eq!(saved, wanted);
    assert_eq!(parse(&saved).0.to_text(), saved);
}

/// Awkward `f32` values: results of sin and cos, tiny, huge, and negative zero.
fn awkward() -> Vec<f32> {
    let mut values: Vec<f32> =
        (0..400).flat_map(|i| [(i as f32 * 0.37).sin(), (i as f32 * 1.3).cos() * 11.0]).collect();
    values.extend([0.0, -0.0, 1e-30, -3.4e38, 0.1, 1.0 / 3.0, f32::MIN_POSITIVE, 16_777_217.0]);
    values
}

#[test]
fn numbers_are_written_short_and_read_back_to_the_same_bits() {
    for v in awkward() {
        let text = number(v);
        assert_eq!(text.parse::<f32>().unwrap().to_bits(), v.to_bits(), "{v} -> {text}");
    }
    assert_eq!([number(0.85), number(2.0), number(-0.0)], ["0.85", "2", "-0"]);
}

#[test]
fn turns_written_in_degrees_read_back_to_the_same_radians() {
    let angles = awkward().into_iter().filter(|v| v.abs() < 1000.0); // a turn is at most a million degrees
    for v in angles.chain((0..360).map(|i| -(i as f32 / 360.0 * std::f32::consts::TAU))) {
        let scene_text = format!("lumel scene 1\nobject a\n  turn {} 0 0\n  shape box\n", degrees(v));
        let (read, problems) = parse(&scene_text);
        assert_eq!(problems, [], "{v}");
        let turn = read.objects[0].get(|p| if let Property::Turn(t) = p { Some(t.x) } else { None }).unwrap();
        assert_eq!(turn.to_bits(), v.to_bits(), "{v} -> {}", degrees(v));
    }
    assert_eq!(degrees(-36f32.to_radians()), "-36");
}

#[test]
fn every_problem_names_its_line_kind_and_fix() {
    let head = "lumel scene 1\n";
    for (text, line, kind, wanted) in [
        ("object a\n  shape box\n", 1, "syntax", "starts with the line 'lumel scene 1'"),
        ("", 1, "syntax", "the file is empty"),
        ("lumel scene 2\n", 1, "version", "version 2 scene"),
        ("lumel scene x\n", 1, "version", "'x' is not a scene version"),
        ("lumel scene\n", 1, "version", "one version number"),
        (&*format!("{head}object a\n  shape box\n  at 1 2\n"), 4, "syntax", "this at line doesn't read"),
        (&*format!("{head}object a\n  shape box\n  at 1 two 3\n"), 4, "syntax", "'two' is not a number"),
        (&*format!("{head}object a\n  shape box\n  at 1 1e40 3\n"), 4, "out_of_range", "'1e40' is too big for this"),
        (&*format!("{head}object a\n  shape box\n  turn 0 -1e400 0\n"), 4, "out_of_range", "'-1e400' is too big"),
        (&*format!("{head}shape box\n"), 2, "syntax", "must be inside an object"),
        (&*format!("{head}moves gate\n"), 2, "syntax", "'moves' must be inside a track"),
        (&*format!("{head}object\n"), 2, "syntax", "object needs a name"),
        (&*format!("{head}object 7\n  shape box\n"), 2, "syntax", "only a number"),
        (&*format!("{head}object a\n  shape box\nstart 0 1 0 0 0\n"), 4, "syntax", "before the first object"),
        (&*format!("{head}object a\n  shape box\n  glow 1\n"), 4, "unknown_property", "unknown property 'glow'"),
        (&*format!("{head}object a\n  shape cone\n"), 3, "unknown_shape", "unknown shape 'cone'"),
        (&*format!("{head}object a\n  shape box\n  opacity 1.5\n"), 4, "out_of_range", "opacity 1.5 is out of range"),
        (&*format!("{head}object a\n  shape box\n  shadow-opacity\n"), 4, "syntax", "shadow-opacity needs"),
        (&*format!("{head}object a\n  shape box\n  order first\n"), 4, "syntax", "order needs other values"),
        (
            &*format!("{head}object a\n  shape box\n  at 0 0 0\n  at 1 1 1\n"),
            5,
            "duplicate_property",
            "first on line 4",
        ),
        (
            &*format!("{head}object a\n  shape box\n  color 1 1 1\n  checker 1 1 1 0 0 0 1\n"),
            5,
            "duplicate_property",
            "both color and checker",
        ),
        (&*format!("{head}start 0 1 0 0 0\nstart 0 1 0 0 0\n"), 3, "duplicate_property", "start is set twice"),
        (
            &*format!("{head}object Coin\n  shape box\nobject coin\n  shape box\n"),
            4,
            "duplicate_name",
            "other is on line 2",
        ),
        (&*format!("{head}object b\n  shape box\n  trigger start door\n"), 4, "missing_object", "names 'door'"),
        (&*format!("{head}object s\n  spawner 1 2 ghost\n"), 3, "missing_object", "spawner names 'ghost'"),
        (&*format!("{head}object a\n  shape box\n  size 0\n"), 4, "out_of_range", "size is 0"),
        (&*format!("{head}object a\n  shape box\n  color 2 0 0\n"), 4, "out_of_range", "a color is 2"),
        (&*format!("{head}object a\n  shape ring 1.5\n"), 3, "out_of_range", "thickness is 1.5"),
        (&*format!("{head}object a\n  shape box\n  spawner 1 0 a\n"), 4, "out_of_range", "maximum is 0"),
        (&*format!("{head}object a\n  shape box\n  clip walk speed\n"), 4, "syntax", "this clip line doesn't read"),
        (&*format!("{head}object a\n  shape box\n  clip walk weight 2\n"), 4, "out_of_range", "clip weight"),
        (&*format!("{head}object a\n  shape box\n  clip walk time 1 time 2\n"), 4, "syntax", "gives time twice"),
        (
            &*format!("{head}object a\n  shape box\n  clip walk\n  clip Walk\n"),
            5,
            "duplicate_property",
            "first on line 4",
        ),
        (&*format!("{head}start 0 1 0 0 89\n"), 2, "out_of_range", "the pitch"),
        (&*format!("{head}start 1 1 1 look 1 1 1\n"), 2, "out_of_range", "its own position"),
        (&*format!("{head}object a\n  shape box\n  turn 0 1e7 0\n"), 4, "out_of_range", "an angle is 10000000"),
        (&*format!("{head}object a\n  shape box\n  solid on\n"), 4, "syntax", "this solid line doesn't read"),
        (&*format!("{head}object a\n  shape box\n  solid off\n  solid box\n"), 5, "duplicate_property", "solid is set"),
        (&*format!("{head}player run\n"), 2, "syntax", "this player line doesn't read"),
        (&*format!("{head}object a\n  shape box\nplayer walk\n"), 4, "syntax", "player must come before"),
        (&*format!("{head}player walk\nplayer fly\n"), 3, "duplicate_property", "player is set twice"),
    ] {
        let problems = problems_of(text);
        let found = problems.iter().find(|p| p.kind == kind && p.what.contains(wanted));
        let p = found.unwrap_or_else(|| panic!("{text:?}: wanted {kind} '{wanted}', got {problems:?}"));
        assert_eq!((p.line, p.error), (line, true), "{text:?}: {p:?}");
        assert!(!p.fix.is_empty() && p.to_string().starts_with(&format!("line {line}: ")), "{p}");
    }
}

#[test]
fn every_problem_in_a_file_is_listed_at_once_in_line_order() {
    let problems = problems_of("lumel scene 1\nobject a\n  shape cone\n  glow\nobject A\n  at 1\n");
    let found: Vec<_> = problems.iter().filter(|p| p.error).map(|p| (p.line, p.kind)).collect();
    assert_eq!(found, [(3, "unknown_shape"), (4, "unknown_property"), (5, "duplicate_name"), (6, "syntax")]);
}

#[test]
fn warnings_do_not_stop_a_scene_from_loading() {
    let text = "lumel scene 1\nobject marker\n  at 1 2 3\nobject spare\n  shape box\n  template\n";
    let problems = problems_of(text);
    let kinds: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(kinds, [(2, "does_nothing", false), (4, "unused_template", false)]);
}

#[test]
fn two_spawners_of_one_template_get_a_warning() {
    let text = "lumel scene 1\nobject coin\n  shape box\n  template\nobject left\n  spawner 1 2 coin\n\
                object right\n  spawner 1 2 coin\nobject other\n  spawner 1 2 coin\n";
    let problems = problems_of(text);
    let kinds: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(kinds, [(7, "shared_template", false)], "one warning, at the second spawner");
    assert!(problems[0].what.contains("'left' and 'right' both copy 'coin'"), "{}", problems[0].what);
}

#[test]
fn look_lines_build_see_through_objects_whose_shadow_follows_their_opacity() {
    let text = "lumel scene 1\nobject glass\n  shape box\n  opacity 0.25\n  order 3\n\
        object pane\n  shape box\n  opacity 0.5\n  shadow-opacity 0.75\nobject wall\n  shape box\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    let scene = scene_file.build(Path::new(".")).unwrap();
    let (glass, pane, wall) = (&scene.objects[0], &scene.objects[1], &scene.objects[2]);
    assert_eq!((glass.opacity, glass.order, glass.shadow_amount(), glass.shadow_cells()), (0.25, 3.0, 0.25, 2));
    assert_eq!((pane.opacity, pane.shadow_amount(), pane.shadow_cells()), (0.5, 0.75, 7), "of 9 cells");
    assert!(glass.translucent() && pane.translucent() && !wall.translucent());
    assert_eq!((wall.opacity, wall.order, wall.shadow_cells()), (1.0, 0.0, crate::scene::SHADOW_CELLS));
    let saved = scene_file.to_text();
    assert!(saved.contains("  opacity 0.25\n  order 3\n") && saved.contains("  opacity 0.5\n  shadow-opacity 0.75\n"));
}

#[test]
fn a_scene_file_builds_its_scene_and_cameras() {
    let dir = std::env::temp_dir().join(format!("lumel_scene_build_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("models")).unwrap();
    std::fs::write(dir.join("models").join("tri.obj"), "v 0 0 0\nv 4 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
    let text = "lumel scene 1\nstart 0 2 5 90 -10\n\
        object a\n  shape box\n  turn 0 90 0\n  checker 1 1 1 0 0 0 0.5\n  shiny 2 30\n\
        object marker\n  spin 0 1 0\n\
        object b\n  shape box\n  at 3 0 0\n  size 1 2 3\n  shadow off\n\
        object c\n  shape ball 4 8\n\
        object m\n  shape model models/tri.obj\n";
    let (scene_file, problems) = parse(text);
    let kinds: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(kinds, [(7, "old_finish_line", false)], "the old shiny line still loads, with a warning");
    let scene = scene_file.build(&dir).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let names: Vec<_> = scene.objects.iter().map(|o| &*o.name).collect();
    assert_eq!(names, ["a", "b", "c", "m"], "an object without a shape isn't drawn");
    assert_eq!(scene.meshes().len(), 3, "the two boxes share a mesh");
    let (a, b) = (&scene.objects[0], &scene.objects[1]);
    let finish = a.material.finish();
    assert_eq!(a.rotation.y, 90f32.to_radians());
    assert_eq!((finish.roughness, finish.reflectance), crate::scene::legacy_shiny(2.0, 30.0), "the old line, mapped");
    assert_eq!(finish.roughness, 0.5, "(2 / (30 + 2))^(1/4)");
    assert_eq!(a.material.checker_pattern().map(|c| c.tile), Some(0.5));
    assert_eq!(
        (b.position, b.scale, b.casts_shadow, b.material.color),
        (Vec3::new(3.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0), false, build::DEFAULT_COLOR)
    );
    let model = scene.object_bounds(3, 0.0).unwrap().size();
    assert!((model.x - 1.0).abs() < 1e-6 && (model.y - 0.5).abs() < 1e-6, "fitted to 1 m: {model:?}");
    let camera = scene_file.start_camera();
    assert!((camera.yaw - 90f32.to_radians()).abs() < 1e-6 && (camera.pitch + 10f32.to_radians()).abs() < 1e-6);
    assert!(((scene_file.look_at() - camera.position).length() - 10.0).abs() < 1e-4);
    let orbit = scene_file.orbit_camera(0.0);
    assert_eq!(orbit.position.y, 2.0, "the orbit flies at the start's height");

    let missing = parse("lumel scene 1\nobject m\n  shape model nope.obj\n").0.build(Path::new(".")).unwrap_err();
    assert!(missing.starts_with("line 3: ") && missing.contains("can't read"), "{missing}");
    assert!(Mesh::cube(1.0).bounds().is_some());
}

#[test]
fn reading_names_the_file_and_every_error() {
    let path = std::env::temp_dir().join(format!("lumel_scene_read_{}.scene", std::process::id()));
    std::fs::write(&path, "lumel scene 1\nobject a\n  shape cone\n  glow 1\nobject b\n").unwrap();
    let name = path.to_str().unwrap();
    let (_, problems) = read(name).unwrap();
    std::fs::remove_file(&path).ok();
    let err = errors(name, &problems).unwrap();
    assert!(err.contains(&format!("{name} line 3: unknown shape 'cone'")), "{err}");
    assert!(err.contains("line 4: unknown property") && !err.contains("line 5"), "warnings aren't errors: {err}");
    assert!(err.contains("lumel check"), "{err}");
    let warnings: Vec<Problem> = problems.iter().filter(|p| !p.error).cloned().collect();
    assert_eq!(warnings.len(), 2);
    assert_eq!(errors(name, &warnings), None);
    assert!(read("does-not-exist.scene").unwrap_err().contains("can't read scene"));
}

#[test]
fn the_old_level_ending_and_header_say_what_to_use_now() {
    let path = std::env::temp_dir().join(format!("lumel_old_ending_{}.lvl", std::process::id()));
    std::fs::write(&path, "lumel scene 1\n").unwrap();
    let err = read(path.to_str().unwrap()).unwrap_err();
    std::fs::remove_file(&path).ok();
    assert!(err.starts_with("levels are now scenes: rename ") && err.contains(".lvl to end in .scene"), "{err}");
    let problems = problems_of("lumel level 1\nobject a\n  shape box\n");
    let header: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error, p.what.as_str())).collect();
    assert_eq!(header, [(1, "syntax", true, "levels are now scenes: the first line is 'lumel scene 1'")]);
    assert!(problems[0].fix.contains("change 'lumel level 1' to 'lumel scene 1'"));
}

#[test]
fn every_scene_in_the_repo_formats_to_the_same_bytes() {
    let mut count = 0;
    for entry in std::fs::read_dir("scenes").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "scene") {
            // As stored in git: a Windows checkout may turn line ends into CRLF.
            let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            let (scene_file, problems) = parse(&text);
            assert!(problems.iter().all(|p| !p.error), "{}: {problems:?}", path.display());
            assert_eq!(scene_file.to_text(), text, "{}", path.display());
            count += 1;
        }
    }
    assert!(count >= 3, "only {count} scenes found");
}

#[test]
fn solid_and_player_lines_read_and_write_back() {
    let text = "lumel scene 1\nplayer walk  # walking\nstart 0 2 0 0 0\n\
                object ring\n  spin 0 1 0\n  solid box\n  shape ring\n  shadow off\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    assert_eq!(scene_file.player.as_ref().map(|p| p.value), Some(Mode::Walk));
    let saved = scene_file.to_text();
    assert_eq!(
        saved,
        "lumel scene 1\nstart 0 2 0 0 0\nplayer walk  # walking\n\n\
         object ring\n  shape ring\n  shadow off\n  solid box\n  spin 0 1 0\n"
    );
    assert_eq!(parse(&saved).0.to_text(), saved);
    assert_eq!(parse("lumel scene 1\nPLAYER Fly\n").0.player.map(|p| p.value), Some(Mode::Fly));
    // A scene without a player line is written as before.
    assert!(!parse(EXAMPLE).0.to_text().contains("player"));
    // `solid` is not a part: an object with only `solid off` does nothing.
    let kinds: Vec<_> = problems_of("lumel scene 1\nobject x\n  solid off\n").iter().map(|p| p.kind).collect();
    assert_eq!(kinds, ["does_nothing"]);
}

#[test]
fn what_each_object_collides_as() {
    use crate::collision::CollideAs::{self, Box, Rect, Sphere};
    let cases: [(&str, Option<CollideAs>, bool); 14] = [
        ("shape box", Some(Box), false),
        ("shape ball", Some(Sphere), false),
        ("shape ball\n  size 2", Some(Sphere), false),
        ("shape ball\n  size 1 2 1", Some(Box), true),
        ("shape grid 10 4", Some(Rect), false),
        ("shape model m.obj", Some(Box), true),
        ("shape model m.obj\n  solid box", Some(Box), false),
        ("shape ring", None, false),
        ("shape ring\n  solid box", Some(Box), false),
        ("shape box\n  solid off", None, false),
        ("shape box\n  collectible", None, false),
        ("shape box\n  kill", Some(Box), false),
        ("shape box\n  template\n  solid box", None, false),
        ("at 1 2 3\n  solid box", None, false),
    ];
    for (lines, wanted, noted) in cases {
        let scene_file = parse(&format!("lumel scene 1\nobject x\n  {lines}\n")).0;
        let o = &scene_file.objects[0];
        assert_eq!((o.collides_as(), o.collides_as_its_box()), (wanted, noted), "{lines}");
    }
    // A trigger is solid (standing on a button presses it).
    let scene_file = parse("lumel scene 1\nobject d\n  shape box\nobject b\n  shape box\n  trigger start d\n").0;
    assert_eq!(scene_file.objects[1].collides_as(), Some(Box));
}

/// The problems `read` finds in `text`, saved as a scene file.
fn read_problems(text: &str, tag: &str) -> Vec<(usize, &'static str)> {
    let path = std::env::temp_dir().join(format!("lumel_walk_{tag}_{}.scene", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let (_, problems) = read(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(&path).ok();
    problems.iter().filter(|p| !p.error).map(|p| (p.line, p.kind)).collect()
}

#[test]
fn walk_scenes_check_the_start_and_round_shapes() {
    let floor = "object floor\n  shape box\n  at 0 -0.5 0\n  size 20 1 20\n";
    // Standing on the floor (eyes 1.6 m up): nothing to say.
    assert_eq!(read_problems(&format!("lumel scene 1\nstart 0 1.6 0 0 0\nplayer walk\n{floor}"), "ok"), []);
    // The same in a fly scene: no walking checks at all.
    let ball = "object egg\n  shape ball\n  at 5 3 0\n  size 1 2 1\n";
    let fly = format!("lumel scene 1\nstart 0 0.5 0 0 0\n{floor}{ball}");
    assert_eq!(read_problems(&fly, "fly"), []);
    // Sunk into the floor, and a stretched ball: two notes.
    let walk = format!("lumel scene 1\nstart 0 0.5 0 0 0\nplayer walk\n{floor}{ball}");
    let found = read_problems(&walk, "inside");
    assert_eq!(found, [(2, "start_inside_solid"), (8, "collides_as_box")]);
    // Off the floor's edge: nothing below.
    let walk = format!("lumel scene 1\nstart 30 5 0 0 0\nplayer walk\n{floor}");
    assert_eq!(read_problems(&walk, "void"), [(2, "nothing_under_start")]);
    // A floor far below still counts; a ring below doesn't.
    let deep = "object deep\n  shape grid 5 1\n  at 30 -40 0\n";
    assert_eq!(read_problems(&format!("lumel scene 1\nstart 30 5 0 0 0\nplayer walk\n{floor}{deep}"), "deep"), []);
    let ring = "object hoop\n  shape ring\n  at 30 0 0\n  turn 90 0 0\n  size 3\n";
    let found = read_problems(&format!("lumel scene 1\nstart 30 5 0 0 0\nplayer walk\n{floor}{ring}"), "ring");
    assert_eq!(found, [(2, "nothing_under_start")]);
    // No start line: the notes go on the player line.
    let found = read_problems(&format!("lumel scene 1\nplayer walk\n{floor}"), "nostart");
    assert!(found.iter().all(|(line, _)| *line == 2), "{found:?}");
}
