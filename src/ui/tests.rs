//! Tests of UI files (round trips, every problem kind with its line and
//! fix) and of the running UI in the step (focus, routing, actions, pause,
//! the same steps giving the same state).

use super::*;
use crate::control::{Input, Key, Player, Toggle, UiKey};
use crate::game::Game;
use crate::render::RenderSettings;

/// Every keyword, comments, and three levels of nesting, in the fixed order.
const EXAMPLE: &str = "# the start menu
lumel ui 1  # version
font body fonts/body.ttf
font title fonts/title.ttf

screen menu
  anchor center 0 -40
  width 640
  height 520
  min-width 600
  min-height 400
  scale width
  input ui
  pause on
  shown
  back quit
  layout column
  padding 32 48
  gap 16
  align stretch
  color 0 0 0 0.6
  text-color 1 1 0.9
  font body
  size 40
  text menu/title
    height 80
    align center
    font title
    size 64
    label \"My Game #1\"
  panel menu/list
    layout column
    padding 1 2 3 4
    gap 12
    share whole
    grow 1
    # the first button
    button menu/list/play
      color 0.1 0.1 0.1
      focus-color 1 0.8 0.2
      label \"Play\"
      press hide menu
      press show hud
      down options
    button menu/list/options
      label \"Text {text_size}\"
      press text-size +25
      up play
      left play
      right menu/list/play
  image menu/logo
    width 64
    height 64
    file logo.png

screen hud
  anchor top-left 20 20
  shown
  back show menu
  text hud/score
    font body
    label \"Score: {score}  {time}  {coins_left} {fps}\"

# the end
";

fn parsed(text: &str) -> UiFile {
    let (file, problems) = parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    file
}

#[test]
fn a_formatted_file_reads_back_to_the_same_bytes() {
    let file = parsed(EXAMPLE);
    assert_eq!(file.to_text(), EXAMPLE);
    assert_eq!(parse(&file.to_text()).0, file);
    assert_eq!(file.elements.len(), 8);
    assert_eq!(file.elements[3].path, "menu/list/play");
    assert_eq!((file.elements[3].name(), file.elements[3].screen(), file.elements[3].depth()), ("play", "menu", 2));
}

#[test]
fn format_puts_lines_in_order_and_indents_by_depth() {
    let messy = "lumel ui 1\nscreen s\nshown\nanchor top\nbutton s/b\npress quit\nlabel \"x\"   # hi\nfont f\n\
        press restart\n";
    let messy = messy.replace("lumel ui 1\n", "lumel ui 1\nfont f f.ttf\n");
    let file = parsed(&messy);
    assert_eq!(
        file.to_text(),
        "lumel ui 1\nfont f f.ttf\n\nscreen s\n  anchor top\n  shown\n  button s/b\n    font f\n    \
         label \"x\"  # hi\n    press quit\n    press restart\n"
    );
}

