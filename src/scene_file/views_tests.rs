//! Tests for the lens, screen and layer lines: round trips, defaults, bits,
//! every problem, the fingerprint.

use super::*;
use crate::camera::{Projection, Viewport};

const VIEWS: &str = "\
lumel scene 1
start 0 1.6 8 0 0

camera main
  mode orbit
  near 0.05
  far 2000
  priority 10

# a map in the corner
camera map
  mode top-down
  projection orthographic
  ortho-size 24.5
  viewport 0.7 0.04 0.26 0.4
  show on
  order 1
  hide roof Plants

object house
  shape box
  layer walls

object roof
  shape box
  at 0 3 0
  layer roof walls

object tree
  shape ball
  layer plants
";

#[test]
fn view_lines_read_and_save_back_byte_for_byte() {
    let (scene_file, problems) = parse(VIEWS);
    assert_eq!(problems, []);
    let text = scene_file.to_text();
    assert_eq!(parse(&text).0.to_text(), text);
    assert_eq!(parse(&text).0.camera_setup(), scene_file.camera_setup());
    assert!(text.contains("  viewport 0.7 0.04 0.26 0.4\n  show on\n  order 1\n  hide roof Plants\n"), "{text}");
    assert!(text.contains("  layer roof walls\n"), "{text}");
    // Saved in the fixed order: projection before near, wherever it was written.
    let moved = VIEWS.replace("  near 0.05\n  far 2000\n", "  far 2000\n  near 0.05\n");
    assert_eq!(parse(&moved).0.to_text(), text);
}

#[test]
fn rigs_get_their_lens_screen_and_hidden_layer_bits() {
    let scene_file = parse(VIEWS).0;
    assert_eq!(scene_file.layer_names(), ["walls", "roof", "plants"], "first spelling, file order");
    let setup = scene_file.camera_setup().unwrap();
    assert!(setup.views);
    let (main, map) = (&setup.rigs[0], &setup.rigs[1]);
    assert_eq!((main.projection, main.near, main.far), (Projection::Perspective, 0.05, 2000.0));
    assert_eq!((main.viewport, main.show, main.order, main.hide_bits), (Viewport::FULL, false, 0, 0));
    assert_eq!((map.projection, map.ortho_size, map.near, map.far), (Projection::Orthographic, 24.5, 0.1, 500.0));
    assert_eq!(map.viewport, Viewport { x: 0.7, y: 0.04, width: 0.26, height: 0.4 });
    assert_eq!((map.show, map.order), (true, 1));
    assert_eq!(map.hide_bits, 0b110, "roof and plants (any case)");
    let lens = map.lens(crate::camera::Camera::new(crate::math::Vec3::ZERO));
    assert_eq!((lens.projection, lens.ortho_size, lens.near, lens.far), (Projection::Orthographic, 24.5, 0.1, 500.0));
    let scene = scene_file.build(std::path::Path::new(".")).unwrap();
    let bits: Vec<u16> = scene.objects.iter().map(|o| o.layers).collect();
    assert_eq!(bits, [0b001, 0b011, 0b100]);
    assert_eq!(scene.layers, ["walls", "roof", "plants"]);
    // Without any of these lines: the old defaults, and nothing new to report.
    let plain = parse("lumel scene 1\ncamera a\n  mode orbit\n").0.camera_setup().unwrap();
    let a = &plain.rigs[0];
    assert!(!plain.views);
    assert_eq!((a.projection, a.near, a.far, a.viewport), (Projection::Perspective, 0.1, 500.0, Viewport::FULL));
    let eyes = crate::camera::Camera::new(crate::math::Vec3::ONE);
    assert_eq!(a.lens(eyes), eyes, "a camera's lens is the engine's camera's");
}

