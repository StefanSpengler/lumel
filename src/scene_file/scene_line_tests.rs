//! The scene's own property lines (`sun-angle`, `ambient-color`...) and
//! `scene` tracks: round trip, save order, every problem.

use super::parse;

#[test]
fn scene_lines_read_and_save_in_the_table_order() {
    let text = "lumel scene 1\nfog-density 0.02\n# warm\nsun-color 1 0.8 0.6\nsun off\nsun-angle -40 12.5\n";
    let (scene_file, problems) = parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    let saved = "lumel scene 1\nsun off\nsun-angle -40 12.5\n# warm\nsun-color 1 0.8 0.6\nfog-density 0.02\n";
    assert_eq!(scene_file.to_text(), saved);
    assert_eq!(parse(saved).0.to_text(), saved);
    let dir = std::path::Path::new(".");
    let (a, b) = (parse(text).0.fingerprint(dir), parse("lumel scene 1\nsun off\n").0.fingerprint(dir));
    assert_ne!(a, b, "the lines count in the fingerprint");
}

#[test]
fn every_bad_scene_line_says_what_and_how() {
    for (line, kind) in [
        ("sun maybe", "syntax"),
        ("sun-angle 10", "syntax"),
        ("sun-angle 10 91", "out_of_range"),
        ("sun-color 1 1 x", "syntax"),
        ("ambient-brightness -1", "out_of_range"),
        ("fog-density 2", "out_of_range"),
    ] {
        let (_, problems) = parse(&format!("lumel scene 1\n{line}\n"));
        assert!(
            problems.iter().any(|p| p.error && p.line == 2 && p.kind == kind && !p.fix.is_empty()),
            "{line}: {problems:?}"
        );
    }
    let (_, problems) = parse("lumel scene 1\nsun-brightness 1\nsun-brightness 2\n");
    assert!(problems.iter().any(|p| p.kind == "duplicate_property" && p.line == 3), "{problems:?}");
    let (_, problems) = parse("lumel scene 1\nobject a\n  shape box\nsun off\n");
    assert!(problems.iter().any(|p| p.what.contains("before the first object")), "{problems:?}");
}

#[test]
fn a_scene_track_takes_the_scenes_properties() {
    let text =
        "lumel scene 1\ntrack dusk\n  scene\n  loop\n  key 0 sun-angle 0 30\n  key 4 sun-angle 180 -5 in-out\n  \
                key 0 sun on\n  key 3 sun off\n";
    let (scene_file, problems) = parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(scene_file.to_text(), text.replace("1\ntrack", "1\n\ntrack"));
    let rig = scene_file.tracks[0].rig();
    assert!(rig.scene && rig.object.is_none() && rig.looping && rig.length == 4.0);
    for (lines, wanted) in [
        ("  scene\n  key 0 sun on in-out\n", "sun needs other values"),
        ("  scene\n  key 0 fov 40\n", "can't move the scene's 'fov'"),
        ("  key 0 sun-brightness 1\n  scene\n", "sun-brightness"),
        ("  scene\n  moves box\n  key 0 sun-brightness 1\n", "keep one camera, moves or scene line"),
        ("  scene x\n  key 0 sun-brightness 1\n", "scene takes nothing after it"),
    ] {
        let (_, problems) = parse(&format!("lumel scene 1\ntrack t\n{lines}object box\n  shape box\n"));
        assert!(
            problems.iter().any(|p| p.error && (p.what.contains(wanted) || p.fix.contains(wanted))),
            "{lines}: {problems:?}"
        );
    }
}