#[test]
fn every_problem_names_its_line_kind_and_fix() {
    let head = "lumel ui 1\nfont f f.ttf\n";
    for (body, line, kind) in [
        ("screen s\n  wobble 3\n", 4, "unknown_property"),
        ("screen s\nbutton s/b\n  press jump\n", 5, "unknown_action"),
        ("screen s\ntext s/t\n  font f\n  label \"{lives left}\"\n", 6, "unknown_value"),
        ("screen s\ntext s/t\n  font f\n  label \"{score\"\n", 6, "syntax"),
        ("screen s\npanel s/a\npanel s/a\n", 5, "duplicate_name"),
        ("screen s\npanel s/a\npanel s/b\npanel s/b/a\n", 6, "duplicate_name"),
        ("screen s\nbutton s/b\n  down c\n", 5, "bad_neighbour"),
        ("screen s\ntext s/t\nbutton s/b\n  down t\n", 6, "bad_neighbour"),
        ("screen s\ntext s/t\n  label \"hi\"\n", 4, "no_font"),
        ("screen s\ntext s/t\n  font g\n", 5, "unknown_font"),
        ("screen s\npanel s/a/b\n", 4, "bad_parent"),
        ("screen s\ntext s/t\ntext s/t/u\n", 5, "bad_parent"),
        ("screen s\nbutton s/b\n  anchor top\n", 5, "wrong_kind"),
        ("screen s\n  width 3\n  width 4\n", 5, "duplicate_property"),
        ("screen s\n  color 2 0 0\n", 4, "out_of_range"),
        ("screen s\nbutton s/b\n  press text-size 300\n", 5, "out_of_range"),
        ("screen a/b\n", 3, "syntax"),
        ("button b\n", 3, "syntax"),
        ("screen s\n  width \"9\"\n", 4, "syntax"),
        ("screen s\ntext s/t\n  label \"a\n", 5, "syntax"),
        ("font f f.ttf\n", 3, "duplicate_name"),
        ("screen s\nbutton s/b\nscreen t\nbutton t/c\n  up s/b\n", 7, "bad_neighbour"),
    ] {
        let text = format!("{head}{body}");
        let (_, problems) = parse(&text);
        let p = problems.iter().find(|p| p.kind == kind).unwrap_or_else(|| panic!("{kind} in {body:?}: {problems:?}"));
        assert_eq!(p.line, line, "{kind}: {p:?}");
        assert!(p.error && !p.fix.is_empty(), "{p:?}");
    }
    let (_, problems) = parse("lumel ui 1\nscreen s\nbutton s/b\n  press show elsewhere\n");
    assert_eq!((problems[0].kind, problems[0].error), ("unknown_screen", false), "it may be in another file");
    let (_, problems) = parse("lumel scene 1\n");
    assert_eq!(problems[0].kind, "syntax");
    let (_, problems) = parse("lumel ui 2\n");
    assert_eq!(problems[0].kind, "version");
}