#[test]
fn every_view_problem_names_its_line_kind_and_fix() {
    let head = "lumel scene 1\ncamera a\n  mode orbit\n";
    for (text, line, kind, error) in [
        ("  projection fisheye\n", 4, "syntax", true),
        ("  ortho-size 0\n  projection orthographic\n", 4, "out_of_range", true),
        ("  near 0\n", 4, "out_of_range", true),
        ("  far -1\n", 4, "out_of_range", true),
        ("  near 50\n  far 10\n", 5, "out_of_range", true),
        ("  near 600\n", 4, "out_of_range", true),
        ("  viewport 0.8 0 0.5 0.5\n", 4, "out_of_range", true),
        ("  viewport 0 0 0 1\n", 4, "out_of_range", true),
        ("  viewport 0 0 1\n", 4, "syntax", true),
        ("  viewport 0 -0.1 1 1\n", 4, "out_of_range", true),
        ("  show maybe\n", 4, "syntax", true),
        ("  order first\n", 4, "syntax", true),
        ("  hide\n", 4, "syntax", true),
        ("  hide ghosts\n", 4, "unknown_layer", false),
        ("  ortho-size 5\n", 4, "unused_camera_line", false),
        ("  show on\n  show off\n", 5, "duplicate_property", true),
        ("object a\n  shape box\n  layer\n", 6, "syntax", true),
        ("object a\n  shape box\n  layer x\n  layer y\n", 7, "duplicate_property", true),
    ] {
        let problems = parse(&format!("{head}{text}")).1;
        let p = problems.iter().find(|p| (p.kind, p.line) == (kind, line));
        let p = p.unwrap_or_else(|| panic!("{text:?}: {problems:?}"));
        assert_eq!(p.error, error, "{text:?}: {p:?}");
        assert!(!p.fix.is_empty(), "{text:?}");
    }
    // A 16th layer name is one too many (the 16th bit is `default`); reusing names is fine.
    let names: String = (0..16).map(|i| format!("object o{i}\n  shape box\n  layer l{i} L0 default\n")).collect();
    let problems = parse(&format!("{head}{names}")).1;
    let too_many: Vec<_> = problems.iter().filter(|p| p.kind == "too_many_layers").collect();
    assert_eq!(too_many.len(), 1, "{problems:?}");
    assert!(too_many[0].error && too_many[0].line == 4 + 15 * 3 + 2, "{too_many:?}");
    // Names only a mask uses take bits too, and a mask naming a layer no object is in is a warning.
    let masks: String = (0..15).map(|i| format!("object o{i}\n  shape box\n  layer l{i}\n")).collect();
    let extra = "object x\n  shape box\n  collides-with ghosts\n";
    let problems = parse(&format!("{head}{masks}{extra}")).1;
    let kinds: Vec<_> = problems.iter().map(|p| (p.kind, p.line, p.error)).collect();
    assert!(kinds.contains(&("too_many_layers", 4 + 15 * 3 + 2, true)), "{kinds:?}");
    assert!(kinds.contains(&("unknown_layer", 4 + 15 * 3 + 2, false)), "{kinds:?}");
    let fine = "object x\n  shape box\n  collides-with all\n  touched-by none\n  layer default\n";
    assert!(parse(&format!("{head}{fine}")).1.iter().all(|p| p.kind != "unknown_layer" && !p.error));
    let words = parse(&format!("{head}object x\n  shape box\n  layer all\n")).1;
    assert!(words.iter().any(|p| p.kind == "syntax" && p.error), "all and none are mask words: {words:?}");
}

#[test]
fn the_fingerprint_sees_view_and_layer_lines() {
    let dir = std::path::Path::new(".");
    let base = parse(VIEWS).0.fingerprint(dir);
    let moved = parse(&VIEWS.replace("viewport 0.7", "viewport 0.6")).0;
    assert_ne!(moved.fingerprint(dir), base);
    let relayered = parse(&VIEWS.replace("layer plants", "layer trees")).0;
    assert_ne!(relayered.fingerprint(dir), base);
}

#[test]
fn contact_lines_save_back_byte_for_byte_and_pieces_may_name_the_scenes_layers() {
    let text = "lumel scene 1\n\nobject a\n  shape box\n  layer walls\n  body\n  collides-with crates walls\n  \
        touched-by none\n  touch-reach 0.5\n  max-speed 50\n  push-out-speed 1\n\nobject b\n  shape box\n  \
        layer crates\n";
    let (file, problems) = parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(file.to_text(), text);
    // A piece's mask may name a layer only the scenes placing it have.
    let piece = "lumel piece 1\n\nobject lid\n  shape box\n  collides-with crates\n";
    let (_, problems) = crate::scene_file::parse_piece::parse_piece(piece);
    assert!(problems.is_empty(), "{problems:?}");
}
