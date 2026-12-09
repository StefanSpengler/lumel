//! Piece files and placing them: the lines round trip, overrides win,
//! nested paths, every check error and warning with its line and fix,
//! cycles, depth, parents placing objects, and a scene saved after reading
//! still says `use` and its overrides only.

use super::parse_piece::{parse_piece, piece_text};
use super::pieces::{join, relative, stem, world_places};
use super::*;
use std::path::{Path, PathBuf};

/// A door: the sill is the root, the panel hangs from the hinge.
const DOOR: &str = "lumel piece 1\n\
    object sill\n  shape box\n  size 1.3 0.02 0.3\n\n\
    object hinge\n  shape box\n  at -0.5 1 0\n  size 0.04 2 0.04\n\n\
    object panel\n  parent hinge\n  shape box\n  at 0.5 0 0\n  size 1 2 0.05\n  color 0.5 0.3 0.2\n";

/// A folder of its own holding `files`, for one test.
fn folder(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel-piece-tests-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// The scene `lines` (after its header) expanded in `dir`, and every problem.
fn expanded(dir: &Path, lines: &str) -> (SceneFile, Vec<Problem>) {
    let (written, mut problems) = parse(&format!("lumel scene 1\n{lines}"));
    let (out, found) = expand(&written, dir);
    problems.extend(found);
    problems.extend(parse::recheck_names(&written, &out));
    (out, problems)
}

fn line(file: &SceneFile, object: &str, keyword: &str) -> Option<String> {
    let o = file.find(object)?;
    o.properties.iter().find(|p| p.value.keyword() == keyword).map(|p| property_text(&p.value))
}

fn kinds(problems: &[Problem]) -> Vec<(usize, &'static str, bool)> {
    problems.iter().map(|p| (p.line, p.kind, p.error)).collect()
}

#[test]
fn use_parent_visible_and_overrides_read_and_write_back_in_the_fixed_order() {
    let text = "lumel scene 1\n\nobject base\n  shape box\n\n\
        object door3\n  use parts/door.piece\n  at 4 0 1\n  panel.color 0.8 0.2 0.2\n  hinge.turn 0 -60 0\n  \
        lock.bolt.visible off\n  panel.tag red wood\n\n\
        object sign\n  parent door3.panel\n  shape box\n  visible on\n";
    let (file, problems) = parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    assert_eq!(file.to_text(), text);
    // Messy order: use and parent go first, overrides last in their own order.
    let messy = "lumel scene 1\nobject door3\n  panel.color 0.8 0.2 0.2\n  at 4 0 1\n  hinge.turn 0 -60 0\n  \
        use parts/door.piece\nobject sign\n  shape box\n  parent door3\n";
    let want = "lumel scene 1\n\nobject door3\n  use parts/door.piece\n  at 4 0 1\n  panel.color 0.8 0.2 0.2\n  \
        hinge.turn 0 -60 0\n\nobject sign\n  parent door3\n  shape box\n";
    assert_eq!(parse(messy).0.to_text(), want);
}

#[test]
fn bad_piece_lines_name_their_line_and_fix() {
    let cases = [
        ("object a\n  use door.scene\n", "syntax", "use needs a .piece file"),
        ("object a\n  use door.piece\n  panel.use other.piece\n", "syntax", "change the use line in the piece file"),
        ("object a\n  use door.piece\n  panel.parent hinge\n", "syntax", "change the parent line in the piece file"),
        ("object a\n  use door.piece\n  .color 1 0 0\n", "syntax", "write PART.LINE"),
        ("object a\n  use door.piece\n  panel.colr 1 0 0\n", "unknown_property", "use one of"),
        ("object a\n  use door.piece\n  panel.color 1 0\n", "syntax", "color R G B"),
        ("object a\n  use door.piece\n  panel.color 1 0 0\n  panel.color 0 1 0\n", "duplicate_property", "keep one"),
        ("object a\n  shape box\n  panel.color 1 0 0\n", "no_piece", "add use FILE.piece"),
        ("object a b\n  use door.piece\n", "piece_name", "rename it"),
        ("object a\n  shape box\n  parent a\n", "parent_loop", "name another object"),
        ("object a\n  visible maybe\n", "syntax", "visible on or visible off"),
        ("object a\n  shape box\n  parent\n", "syntax", "parent NAME"),
    ];
    for (lines, kind, fix) in cases {
        let (_, problems) = parse(&format!("lumel scene 1\n{lines}"));
        let p = problems.iter().find(|p| p.error).unwrap_or_else(|| panic!("{lines}: no error"));
        assert_eq!(p.kind, kind, "{lines}: {p:?}");
        assert!(p.fix.contains(fix) || p.what.contains(fix), "{lines}: {p:?}");
        assert!(p.line >= 2, "{lines}: {p:?}");
    }
    // Different parts, and lines that may repeat, are no duplicates.
    let fine = "object a\n  use d.piece\n  panel.color 1 0 0\n  hinge.color 1 0 0\n  panel.tag a\n  panel.tag b\n";
    assert!(parse(&format!("lumel scene 1\n{fine}")).1.iter().all(|p| !p.error));
}

#[test]
fn placing_lines_go_on_the_root_overrides_on_parts_and_the_rest_is_the_piece() {
    let dir = folder("place", &[("parts/door.piece", DOOR)]);
    let (file, problems) =
        expanded(&dir, "object door3\n  use parts/door.piece\n  at 4 0 1\n  panel.color 0.8 0.2 0.2\n");
    assert!(problems.is_empty(), "{problems:?}");
    let names: Vec<&str> = file.objects.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["door3", "door3.hinge", "door3.panel"]);
    assert_eq!(line(&file, "door3", "at").as_deref(), Some("at 4 0 1"));
    assert_eq!(line(&file, "door3", "size").as_deref(), Some("size 1.3 0.02 0.3"), "the piece's own");
    assert_eq!(line(&file, "door3.panel", "color").as_deref(), Some("color 0.8 0.2 0.2"));
    assert_eq!(line(&file, "door3.panel", "parent").as_deref(), Some("parent door3.hinge"));
    assert_eq!(line(&file, "door3.hinge", "parent").as_deref(), Some("parent door3"), "the root's by default");
    assert!(file.objects.iter().all(|o| !o.has("use") && !o.has("override")));
    // Every line knows where it came from: the scene's own or the piece's, with its line.
    let placed = &file.pieces.placed[0];
    assert_eq!((placed.name.as_str(), placed.piece.as_str(), placed.line), ("door3", "parts/door.piece", 3));
    let (_, panel) = &placed.parts[2];
    let color = panel.iter().find(|l| l.text.starts_with("color")).unwrap();
    assert_eq!((color.file.as_deref(), color.line), (None, 5));
    let size = panel.iter().find(|l| l.text.starts_with("size")).unwrap();
    assert_eq!((size.file.as_deref(), size.line), (Some("parts/door.piece"), 15));
}

