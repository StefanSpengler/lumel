//! Tests for command parts and track blocks in scene files: round trips,
//! the fingerprint, every problem with its line, kind and fix.

use super::*;

const SCENE: &str = "\
lumel scene 1

camera intro
  mode fixed
  at 0 6 12
  look 0 0 0

camera follow
  mode orbit

# a fly-through
track sweep
  camera intro
  loop
  playing
  key 0 at 0 6 12
  key 3 at 8 4 0 in-out  # eased in
  key 0 fov 70
  key 3 fov 45

object pad
  shape box
  solid off
  set camera follow fov 40 0.5
  play-track sweep
  add camera follow distance -0.5
  stop-track sweep
";

#[test]
fn tracks_and_command_parts_read_and_save_back_byte_for_byte() {
    let (scene_file, problems) = parse(SCENE);
    assert_eq!(problems, []);
    assert_eq!(scene_file.to_text(), SCENE);
    let pad = scene_file.find("pad").unwrap();
    let keywords: Vec<&str> = pad.properties.iter().map(|p| p.value.keyword()).collect();
    assert_eq!(keywords, ["shape", "solid", "set", "play-track", "add", "stop-track"], "file order kept");
    let track = &scene_file.camera_setup().unwrap().tracks[0];
    assert_eq!((track.looping, track.playing, track.length, track.curves.len()), (true, true, 3.0, 2));
    // Halfway, in-out: smoothstep(0.5) = 0.5; a third of the way: 7/27.
    assert_eq!(track.curves[0].at(1.5), [4.0, 5.0, 6.0, 0.0]);
    let third = track.curves[0].at(1.0)[0];
    assert!((third - 8.0 * 7.0 / 27.0).abs() < 1e-5, "{third}");
    assert_eq!(track.curves[1].at(1.5)[0], 57.5, "linear");
    assert_eq!(track.curves[1].at(9.0)[0], 45.0, "after the last key: its value");
}

#[test]
fn an_object_track_reads_its_keys_as_the_objects_and_saves_back() {
    let text = "lumel scene 1\n\ntrack bob\n  moves lift\n  loop\n  key 0 at 0 1 0\n  key 2 at 0 3 0 out\n  \
                key 0 color 1 0 0\n  key 2 color 0 0 1\n  key 0 visible on\n  key 1 visible off\n  \
                key 0 light point\n\nobject lift\n  shape box\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    assert_eq!(scene_file.to_text(), text);
    let rig = scene_file.tracks[0].rig();
    assert_eq!((rig.object.as_deref(), rig.camera.as_str(), rig.curves.len()), (Some("lift"), "", 4));
    assert_eq!(rig.curves[1].prop, track::TrackProp::Object(crate::control::command::ObjectValue::Color));
    // A switch holds its key's value until the next key: no blend, no ease.
    use crate::control::command::Value;
    assert_eq!(rig.curves[2].value_at(0.99), Value::Switch(true));
    assert_eq!(rig.curves[2].value_at(1.0), Value::Switch(false));
    assert_eq!(rig.curves[3].value_at(5.0), Value::Name("point".into()));
    assert!(scene_file.camera_setup().is_none(), "an object track needs no camera");
}

#[test]
fn the_fingerprint_sees_tracks_but_not_their_comments() {
    let dir = std::path::Path::new(".");
    let base = parse(SCENE).0.fingerprint(dir);
    assert_eq!(parse(&SCENE.replace("# a fly-through\n", "")).0.fingerprint(dir), base);
    assert_ne!(parse(&SCENE.replace("key 3 fov 45", "key 3 fov 46")).0.fingerprint(dir), base);
}

#[test]
fn every_track_and_command_problem_names_its_line_kind_and_fix() {
    let head = "lumel scene 1\ncamera c\n  mode orbit\n";
    for (text, line, kind) in [
        ("track t\n  key 0 fov 50\n", 4, "syntax"),
        ("track t\n  camera nowhere\n  key 0 fov 50\n", 5, "missing_camera"),
        ("track t\n  camera c\n", 4, "syntax"),
        ("track t\n  camera c\n  key 0 target x\n", 6, "unknown_property"),
        ("track t\n  camera c\n  key -1 fov 50\n", 6, "out_of_range"),
        ("track t\n  camera c\n  key 0 fov 500\n", 6, "out_of_range"),
        ("track t\n  camera c\n  key 2 fov 50\n  key 1 fov 60\n", 7, "out_of_range"),
        ("track t\n  camera c\n  loop\n  loop\n  key 0 fov 50\n", 7, "duplicate_property"),
        ("track t\n  camera c\n  loop 2\n  key 0 fov 50\n", 6, "syntax"),
        ("track t\n  camera c\n  key 0 fov 50\ntrack T\n  camera c\n  key 0 fov 50\n", 7, "duplicate_name"),
        ("object a\n  shape box\ntrack t\n", 6, "syntax"),
        ("object a\n  shape box\n  set camera nowhere fov 40\n", 6, "missing_camera"),
        ("object a\n  shape box\n  play-track nowhere\n", 6, "missing_track"),
        ("object a\n  shape box\n  set camera c target ghost\n", 6, "missing_object"),
        ("object a\n  shape box\n  set camera c fov 400\n", 6, "out_of_range"),
        ("object a\n  shape box\n  set camera c zoom 2\n", 6, "unknown_property"),
        ("track t\n  moves nobody\n  key 0 at 0 0 0\nobject a\n  shape box\n", 5, "missing_object"),
        ("track t\n  key 0 at 0 0 0\n  moves a\nobject a\n  shape box\n", 6, "syntax"),
        ("track t\n  moves a\n  key 0 fov 50\nobject a\n  shape box\n", 6, "unknown_property"),
        ("track t\n  moves a\n  key 0 name b\nobject a\n  shape box\n", 6, "unknown_property"),
        ("track t\n  moves a\n  key 0 color 2 0 0\nobject a\n  shape box\n", 6, "out_of_range"),
        ("track t\n  camera c\n  moves a\n  key 0 at 0 0 0\nobject a\n  shape box\n", 6, "duplicate_property"),
        ("track t\n  key 0 color 1 0 0\nobject a\n  shape box\n", 5, "unknown_property"),
        // The old ease word names its replacement; a switch takes no ease.
        ("track t\n  camera c\n  key 0 fov 50 smooth\n", 6, "syntax"),
        ("track t\n  moves a\n  key 0 visible on in\nobject a\n  shape box\n", 6, "syntax"),
    ] {
        let problems = parse(&format!("{head}{text}")).1;
        let p = problems.iter().find(|p| (p.kind, p.line) == (kind, line));
        let p = p.unwrap_or_else(|| panic!("{text:?}: {problems:?}"));
        assert!(p.error && !p.fix.is_empty(), "{text:?}: {p:?}");
    }
    let smooth = parse(&format!("{head}track t\n  camera c\n  key 0 fov 50 smooth\n")).1;
    assert!(smooth.iter().any(|p| p.fix.contains("in-out")), "{smooth:?}");
    // A name of two words: one problem, whose fix joins them (the track's
    // own lines aren't reported again as lines of the camera above).
    let problems = parse(&format!("{head}track gate open\n  moves a\n  key 0 at 0 0 0\nobject a\n  shape box\n")).1;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].fix, "join the words: 'track gate_open'", "{problems:?}");
    // Hiding a layer no object has is a warning, as on a camera's hide line.
    let text = format!("{head}object a\n  shape box\n  layer roof\n  set camera c hide roof plants\n");
    let problems = parse(&text).1;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(!problems[0].error && problems[0].kind == "unknown_layer" && problems[0].what.contains("'plants'"));
}
