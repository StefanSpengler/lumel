//! Tests of the look lines: they read, write back byte for byte, refuse bad
//! values with a fix, and turn an element into shapes and groups only when used.

use crate::ui::{parse, Part, Ui, UiState, Values};

const LOOKS: &str = "lumel ui 1

screen s
  anchor top-left
  width 400
  height 300
  color 0 0 0 0.5
  gradient 90
  stop 0 1 0 0
  stop 1 0 0 1 0.5
  radius 1 2 3 4
  border 2 1 1 1 0.2
  border-top 3 1 0 0
  border-left 1.5 0 1 0
  shadow 0 2 8 0 0 0 0 0.35
  inner-shadow -1 1 4 -2 1 1 1
  opacity 0.75
  clip on
  line-height 18
  letter-spacing -0.5
  image s/pic
    file pic.png
    fit cover
    tint 1 0.5 0.5 0.5
    slice 4 8
";

#[test]
fn every_look_line_reads_and_writes_back_the_same() {
    let (file, problems) = parse(LOOKS);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(file.to_text(), LOOKS);
}

#[test]
fn bad_look_lines_say_what_and_how_to_fix_it() {
    for (line, kind, fix) in [
        ("radius -1", "out_of_range", "0 to 1024"),
        ("radius 1 2", "syntax", "radius R or"),
        ("border 1", "syntax", "border WIDTH R G B"),
        ("shadow 0 0 500 0 0 0 0", "out_of_range", "0 to 400"),
        ("opacity 2", "out_of_range", "0 to 1"),
        ("clip maybe", "syntax", "clip on or clip off"),
        ("gradient 90", "gradient_stops", "2 to 8"),
        ("stop 0 1 1 1", "lonely_stop", "gradient ANGLE"),
        ("fit cover", "wrong_kind", "image"),
        ("wrap on", "wrong_kind", "text or button"),
    ] {
        let (_, problems) = parse(&format!("lumel ui 1\nscreen s\n{line}\n"));
        let p = problems.iter().find(|p| p.error).unwrap_or_else(|| panic!("{line}: no error"));
        assert_eq!(p.kind, kind, "{line}: {p:?}");
        assert!(p.fix.contains(fix) || p.what.contains(fix), "{line}: {p:?}");
        assert_eq!(p.line, 3, "{line}: the line is named");
    }
    let nine = (0..9).map(|i| format!("stop {} 1 1 1\n", i as f32 / 8.0)).collect::<String>();
    let (_, problems) = parse(&format!("lumel ui 1\nscreen s\ngradient 0\n{nine}"));
    assert!(problems.iter().any(|p| p.kind == "gradient_stops"), "{problems:?}");
}

#[test]
fn a_code_point_in_a_label_is_that_glyph_and_a_bad_one_is_an_error() {
    use crate::ui::props::characters;
    assert_eq!(characters("{U+2713} Saved {U+1F600}{score}"), "\u{2713} Saved \u{1F600}{score}");
    assert_eq!(characters("{U+zz} {U+"), "{U+zz} {U+", "not a code point: as written");
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  font f\n  shown\ntext s/t\n  label \"{U+41}{U+D800}\"\n";
    let (_, problems) = parse(text);
    assert!(problems.iter().any(|p| p.kind == "bad_character" && p.line == 7), "{problems:?}");
    // The glyph is laid out like any letter: "{U+41}" draws exactly as "A".
    let ui = |label: &str| {
        let (file, _) = parse(&text.replace("{U+41}{U+D800}", label));
        let ui = Ui::build(&[("t.ui".into(), file)]);
        let laid = crate::ui::layout(&ui, &UiState::start(&ui), (640, 360), &Values::default());
        laid[1].text.clone()
    };
    assert_eq!(ui("{U+41}"), ui("A"));
}