#[test]
fn the_outer_file_wins_variants_and_nested_pieces_by_path() {
    let red = "lumel piece 1\nobject door\n  use door.piece\n  panel.color 0.6 0.1 0.1\n";
    let wall = "lumel piece 1\nobject base\n  shape box\n\nobject entry\n  use red.piece\n  at 0 0.1 0\n";
    let dir = folder("nest", &[("p/door.piece", DOOR), ("p/red.piece", red), ("p/wall.piece", wall)]);
    let scene = "object r\n  use p/red.piece\n\nobject g\n  use p/red.piece\n  panel.color 0 1 0\n\n\
        object w\n  use p/wall.piece\n  entry.panel.color 0 0 1\n  entry.hinge.turn 0 -45 0\n";
    let (file, problems) = expanded(&dir, scene);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(line(&file, "r.panel", "color").as_deref(), Some("color 0.6 0.1 0.1"), "the variant's");
    assert_eq!(line(&file, "g.panel", "color").as_deref(), Some("color 0 1 0"), "the scene's wins");
    assert_eq!(line(&file, "w.entry.panel", "color").as_deref(), Some("color 0 0 1"));
    assert_eq!(line(&file, "w.entry.hinge", "turn").as_deref(), Some("turn 0 -45 0"));
    assert_eq!(line(&file, "w.entry", "at").as_deref(), Some("at 0 0.1 0"), "the part's line on the nested root");
    assert_eq!(line(&file, "w.entry", "parent").as_deref(), Some("parent w"));
    assert_eq!(line(&file, "w.entry.panel", "parent").as_deref(), Some("parent w.entry.hinge"));
}

