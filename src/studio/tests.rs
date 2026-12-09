//! The studio's own state, checked without a window: big scenes stay within
//! what the UI's value store holds, closing warns again after new edits,
//! saving never overwrites a file changed on disk and keeps every line and
//! note, and images follow undo and tile edits.

use super::input::{Input, Key};
use super::prefs::Prefs;
use super::{Studio, UI_FILE};
use lumel::scene_file;
use std::path::PathBuf;

/// A fresh, empty folder for one test (Windows reuses process ids, so an old run's files may be there).
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel_studio_unit_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(path: &str) -> Studio {
    Studio::open(path, UI_FILE, (1280, 720), Prefs::default()).expect("the scene opens")
}

fn keys(s: &mut Studio, keys: Vec<Key>) {
    s.step(&Input { keys, ..Input::default() });
}

#[test]
fn a_scene_bigger_than_the_lists_opens_and_selects_all() {
    let dir = folder("big");
    let mut text = String::from("lumel scene 1\n");
    for i in 0..5000 {
        text += &format!("object box {i}\n  shape box\n  at {} 0.5 {}\n\n", i % 70, i / 70);
    }
    // One object with far more lines than the properties panel shows.
    text += "object busy\n  shape box\n";
    for _ in 0..320 {
        text += "  on touched set object self color 0.9 0.8 0.2\n";
    }
    let path = dir.join("big.scene");
    std::fs::write(&path, text).unwrap();
    let mut s = open(path.to_str().unwrap());
    keys(&mut s, vec![Key::SelectAll]);
    keys(&mut s, vec![]);
    assert_eq!(s.selected.len(), 5001);
    assert_eq!(s.tree.len(), 5005, "every object is in the tree, under the scene, Environment, Player and Objects");
    assert!(matches!(s.store.value("count"), Some(lumel::script::Value::Str(c)) if **c == *"5001"));
    assert!(s.output.iter().all(|l| l.kind != "error"), "{:?}", s.output);
    // The wheel scrolls the tree to its end; the last row on screen is the last object.
    let list = super::run::middle(&s, "pane_scene/list").expect("the tree shows");
    s.step(&Input { pointer: Some(list), ..Input::default() });
    for _ in 0..40 {
        s.step(&Input { wheel: -100, ..Input::default() });
    }
    assert!(s.tree_first > 4900, "scrolled to row {}", s.tree_first);
    let shown = match s.store.value("rows") {
        Some(lumel::script::Value::List(l)) => l.0.borrow().iter().map(|v| format!("{v:?}")).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert!(shown.iter().any(|r| r.contains("busy")), "the last rows show: {shown:?}");
    s.selected = vec!["busy".into()];
    keys(&mut s, vec![]);
    assert!(s.props.len() <= super::publish::PROP_ROWS, "{} property rows", s.props.len());
    assert!(s.props.last().is_some_and(|r| r.label == "More"), "says lines are left out");
    assert!(s.output.iter().all(|l| l.kind != "error"), "{:?}", s.output);
}

#[test]
fn closing_warns_again_after_a_save_and_a_new_edit() {
    let mut s = open("scenes/lights.scene");
    let dir = folder("close");
    s.doc.save_to = dir.join("lights.scene").to_string_lossy().into_owned();
    assert!(s.may_close(), "nothing to lose");
    s.doc.set("table", "at", "4 1 3", None).unwrap();
    assert!(!s.may_close(), "the first close warns");
    assert!(s.may_close(), "the second leaves");
    s.save();
    s.doc.set("table", "at", "4 2 3", None).unwrap();
    assert!(!s.may_close(), "a new edit warns again");
}

/// A small scene with a table at 4 0.4 3.
const TABLE: &str = "lumel scene 1\n\nobject table\n  shape box\n  at 4 0.4 3\n";

#[test]
fn a_save_never_overwrites_a_file_changed_on_disk() {
    let dir = folder("disk");
    let path = dir.join("table.scene");
    std::fs::write(&path, TABLE).unwrap();
    let mut s = open(path.to_str().unwrap());
    s.doc.set("table", "at", "4 1 3", None).unwrap();
    let theirs = std::fs::read_to_string(&path).unwrap().replace("4 0.4 3", "4 0.9 3");
    std::fs::write(&path, &theirs).unwrap();
    s.save();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs, "the other edit is kept");
    assert!(s.doc.dirty(), "ours stay in memory");
    assert!(s.output.last().is_some_and(|l| l.kind == "error" && l.text.contains("changed on disk")), "{:?}", s.output);
    // Nothing left beside it; a save with no outside change goes through.
    let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "{names:?}");
    let path2 = dir.join("second.scene");
    std::fs::write(&path2, TABLE).unwrap();
    let mut s = open(path2.to_str().unwrap());
    s.doc.set("table", "at", "4 1 3", None).unwrap();
    s.save();
    assert!(!s.doc.dirty());
    assert!(std::fs::read_to_string(&path2).unwrap().contains("at 4 1 3"));
}