#[test]
fn check_names_the_svg_line_outside_the_subset() {
    let dir = std::env::temp_dir().join(format!("lumel-ui-svg-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bad.svg"), "<svg viewBox=\"0 0 4 4\">\n  <rect width=\"4\"/>\n</svg>\n").unwrap();
    std::fs::write(dir.join("good.svg"), "<svg viewBox=\"0 0 4 4\"><path d=\"M0 0h4v4z\"/></svg>").unwrap();
    let ui = dir.join("t.ui");
    std::fs::write(&ui, "lumel ui 1\nscreen s\nimage s/a\n  file bad.svg\nimage s/b\n  file good.svg\n").unwrap();
    let (_, problems) = crate::ui::read(ui.to_str().unwrap()).unwrap();
    let built = Ui::read(&[ui.to_string_lossy().into_owned()]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let p = &problems[0];
    assert!(p.error && p.kind == "bad_svg" && p.line == 4, "{p:?}");
    assert!(p.what.contains("bad.svg line 2") && p.what.contains("<rect>"), "{p:?}");
    assert!(built.is_err(), "a UI with a bad icon doesn't run");
}

fn frame_of(text: &str) -> crate::ui::Frame {
    let (file, problems) = parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let ui = Ui::build(&[("t.ui".into(), file)]);
    let state = UiState::start(&ui);
    let laid = crate::ui::layout(&ui, &state, (1920, 1080), &Values::default());
    crate::ui::frame(&ui, &state, &laid)
}

#[test]
fn only_elements_with_look_lines_become_shapes_or_groups() {
    let plain = "lumel ui 1\nscreen s\n  width 100\n  height 50\n  color 1 0 0\n  shown\npanel s/p\n  height 20\n  color 0 1 0\n";
    let frame = frame_of(plain);
    assert!(frame.parts.iter().all(|p| matches!(p, Part::Panels(_))), "plain stays rectangles");
    let shaped = frame_of(&plain.replace("  shown\n", "  radius 4\n  shown\n"));
    assert!(matches!(shaped.parts[0], Part::Shapes(_)), "{:?}", shaped.parts);
    let faded = frame_of(&plain.replace("  shown\n", "  opacity 0.5\n  shown\n"));
    let kinds: Vec<&str> = faded
        .parts
        .iter()
        .map(|p| match p {
            Part::Save(_) => "save",
            Part::Restore(_) => "restore",
            _ => "draw",
        })
        .collect();
    assert_eq!(kinds, ["save", "draw", "restore"], "the panel and its child fade as one");
    // A square clip cuts with rectangles alone; a rounded one also restores outside its corners.
    let square = frame_of(&plain.replace("  shown\n", "  clip on\n  shown\n"));
    assert!(square.parts.iter().all(|p| matches!(p, Part::Panels(_))));
    let round = frame_of(&plain.replace("  shown\n", "  clip on\n  radius 9\n  shown\n"));
    assert!(round.parts.iter().any(|p| matches!(p, Part::Restore(_))));
}

#[test]
fn opacity_fades_the_whole_group_like_one_layer() {
    // A white panel with an opaque black child at half opacity: the child
    // covers the panel inside the group, so its pixels are half black over
    // the picture, not black over half white.
    let text = "lumel ui 1\nscreen s\n  anchor top-left\n  width 20\n  height 20\n  color 1 1 1\n  opacity 0.5\n  \
                padding 5\n  shown\npanel s/c\n  height 10\n  color 0 0 0\n";
    let frame = frame_of(text);
    let mut px = vec![0x808080u32; 40 * 40];
    crate::ui::draw_frame(&frame, &mut px, 40, 40, &mut crate::text::Glyphs::default());
    assert_eq!(px[0], 0xc0c0c0, "white over grey at half: {:06x}", px[0]);
    assert_eq!(px[10 * 40 + 10], 0x404040, "black over grey at half: {:06x}", px[10 * 40 + 10]);
    assert_eq!(px[30 * 40 + 30], 0x808080, "outside: untouched");
}