#[test]
fn a_piece_inside_a_folder_has_its_paths_from_there() {
    let piece = "lumel piece 1\nobject a\n  shape model ../models/m.obj\n  texture wood.png\n  script s.script\n\n\
        object b\n  use ../other/b.piece\n";
    let b = "lumel piece 1\nobject b\n  shape box\n  texture b.png\n";
    let dir = folder("paths", &[("p/a.piece", piece), ("other/b.piece", b)]);
    let (file, problems) = expanded(&dir, "object x\n  use p/a.piece\n");
    assert!(problems.iter().all(|p| p.kind != "missing_piece"), "{problems:?}");
    assert_eq!(line(&file, "x", "shape").as_deref(), Some("shape model models/m.obj"));
    assert_eq!(line(&file, "x", "texture").as_deref(), Some("texture p/wood.png"));
    assert_eq!(line(&file, "x", "script").as_deref(), Some("script p/s.script"));
    assert_eq!(line(&file, "x.b", "texture").as_deref(), Some("texture other/b.png"));
    assert_eq!((join("a/b", "../c/./d.piece"), join("", "..\\x.piece")), ("a/c/d.piece".into(), "../x.piece".into()));
    assert_eq!(
        (relative("a/b", "a/c/d.piece"), relative("", "p/d.piece")),
        ("../c/d.piece".into(), "p/d.piece".into())
    );
    assert_eq!((stem("p/Door.PIECE"), stem("x")), ("Door", "x"));
}

#[test]
fn every_check_error_and_warning_names_file_line_and_fix() {
    let cyc_a = "lumel piece 1\nobject a\n  use cyc-b.piece\n";
    let cyc_b = "lumel piece 1\nobject b\n  use cyc-a.piece\n";
    let mut files: Vec<(String, String)> = vec![
        ("door.piece".into(), DOOR.into()),
        ("cyc-a.piece".into(), cyc_a.into()),
        ("cyc-b.piece".into(), cyc_b.into()),
        ("broken.piece".into(), "lumel piece 1\nobject a\n  shape cone\n".into()),
        ("deep9.piece".into(), "lumel piece 1\nobject a\n  shape box\n".into()),
    ];
    // deep0 uses deep1 ... uses deep9: ten levels, two more than allowed.
    files.extend(
        (0..9).map(|i| (format!("deep{i}.piece"), format!("lumel piece 1\nobject a\n  use deep{}.piece\n", i + 1))),
    );
    let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    let dir = folder("checks", &files);
    let scene = "object a\n  use dor.piece\n\n\
        object b\n  use door.piece\n  panl.color 1 0 0\n  panel.color 0.5 0.3 0.2\n\n\
        object c\n  use cyc-a.piece\n\n\
        object d\n  use deep0.piece\n\n\
        object b.panel\n  shape box\n\n\
        object e\n  use broken.piece\n\n\
        object f\n  shape box\n  parent b.panl\n\n\
        object g\n  shape box\n  parent h\n\n\
        object h\n  shape box\n  parent g\n\n\
        object i\n  use broken.piece\n";
    let (_, problems) = expanded(&dir, scene);
    let find = |kind: &str| problems.iter().find(|p| p.kind == kind).unwrap_or_else(|| panic!("{kind}: {problems:?}"));
    let missing = find("missing_piece");
    assert_eq!(missing.line, 3);
    assert!(missing.what.contains("dor.piece is not there (did you mean door.piece?)"), "{missing:?}");
    let part = find("missing_part");
    assert_eq!(part.line, 7);
    assert!(part.what.contains("'b' has no part 'panl' (did you mean panel?) (its parts: hinge, panel)"), "{part:?}");
    let same = find("same_as_piece");
    assert!(!same.error && same.line == 8 && same.what.contains("door.piece line 16"), "{same:?}");
    assert!(find("piece_cycle").what.contains("cyc-a.piece > cyc-b.piece > cyc-a.piece"), "{problems:?}");
    let depth = find("piece_depth");
    assert!(
        depth.line == 14 && depth.what.contains("more than 8 deep") && depth.what.contains("deep7.piece line 3"),
        "{depth:?}"
    );
    assert_eq!(find("duplicate_name").line, 16);
    let broken = problems.iter().filter(|p| p.kind == "unknown_shape" || p.kind == "broken_piece").collect::<Vec<_>>();
    assert_eq!(broken.len(), 2, "its own problem once, then one line for the next use: {broken:?}");
    assert!(broken[0].what.starts_with("broken.piece line 3: ") && broken[0].line == 20, "{broken:?}");
    assert_eq!(broken[1].line, 35);
    let missing_parent = problems.iter().find(|p| p.kind == "missing_object" && p.line == 24).expect("f's parent");
    assert!(missing_parent.what.contains("b.panl"), "{missing_parent:?}");
    let loops: Vec<usize> = problems.iter().filter(|p| p.kind == "parent_loop").map(|p| p.line).collect();
    assert_eq!(loops, [28, 32], "{problems:?}");
    assert!(problems.iter().all(|p| !p.fix.is_empty()));
}