#[test]
fn a_save_keeps_every_line_and_note_of_a_hand_written_file() {
    let text = "# A hand-written scene.\nlumel scene 1\nstart  0 2 6   0 -10\n\n\
                # The floor.\nobject floor\n  shape box   # flat\n  size 20 0.2 20\n  at 0 -0.1 0\n  solid box\n\n\
                object door\n  shape box\n  tag door\n  at 0 1 -3\n  # opens when touched\n  \
                on touched set object door at 0 4 -3 1 in-out\n  mover 0 1 0 2\n\n# The end.\n";
    let dir = folder("notes");
    let path = dir.join("hand.scene");
    std::fs::write(&path, text).unwrap();
    let (_, problems) = scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut s = open(path.to_str().unwrap());
    s.doc.set("floor", "at", "0 -0.1 0", None).unwrap();
    s.doc.set("door", "at", "0 1 -3.5", None).unwrap();
    s.save();
    let saved = std::fs::read_to_string(&path).unwrap();
    let formatted = scene_file::parse(text).0.to_text().replace("at 0 1 -3\n", "at 0 1 -3.5\n");
    assert_eq!(saved, formatted, "what lumel format gives, with the one edit");
    for line in text.lines().map(str::trim).filter(|l| l.starts_with('#') || l.contains("on touched") || *l == "solid")
    {
        assert!(saved.contains(line), "lost '{line}':\n{saved}");
    }
}

#[test]
fn images_follow_undo_and_tile_edits() {
    let mut s = open("scenes/textured.scene");
    let image = |s: &Studio, k: usize| {
        let surface = s.textures.objects[k].unwrap();
        (s.textures.images[surface.image].path.clone(), surface.tile)
    };
    let brick = s.doc.file.objects.iter().position(|o| o.name == "brick box").unwrap();
    assert_eq!(image(&s, brick), ("bricks.png".to_string(), [1.0, 1.0]));
    s.selected = vec!["brick box".into()];
    s.edit("texture", "planks.png", None);
    assert_eq!(image(&s, brick).0, "planks.png");
    keys(&mut s, vec![Key::Undo]);
    assert_eq!(image(&s, brick).0, "bricks.png", "undo brings the old image back");
    s.edit("tile", "3", None);
    assert_eq!(image(&s, brick).1, [3.0, 3.0], "a tile edit shows");
    keys(&mut s, vec![Key::Undo]);
    assert_eq!(image(&s, brick).1, [1.0, 1.0]);
}

#[test]
fn a_part_row_puts_the_keys_in_its_field_and_the_plus_adds_one_undoable_object() {
    let mut s = open("scenes/lights.scene");
    s.select("plate", false, false);
    keys(&mut s, vec![]);
    let solid =
        s.tree.iter().position(|r| r.key.starts_with("part plate") && r.label == "solid").expect("plate's parts show");
    s.pick_row(solid, false, false);
    let focused = s.state.focused(&s.ui).map(|f| s.ui.nodes[f].path.clone());
    let row = s.props.iter().position(|r| r.keyword == "solid").unwrap() + 1;
    assert_eq!(focused, Some(format!("pane_properties/plist/prow@{row}/fields/f1/v1")));
    let before = s.doc.file.objects.len();
    s.add_object();
    assert_eq!((s.doc.file.objects.len(), s.selected.clone()), (before + 1, vec!["object 1".to_string()]));
    keys(&mut s, vec![Key::Escape]);
    keys(&mut s, vec![Key::Undo]);
    assert_eq!(s.doc.file.objects.len(), before, "one undo takes it back");
}

#[test]
fn a_game_in_a_separate_window_takes_its_own_keys_and_stop_ends_it() {
    let mut s = open("scenes/lights.scene");
    s.prefs.play_in = super::prefs::PlayIn::Separate;
    let (view, before) = (s.camera.position, s.doc.file.to_text());
    keys(&mut s, vec![Key::Play]);
    assert!(s.separate());
    assert_eq!(super::look::view_camera(&s).position, view, "the studio's view keeps the edit camera");
    assert_eq!(s.panes()[0].camera.position, view);
    let player = |s: &Studio| s.game_panes()[0].camera.position;
    let walk = Input { held: super::input::W, ..Input::default() };
    let start = player(&s);
    for _ in 0..30 {
        s.play_input = Some(super::look::game_input(&walk, false, false, 1.0));
        s.step(&Input::default());
    }
    let walked = player(&s);
    assert!((walked - start).length() > 0.5, "W in the game's window walks: {start:?} to {walked:?}");
    // The studio's own keys are the studio's: they don't walk the player (once it has come to rest).
    for _ in 0..60 {
        s.step(&Input::default());
    }
    let walked = player(&s);
    for _ in 0..30 {
        s.step(&walk);
    }
    let still = player(&s);
    assert!((still.x - walked.x).abs() + (still.z - walked.z).abs() < 0.01, "{walked:?} to {still:?}");
    keys(&mut s, vec![Key::Stop]);
    assert!(!s.separate() && s.playing.is_none());
    assert_eq!(s.doc.file.to_text(), before, "playing changed nothing in the file");
}

#[test]
fn a_finish_edit_on_an_object_with_old_lines_converts_them_in_one_edit() {
    let mut s = open("scenes/lights.scene");
    s.doc.set("table", "shiny", "1 8", None).unwrap();
    s.doc.set("table", "reflect", "0.2", None).unwrap();
    let before = s.doc.file.to_text();
    s.edit_object("table", "roughness", "0.3", None);
    let line = |s: &Studio, k: &str| s.doc.line("table", k);
    assert_eq!(line(&s, "roughness").as_deref(), Some("0.3"));
    let (_, refl) = lumel::scene::legacy_shiny(1.0, 8.0);
    let refl = refl.max(lumel::scene::legacy_reflect(0.2));
    assert_eq!(line(&s, "reflectance"), Some(super::rows::short(refl)), "the other number keeps its look");
    assert_eq!((line(&s, "shiny"), line(&s, "reflect")), (None, None), "the old lines go");
    s.doc.undo();
    assert_eq!(s.doc.file.to_text(), before, "one undo step");
}