#[test]
fn files_on_disk_and_across_files_are_checked() {
    let dir = std::env::temp_dir().join(format!("lumel-ui-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy("scenes/fonts/strokes.ttf", dir.join("ok.ttf")).unwrap();
    std::fs::write(dir.join("empty.ttf"), b"").unwrap();
    let text = "lumel ui 1\nfont a ok.ttf\nfont b empty.ttf\nfont c gone.ttf\nscreen s\nimage s/i\n  file no.png\n\
        button s/b\n  press scene nowhere.scene\n";
    let path = dir.join("a.ui");
    std::fs::write(&path, text).unwrap();
    let (_, problems) = read(path.to_str().unwrap()).unwrap();
    let kinds: Vec<(usize, &str, bool)> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(
        kinds,
        [(3, "missing_font", true), (4, "missing_font", true), (7, "missing_image", false), (9, "missing_scene", true)]
    );
    assert!(problems[1].what.contains("gone.ttf"), "{}", problems[1].what);

    let hud = dir.join("hud.ui");
    std::fs::write(&hud, "lumel ui 1\nscreen hud\n  back show pause\n").unwrap();
    let paths = [hud.to_str().unwrap().to_string()];
    let err = Ui::read(&paths).unwrap_err();
    assert!(err.contains("names the screen 'pause', but no UI file of the game has it"), "{err}");
    let menu = dir.join("menu.ui");
    std::fs::write(&menu, "lumel ui 1\nscreen pause\n").unwrap();
    let both = [paths[0].clone(), menu.to_str().unwrap().to_string()];
    assert!(Ui::read(&both).is_ok(), "the screen is in the other file");
    std::fs::write(&menu, "lumel ui 1\nscreen pause\nscreen hud\n").unwrap();
    assert!(Ui::read(&both).unwrap_err().contains("the screen 'hud' is also in"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 3x2 grid of buttons and a pause screen over a HUD.
const MENU: &str = "lumel ui 1\nfont f f.ttf\n\
screen hud\n  shown\n  back show pause\n  font f\ntext hud/score\n  label \"Score: {score}\"\n\
screen pause\n  input ui\n  pause on\n  width 600\n  height 400\n  layout column\n  gap 10\n  font f\n\
panel pause/top\n  layout row\n  gap 10\n  grow 1\nbutton pause/a\n  label \"A\"\n  grow 1\n  press back\n\
button pause/b\n  label \"B\"\n  grow 1\nbutton pause/c\n  label \"C\"\n  grow 1\n  down a\n\
panel pause/low\n  layout row\n  gap 10\n  grow 1\nbutton pause/d\n  label \"D\"\n  grow 1\n\
button pause/e\n  label \"E\"\n  grow 1\n  press text-size +60\nbutton pause/f\n  label \"F\"\n  grow 1\n  press restart\n";

fn grid() -> (Ui, UiState) {
    let menu = MENU
        .replace("button pause/a", "button pause/top/a")
        .replace("button pause/b", "button pause/top/b")
        .replace("button pause/c", "button pause/top/c")
        .replace("button pause/d", "button pause/low/d")
        .replace("button pause/e", "button pause/low/e")
        .replace("button pause/f", "button pause/low/f");
    let ui = Ui::build(&[("m.ui".into(), parsed(&menu))]);
    let state = UiState::start(&ui);
    (ui, state)
}

fn world() -> (Game, Player) {
    let scene_file = crate::scene_file::parse(
        "lumel scene 1\nstart 0 1 6 0 0\nobject coin\n  shape box\n  at 0 1 4\n  collectible\n",
    )
    .0;
    let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    (game, Player::new(scene_file.start_camera(), 0.0, false))
}

fn step(ui: &Ui, state: &mut UiState, world: &mut (Game, Player), input: Input) -> Stepped {
    advance(ui, state, &mut world.1, &mut world.0, &input, &mut RenderSettings::default())
}

fn focus(ui: &Ui, state: &UiState) -> String {
    state.focused(ui).map_or("none".into(), |f| ui.nodes[f].path.clone())
}

#[test]
fn a_scripts_action_runs_and_one_naming_no_screen_says_so() {
    let (ui, mut state) = grid();
    let mut out = Stepped::default();
    run_action(&ui, &mut state, &Action::Show("pause".into()), &mut out).unwrap();
    assert_eq!(out.ui, ["show pause"]);
    let err = run_action(&ui, &mut state, &Action::Toggle("paus".into()), &mut out).unwrap_err();
    assert_eq!(err, "the UI has no screen 'paus'");
    focus_path(&ui, &mut state, "pause/top/b", &mut out).unwrap();
    assert_eq!(focus(&ui, &state), "pause/top/b");
    assert!(focus_path(&ui, &mut state, "pause/nope", &mut out).is_err());
}

#[test]
fn escape_opens_the_pause_screen_which_stops_the_game_and_takes_the_keys() {
    let (ui, mut state) = grid();
    let mut w = world();
    assert_eq!((state.stack.clone(), focus(&ui, &state)), (vec![0], "none".into()), "only the HUD");
    step(&ui, &mut state, &mut w, Input::default().hold(Key::W));
    let moved = w.1.camera.position;
    assert!(moved.z < 6.0, "the HUD lets the game move");
    let s = step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    assert_eq!(s.ui, ["show pause"]);
    assert_eq!(focus(&ui, &state), "pause/top/a", "its first button");
    let steps = w.0.steps();
    step(&ui, &mut state, &mut w, Input::default().hold(Key::W));
    assert_eq!((w.1.camera.position, w.0.steps()), (moved, steps), "paused: nothing moves");
    // Enter on A runs `back`: the pause screen hides and the game runs again.
    let s = step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Accept));
    assert_eq!(s.ui, ["pressed pause/top/a", "hide pause"]);
    assert!(!state.pauses(&ui) && state.stack == [0]);
}

#[test]
fn focus_moves_to_the_nearest_button_that_way_unless_a_neighbour_says() {
    let (ui, mut state) = grid();
    let mut w = world();
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    let mut go = |key| {
        step(&ui, &mut state, &mut w, Input::default().press_ui(key));
        focus(&ui, &state)
    };
    assert_eq!(go(UiKey::Right), "pause/top/b");
    assert_eq!(go(UiKey::Down), "pause/low/e", "straight below");
    assert_eq!(go(UiKey::Down), "pause/low/e", "nothing further: it stays");
    assert_eq!(go(UiKey::Right), "pause/low/f");
    assert_eq!(go(UiKey::Up), "pause/top/c");
    assert_eq!(go(UiKey::Down), "pause/top/a", "c's down line names a");
    assert_eq!(go(UiKey::Left), "pause/top/a", "nothing to the left");
}

#[test]
fn a_focusable_panel_takes_the_arrows_like_a_button_and_enter_runs_its_submit() {
    // Two wide cards in a row, and a small button above-left of the second one, nearer
    // to its middle than the first card's: the arrows go to the card in line first.
    let text = "lumel ui 1\nscreen s\n  anchor top-left\n  input ui\n  shown\npanel s/bar\n  layout row\n  \
        padding 0 0 0 500\nbutton s/bar/find\n  width 100\n  height 20\npanel s/row\n  layout row\n  \
        gap 8\npanel s/row/one\n  focusable on\n  width 600\n  height 100\n  on submit show other\n\
        panel s/row/two\n  focusable on\n  width 600\n  height 100\nscreen other\n";
    let ui = Ui::build(&[("f.ui".into(), parsed(text))]);
    let mut state = UiState::start(&ui);
    let mut w = world();
    assert_eq!(focus(&ui, &state), "s/bar/find", "the first that takes focus");
    let mut go = |key| {
        let s = step(&ui, &mut state, &mut w, Input::default().press_ui(key));
        (focus(&ui, &state), s.ui)
    };
    assert_eq!(go(UiKey::Down).0, "s/row/one");
    assert_eq!(go(UiKey::Right).0, "s/row/two");
    assert_eq!(go(UiKey::Left).0, "s/row/one", "the card in line, not the nearer button above");
    let (_, said) = go(UiKey::Accept);
    assert_eq!(said, ["pressed s/row/one", "submit s/row/one", "show other"]);
}

#[test]
fn actions_change_the_text_size_and_ask_for_a_restart() {
    let (ui, mut state) = grid();
    let mut w = world();
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    let input = |k| Input::default().press_ui(k);
    for k in [UiKey::Down, UiKey::Right, UiKey::Accept, UiKey::Accept] {
        step(&ui, &mut state, &mut w, input(k));
    }
    assert_eq!((focus(&ui, &state), state.text_size), ("pause/low/e".into(), 200), "clamped at 200");
    let s = step(&ui, &mut state, &mut w, input(UiKey::Left).press_ui(UiKey::Accept));
    assert_eq!(s.ui, ["focus pause/low/d", "pressed pause/low/d"], "moving runs before pressing");
    step(&ui, &mut state, &mut w, input(UiKey::Right));
    step(&ui, &mut state, &mut w, input(UiKey::Right));
    let s = step(&ui, &mut state, &mut w, input(UiKey::Accept));
    assert_eq!(s.requests, [Request::Restart]);
    assert_eq!(state.stack, [0], "restart resumes: the pause screen hides");
}

#[test]
fn the_mouse_focuses_what_it_is_over_and_a_click_presses_it() {
    let (ui, mut state) = grid();
    let mut w = world();
    state.size = (1280, 720);
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    let laid = layout::layout(&ui, &state, state.size, &Values::default());
    let [x0, y0, x1, y1] = laid[ui.find("pause/low/f").unwrap()].rect;
    let pointing = |at: [i16; 2]| {
        let mut input = Input::default();
        input.pointer = Some(at);
        input
    };
    let over = pointing([((x0 + x1) / 2) as i16, ((y0 + y1) / 2) as i16]);
    step(&ui, &mut state, &mut w, over);
    assert_eq!(focus(&ui, &state), "pause/low/f");
    let s = step(&ui, &mut state, &mut w, over.press_ui(UiKey::Click));
    assert_eq!(s.requests, [Request::Restart]);
    let nowhere = pointing([0, 0]).press_ui(UiKey::Click);
    assert!(step(&ui, &mut state, &mut w, nowhere).ui.is_empty(), "the HUD takes no clicks");
}

#[test]
fn the_state_writes_and_reads_back_and_the_same_steps_give_the_same_state() {
    let (ui, mut state) = grid();
    let mut w = world();
    let keys = [UiKey::Back, UiKey::Right, UiKey::Down, UiKey::Accept, UiKey::Left];
    let mut states = Vec::new();
    for k in keys {
        step(&ui, &mut state, &mut w, Input::default().press_ui(k));
        states.push(state.clone());
        let back = UiState::from_words(&ui, &state.to_words(&ui)).unwrap();
        assert_eq!(back, state, "{}", state.to_words(&ui));
    }
    assert_eq!(state.to_words(&ui), "160 running 1920x1080 hud pause:d");
    let (ui2, mut again) = grid();
    let mut w2 = world();
    for (k, wanted) in keys.into_iter().zip(&states) {
        step(&ui2, &mut again, &mut w2, Input::default().press_ui(k));
        assert_eq!(&again, wanted);
    }
    assert!(UiState::from_words(&ui, "100 running 10x10 nowhere").unwrap_err().contains("'nowhere'"));
}

#[test]
fn input_both_lets_the_game_keep_every_key_but_the_arrows() {
    let text = "lumel ui 1\nscreen side\n  input both\n  shown\nbutton side/a\nbutton side/b\n";
    let ui = Ui::build(&[("s.ui".into(), parsed(text))]);
    let mut state = UiState::start(&ui);
    let mut w = world();
    let yaw = w.1.camera.yaw;
    step(&ui, &mut state, &mut w, Input::default().hold(Key::W).hold(Key::Left).press_ui(UiKey::Down));
    assert!(w.1.camera.position.z < 6.0, "W still moves");
    assert_eq!(w.1.camera.yaw, yaw, "the held arrow stopped at the menu");
    assert_eq!(focus(&ui, &state), "side/b");
}

#[test]
fn a_held_key_that_pressed_a_button_stays_away_from_the_game_until_let_go() {
    let (ui, mut state) = grid();
    let mut w = world();
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    // Space down: presses A (`back`), the pause screen hides, the game runs again.
    let space = Input::default().hold(Key::Space);
    let s = step(&ui, &mut state, &mut w, space.press_ui(UiKey::Accept));
    assert_eq!(s.ui, ["pressed pause/top/a", "hide pause"]);
    let y = w.1.camera.position.y;
    assert!(state.to_words(&ui).contains(" taken=Space "), "{}", state.to_words(&ui));
    assert_eq!(UiState::from_words(&ui, &state.to_words(&ui)).unwrap(), state);
    for _ in 0..6 {
        step(&ui, &mut state, &mut w, space);
    }
    assert_eq!(w.1.camera.position.y, y, "the same Space still held: flying up would be a second use of it");
    step(&ui, &mut state, &mut w, Input::default());
    step(&ui, &mut state, &mut w, space);
    assert!(w.1.camera.position.y > y, "let go and pressed again, it is the game's");
}

#[test]
fn input_ui_keeps_the_toggle_keys_from_the_game_too() {
    // A menu that takes the keys but doesn't pause, so the game steps.
    let text = "lumel ui 1\nscreen side\n  input ui\n  shown\nbutton side/a\n";
    let ui = Ui::build(&[("s.ui".into(), parsed(text))]);
    let mut state = UiState::start(&ui);
    let mut w = world();
    let mode = w.1.mode;
    let mut settings = RenderSettings::default();
    let input = Input::default().press(Toggle::Mode).press(Toggle::Shadows);
    advance(&ui, &mut state, &mut w.1, &mut w.0, &input, &mut settings);
    assert_eq!((w.1.mode, settings.shadows), (mode, RenderSettings::default().shadows), "G and F stop at the menu");
}

#[test]
fn a_resize_is_a_step_event_and_clicks_land_at_the_new_size() {
    let (ui, mut state) = grid();
    let mut w = world();
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Back));
    let mut input = Input::default();
    input.resize = Some([640, 360]);
    let small = UiState { size: (640, 360), ..state.clone() };
    let laid = layout::layout(&ui, &small, small.size, &Values::default());
    let [x0, y0, x1, y1] = laid[ui.find("pause/low/f").unwrap()].rect;
    input.pointer = Some([((x0 + x1) / 2) as i16, ((y0 + y1) / 2) as i16]);
    let s = step(&ui, &mut state, &mut w, input.press_ui(UiKey::Click));
    assert_eq!((state.size, s.requests), ((640, 360), vec![Request::Restart]));
}

#[test]
fn a_new_dpi_is_a_step_event_kept_in_the_ui_state_words() {
    let text = "lumel ui 1\nscreen s\n  anchor top-left\n  width 200\n  height 100\n  scale dpi\n  shown\n";
    let ui = Ui::build(&[("s.ui".into(), parsed(text))]);
    let mut state = UiState::start(&ui);
    let mut input = Input::default();
    input.dpi = Some(120);
    step(&ui, &mut state, &mut world(), input);
    assert_eq!(state.dpi, 120);
    assert_eq!(layout::layout(&ui, &state, (1280, 720), &Values::default())[0].rect, [0, 0, 250, 125]);
    let words = state.to_words(&ui);
    assert!(words.contains("dpi=120"), "{words}");
    assert_eq!(UiState::from_words(&ui, &words).unwrap().dpi, 120, "a recording starts at the DPI it was made at");
    assert!(UiState::from_words(&ui, "100 running 1920x1080 dpi=7").is_err());
}

#[test]
fn the_frame_rate_never_moves_what_the_mouse_hits() {
    let text = "lumel ui 1\nfont f f.ttf\nscreen s\n  layout row\n  input ui\n  shown\n  font f\ntext s/fps\n  \
        label \"{fps} FPS\"\nbutton s/b\n  label \"Go\"\n";
    let ui = Ui::build(&[("s.ui".into(), parsed(text))]);
    let state = UiState::start(&ui);
    let at = |fps| layout::layout(&ui, &state, (1280, 720), &Values { fps, ..Values::default() });
    let rects = |laid: Vec<Laid>| laid.iter().map(|l| l.rect).collect::<Vec<_>>();
    assert_eq!(rects(at(0)), rects(at(1234)), "the step lays out with no frame rate, the window with one");
    assert_eq!(at(1234)[1].text.as_deref(), Some("1234 FPS"), "it still shows the real one");
}

#[test]
fn a_scene_a_button_loads_is_in_the_fingerprint() {
    let dir = std::env::temp_dir().join(format!("lumel-ui-next-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.ui"), "lumel ui 1\nscreen s\nbutton s/b\n  press scene two.scene\n").unwrap();
    std::fs::write(dir.join("two.scene"), "lumel scene 1\n").unwrap();
    let scene_file = crate::scene_file::parse("lumel scene 1\nui m.ui\n").0;
    let print = || scene_fingerprint(&scene_file, &dir, &Default::default());
    let before = print();
    std::fs::write(dir.join("two.scene"), "lumel scene 1\nstart 0 2 0 0 0\n").unwrap();
    let after = print();
    let _ = std::fs::remove_dir_all(&dir);
    assert_ne!(before, after, "a replay would switch to a changed scene unwarned");
}

#[test]
fn a_still_menu_lays_out_each_label_once_over_many_frames() {
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    state.size = (1280, 720);
    let labels = ui.nodes.iter().filter(|n| n.label.is_some()).count();
    let values = Values { score: 2, steps: 600, coins_left: 1, fps: 60, ..Values::default() };
    let first = frame(&ui, &state, &layout::layout(&ui, &state, state.size, &values));
    let made = ui.blocks.made();
    assert!(made > 0 && made as usize <= labels + 1, "{made} layouts for {labels} labels (+1: {{fps}} sizes as 999)");
    for _ in 0..200 {
        let again = frame(&ui, &state, &layout::layout(&ui, &state, state.size, &values));
        assert_eq!(again.parts.len(), first.parts.len());
    }
    assert_eq!(ui.blocks.made(), made, "200 more frames of the same menu lay nothing out again");
    let later = Values { steps: 660, ..values.clone() };
    layout::layout(&ui, &state, state.size, &later);
    assert_eq!(ui.blocks.made(), made + 1, "a second later only the time's label changes");
}

#[test]
fn a_resize_step_keeps_the_size_even_with_no_screens() {
    let ui = Ui::default();
    let mut state = UiState::start(&ui);
    let mut input = Input::default();
    input.resize = Some([2560, 1440]);
    step(&ui, &mut state, &mut world(), input);
    assert_eq!(state.size, (2560, 1440), "a UI that a reload brings lays out at the real size");
}

#[test]
fn no_ui_is_exactly_the_game_step() {
    let ui = Ui::default();
    let mut state = UiState::start(&ui);
    let (mut a, mut b) = (world(), world());
    let input = Input::default().hold(Key::W).press_ui(UiKey::Back);
    for _ in 0..30 {
        let s = step(&ui, &mut state, &mut a, input);
        let events = crate::game::advance(&mut b.1, &mut b.0, &input, &mut RenderSettings::default());
        assert_eq!(s.events, events);
    }
    assert_eq!((a.0.summary(), a.1), (b.0.summary(), b.1));
}

#[test]
fn a_bound_key_opens_a_menu_and_closes_it_while_the_menu_has_the_keys() {
    let (ui, mut state) = grid();
    let scene_file = crate::scene_file::parse(
        "lumel scene 1\nstart 0 1 6 0 0\nbind tab toggle pause\nbind e set camera c fov 30\n\
         camera c\n  mode first-person\nobject coin\n  shape box\n  at 0 1 4\n",
    )
    .0;
    let mut w = (
        Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap(),
        Player::new(scene_file.start_camera(), 0.0, false),
    );
    let tab = crate::control::bind::Button::from_name("tab").unwrap().bit();
    let e = crate::control::bind::Button::from_name("e").unwrap().bit();
    let pressing = |bits: u64| {
        let mut input = Input::default();
        input.bound_down = bits;
        input
    };
    let s = step(&ui, &mut state, &mut w, pressing(tab));
    assert_eq!(s.ui, ["show pause"]);
    // The pause screen takes every key: E's camera command waits, Tab still closes it.
    let s = step(&ui, &mut state, &mut w, pressing(tab | e));
    assert_eq!(s.ui, ["hide pause"]);
    let fov = |w: &(Game, Player)| w.0.cameras().unwrap().value("c", crate::control::command::CameraValue::Fov);
    assert_eq!(fov(&w), Some(crate::control::command::Value::numbers(&[60.0])));
    step(&ui, &mut state, &mut w, pressing(e));
    assert_eq!(fov(&w), Some(crate::control::command::Value::numbers(&[30.0])), "the menu is gone");
}

#[test]
fn every_ui_action_a_scene_may_bind_is_one_the_ui_knows() {
    for word in crate::control::bind::UI_ACTIONS {
        let kind = read_action(&[word]).err().map(|(kind, _, _)| kind);
        assert_ne!(kind, Some("unknown_action"), "{word}");
    }
    assert_eq!(read_action(&["jump"]).unwrap_err().0, "unknown_action");
    let (kind, what, fix) = read_action(&["level", "next.scene"]).unwrap_err();
    assert_eq!((kind, what.as_str()), ("syntax", "levels are now scenes: this action is scene FILE"));
    assert_eq!(fix, "write it as scene FILE.scene");
    let set = read_action(&["set", "camera", "follow", "fov", "40", "0.5"]).unwrap();
    assert_eq!(set.to_string(), "set camera follow fov 40 0.5", "a UI button runs game commands too");
    for words in
        [&["spawn", "crate", "at", "0", "1", "0"][..], &["set", "object", "door", "visible", "off"], &["emit", "go"]]
    {
        assert_eq!(read_action(words).unwrap().to_string(), words.join(" "), "object commands too");
    }
}