#[test]
fn piece_files_have_their_own_rules() {
    let cases = [
        ("object a\n  shape box\n", 1, "syntax", "a piece file starts with the line 'lumel piece 1'"),
        ("lumel piece 2\nobject a\n  shape box\n", 1, "version", "'2' is not a piece version"),
        ("lumel piece 1\nstart 0 1 0 0 0\nobject a\n  shape box\n", 2, "piece_line", "only objects"),
        ("lumel piece 1\nobject a\n  shape box\n  parent b\nobject b\n  shape box\n", 4, "piece_line", "is the root"),
        ("lumel piece 1\nobject a\n  shape box\nobject b c\n  shape box\n", 4, "piece_name", "one-word"),
        ("lumel piece 1\nobject a\n  shape box\nobject b.c\n  shape box\n", 4, "piece_name", "without dots"),
        ("lumel piece 1\nobject a\n  shape box\nobject b\n  parent z\n", 5, "missing_object", "its parts: a, b"),
        ("lumel piece 1\nobject a\n  shape box\nobject A\n  shape box\n", 4, "duplicate_name", "two objects"),
        ("lumel piece 1\n", 1, "piece_line", "at least one object"),
        ("", 1, "syntax", "the file is empty"),
    ];
    for (text, at, kind, says) in cases {
        let (_, problems) = parse_piece(text);
        let p = problems.iter().find(|p| p.kind == kind).unwrap_or_else(|| panic!("{text:?}: {problems:?}"));
        assert!(p.error && p.line == at && p.what.contains(says), "{text:?}: {p:?}");
    }
    let (file, problems) = parse_piece(DOOR);
    assert!(problems.is_empty(), "{problems:?}");
    let text = piece_text(&file);
    assert!(text.starts_with("lumel piece 1\n\nobject sill\n"), "{text}");
    assert_eq!(piece_text(&parse_piece(&text).0), text, "formats to the same bytes");
}

#[test]
fn a_parent_places_its_parts_by_place_and_turn_but_never_stretches_them() {
    let (file, _) = parse(
        "lumel scene 1\nobject base\n  shape box\n  at 1 0 0\n  size 10 1 1\n  turn 0 90 0\n\
         object arm\n  parent base\n  shape box\n  at 2 0 0\n  size 0.5\n\
         object hand\n  parent arm\n  at 0 1 0\n  turn 0 -90 0\n",
    );
    let places = world_places(&file.objects);
    assert!(places[0].is_none(), "no parent: its own lines");
    let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
    let (at, turn, size) = places[1].unwrap();
    assert!(near(at, Vec3::new(1.0, 0.0, -2.0)), "turned a quarter, not stretched 10 times: {at:?}");
    assert!(
        near(turn, Vec3::new(0.0, std::f32::consts::FRAC_PI_2, 0.0)) && near(size, Vec3::splat(0.5)),
        "{turn:?} {size:?}"
    );
    let (at, turn, size) = places[2].unwrap();
    assert!(near(at, Vec3::new(1.0, 1.0, -2.0)) && near(turn, Vec3::ZERO) && near(size, Vec3::ONE), "{at:?} {turn:?}");
}

#[test]
fn a_scene_read_and_saved_still_says_use_and_its_overrides_only() {
    let scene = "lumel scene 1\n\nobject door3\n  use parts/door.piece\n  at 4 0 1\n  panel.color 0.8 0.2 0.2\n\n\
        object sign\n  parent door3.panel\n  shape box\n";
    let dir = folder("save", &[("parts/door.piece", DOOR), ("s.scene", scene)]);
    let path = dir.join("s.scene").to_string_lossy().into_owned();
    let (written, problems) = read(&path).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(written.to_text(), scene, "as written: what an editor saves");
    let (running, _, _) = read_with_images(&path).unwrap();
    assert_eq!(running.objects.len(), 4);
    assert!(running.to_text().contains("object door3.panel"));
    // Both forms have one fingerprint, and an edit to the piece changes it.
    let print = written.fingerprint(&dir);
    assert_eq!(running.fingerprint(&dir), print);
    std::fs::write(dir.join("parts/door.piece"), DOOR.replace("size 1 2 0.05", "size 1 2 0.06")).unwrap();
    assert_ne!(written.fingerprint(&dir), print, "the piece is part of the scene");
}

#[test]
fn names_of_parts_are_checked_once_the_pieces_are_read() {
    let dir = folder("names", &[("door.piece", DOOR)]);
    let scene = "track swing\n  moves d.hinge\n  key 0 turn 0 0 0\n  key 1 turn 0 -90 0\n\
        object d\n  use door.piece\n\nobject e\n  shape box\n  trigger remove d.panel\n  trigger remove d.pane\n";
    let (written, first) = parse(&format!("lumel scene 1\n{scene}"));
    assert!(first.iter().all(|p| !p.error), "dotted names under a use object pass until read: {first:?}");
    assert!(written.knows("d.anything") && !written.knows("x.y") && !written.knows("parts/x.piece"));
    let (_, problems) = expanded(&dir, scene);
    assert_eq!(kinds(&problems), [(12, "missing_object", true)], "{problems:?}");
    // A piece file is spawned by a spawn command, never copied by a spawner or
    // reached by a trigger, with or without its template in the world.
    let (_, problems) = parse("lumel scene 1\nobject s\n  spawner 1 3 door.piece\n");
    assert_eq!(kinds(&problems), [(3, "missing_object", true)], "{problems:?}");
    let scene = "on start spawn door.piece\nobject s\n  shape box\n  trigger remove door.piece\n  \
        trigger remove door.piece.panel\n";
    let (_, problems) = expanded(&dir, scene);
    assert_eq!(kinds(&problems), [(5, "missing_object", true), (6, "missing_object", true)], "{problems:?}");
}

#[test]
fn a_pieces_finish_maps_are_relative_to_the_piece() {
    let piece = "lumel piece 1\nobject p\n  shape box\n  normal-map n.png\n  tile 2\n";
    let dir = folder("maps", &[("parts/m.piece", piece)]);
    let (out, problems) = expanded(&dir, "object d\n  use parts/m.piece\n");
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    assert_eq!(line(&out, "d", "normal-map").as_deref(), Some("normal-map parts/n.png"));
}

#[test]
fn a_missing_piece_to_spawn_is_reported_once() {
    // Making door.piece's templates takes a second look for more; gone.piece is still said once.
    let dir = folder("spawn-once", &[("door.piece", DOOR)]);
    let (_, problems) = expanded(&dir, "on start spawn door.piece\non start spawn gone.piece\n");
    assert_eq!(kinds(&problems), [(3, "missing_piece", true)], "{problems:?}");
}

#[test]
fn every_piece_in_the_repo_formats_to_the_same_bytes_and_the_example_checks_clean() {
    let mut count = 0;
    for entry in std::fs::read_dir("scenes/pieces").unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let (file, problems) = parse_piece(&text);
        assert!(problems.is_empty(), "{}: {problems:?}", path.display());
        assert_eq!(piece_text(&file), text, "{}", path.display());
        count += 1;
    }
    assert!(count >= 3, "only {count} pieces");
    let (_, problems) = read("scenes/pieces.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_pieces_help_examples_read() {
    for l in super::help::PIECES.lines {
        let text = match l.key {
            "lumel" => format!("{}\nobject a\n  shape box\n", l.example),
            "use" => format!("lumel scene 1\nobject a\n  {}\n", l.example),
            "PART.LINE" => format!("lumel scene 1\nobject a\n  use d.piece\n  {}\n", l.example),
            "spawn" => format!("lumel scene 1\non start {}\n", l.example),
            _ => continue,
        };
        let problems = if l.key == "lumel" { parse_piece(&text).1 } else { parse(&text).1 };
        assert!(problems.iter().all(|p| !p.error), "{}: {problems:?}", l.example);
    }
}
