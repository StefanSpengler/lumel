//! States, live values, transitions, mouse events and layers: how they read,
//! what they change, and what a step reports.

use super::*;
use crate::control::{Input, Player, UiKey};
use crate::game::Game;
use crate::render::RenderSettings;
use crate::ui::{advance, layout, parse, Request, Stepped};

const CARD: &str = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  \
    shown\n  font f\npanel s/card\n  width 200\n  \
    height 100\n  color 0.1 0.1 0.1\n  hover color 0.3 0.3 0.3\n  pressed color 0.5 0.5 0.5\n  selected {pick}\n  \
    selected border 2 1 1 1\n  transition 1\n  on click show tip\n  on drag hide tip\n  on drop show tip\n\
    button s/card/b\n  label \"x\"\n  width {w}\n  disabled {off}\n  on right-click show tip\n\
    screen tip\n  anchor top-left\n  layer 5\n  input ui\npanel tip/p\n  width 10\n  height 10\n";

fn ui(text: &str) -> Ui {
    let (file, problems) = parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Ui::build(&[("t.ui".to_string(), file)])
}

fn world() -> (Game, Player) {
    let scene = crate::scene_file::parse("lumel scene 1\nstart 0 1 6 0 0\n").0;
    let game = Game::from_scene_file(&scene, std::path::Path::new(".")).unwrap();
    (game, Player::new(scene.start_camera(), 0.0, false))
}

fn step(ui: &Ui, state: &mut UiState, w: &mut (Game, Player), input: Input) -> Stepped {
    advance(ui, state, &mut w.1, &mut w.0, &input, &mut RenderSettings::default())
}

fn at(x: i16, y: i16) -> Input {
    let mut input = Input::default();
    input.pointer = Some([x, y]);
    input
}

fn values(named: &[(&str, &str)]) -> Values {
    let named = named.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    Values { named: std::rc::Rc::new(named), ..Values::default() }
}

#[test]
fn the_lines_read_write_back_and_say_what_is_wrong() {
    let (file, _) = parse(CARD);
    assert_eq!(parse(&file.to_text()).0.to_text(), file.to_text(), "a round trip");
    assert!(file.to_text().contains("  hover color 0.3 0.3 0.3\n") && file.to_text().contains("  width {w}\n"));
    for (bad, kind) in [
        ("hover press show tip", "not_stateful"),
        ("hover color 1 0 0\n  hover color 0 1 0", "duplicate_property"),
        ("hover color 2 0 0", "out_of_range"),
        ("width {w", "syntax"),
        ("width {w} 3", "syntax"),
        ("transition 99", "syntax"),
        ("transition 1 bouncy", "syntax"),
        ("on hover show tip", "syntax"),
        ("on click", "syntax"),
        ("layer 5", "wrong_kind"),
        ("selected maybe", "not_stateful"),
    ] {
        let text = format!("lumel ui 1\nscreen tip\npanel tip/p\n  {bad}\n");
        let (_, problems) = parse(&text);
        assert!(problems.iter().any(|p| p.error && p.kind == kind && p.line >= 4), "{bad}: {problems:?}");
    }
    // A state and a plain line of one keyword, and two states of one keyword, are fine.
    let ok = "lumel ui 1\nscreen tip\npanel tip/p\n  color 0 0 0\n  hover color 1 1 1\n  pressed color 1 0 0\n  \
        selected on\n  selected color 0 1 0\n  hover text-color 1 1 1\n";
    assert!(parse(ok).1.iter().all(|p| !p.error), "{:?}", parse(ok).1);
}

#[test]
fn states_and_live_values_change_any_line() {
    let ui = ui(CARD);
    let (card, b) = (ui.find("s/card").unwrap(), ui.find("s/card/b").unwrap());
    let mut state = UiState::start(&ui);
    let now = |state: &UiState, v: &Values| nodes(&ui, state, v);
    let none = values(&[]);
    assert_eq!(now(&state, &none)[card].as_ref().unwrap().color, Some([0.1, 0.1, 0.1, 1.0]), "as written");
    state.under = Some(b);
    assert_eq!(now(&state, &none)[card].as_ref().unwrap().color, Some([0.3, 0.3, 0.3, 1.0]), "hovering a child");
    state.down = Some((b, [0, 0], false));
    assert_eq!(now(&state, &none)[card].as_ref().unwrap().color, Some([0.5, 0.5, 0.5, 1.0]), "pressed wins: later");
    // Live: selected from a value; a width from a value, laid out.
    let v = values(&[("pick", "1"), ("w", "150")]);
    let card_now = now(&state, &v)[card].clone().unwrap();
    assert!(card_now.selected && card_now.look.border[0].0 == 2.0, "selected by a script's 1");
    let laid = layout(&ui, &state, (1920, 1080), &v);
    assert_eq!(laid[b].rect[2] - laid[b].rect[0], 150);
    let laid = layout(&ui, &state, (1920, 1080), &values(&[("w", "oops")]));
    assert!(laid[b].rect[2] - laid[b].rect[0] != 150, "a value that doesn't read does nothing");
    // Looks are kept between layouts only while the values they read stay the same.
    assert_eq!(layout(&ui, &state, (1920, 1080), &v)[b].rect[2] - laid[b].rect[0], 150, "the value again");
    assert!(!now(&state, &values(&[("pick", "0")]))[card].clone().unwrap().selected, "a changed value");
    assert!(now(&UiState::start(&ui), &v)[card].clone().unwrap().color == Some([0.1, 0.1, 0.1, 1.0]), "states");
    // A UI without these lines changes nothing at all.
    let plain = super::super::Ui::build(&[("p.ui".into(), parse("lumel ui 1\nscreen s\n  shown\n").0)]);
    assert!(nodes(&plain, &UiState::start(&plain), &none).iter().all(Option::is_none));
}

#[test]
fn a_transition_blends_in_ui_steps_and_turns_back_from_where_it_got_to() {
    let ui = ui(CARD);
    let card = ui.find("s/card").unwrap();
    let mut state = UiState::start(&ui);
    let v = values(&[]);
    let red = |state: &UiState| nodes(&ui, state, &v)[card].as_ref().unwrap().color.unwrap()[0];
    step_blends(&ui, &mut state, &v);
    assert_eq!(red(&state), 0.1);
    state.under = Some(card);
    step_blends(&ui, &mut state, &v);
    state.steps += 30; // half of 1 second
    assert!((red(&state) - 0.2).abs() < 1e-6, "half way: {}", red(&state));
    state.under = None;
    step_blends(&ui, &mut state, &v);
    assert!((red(&state) - 0.2).abs() < 1e-6, "back from half way, no jump: {}", red(&state));
    state.steps += 30;
    assert!((red(&state) - 0.15).abs() < 1e-6, "a new blend from 0.2: half way home: {}", red(&state));
    state.steps += 100;
    assert_eq!(red(&state), 0.1);
    // An uneven ease and a third state mid-blend: never a jump at the change.
    let ui = super::super::Ui::build(&[("e.ui".into(), parse(&CARD.replace("transition 1", "transition 1 in")).0)]);
    let mut state = UiState::start(&ui);
    let red = |state: &UiState| nodes(&ui, state, &v)[card].as_ref().unwrap().color.unwrap()[0];
    step_blends(&ui, &mut state, &v);
    for (under, down) in [(Some(card), None), (None, None), (Some(card), Some((card, [0, 0], false)))] {
        state.steps += 30;
        let before = red(&state);
        (state.under, state.down) = (under, down);
        step_blends(&ui, &mut state, &v);
        assert!((red(&state) - before).abs() < 1e-6, "{before} then {}", red(&state));
    }
}

#[test]
fn a_window_scrolls_the_whole_list_with_only_its_pool_built() {
    let ui = ui("lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  \
         font f\npanel s/list\n  width 200\n  height 100\n  scroll on\n  repeat items 6\n  window {total} 20\n\
         text s/list/row\n  height 20\n  label \"{item}\"\n");
    let list = ui.find("s/list").unwrap();
    assert_eq!(ui.nodes.iter().filter(|n| n.path.starts_with("s/list/row@")).count(), 6, "the pool only");
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    let mut w = world();
    let items: Vec<crate::script::Value> = (1..=6).map(|k| crate::script::Value::text(&format!("{k}"))).collect();
    w.0.set_value("items", crate::script::Value::list(items)).unwrap();
    w.0.set_value("total", crate::script::Value::Num(5000.0)).unwrap();
    let laid = |state: &UiState, w: &(Game, Player)| layout(&ui, state, (1920, 1080), &Values::of(&w.0));
    assert_eq!(laid(&state, &w)[list].scroll_max, 5000.0 * 20.0 - 100.0, "scrolls the whole length");
    let mut wheel = at(50, 50);
    wheel.wheel = -1;
    step(&ui, &mut state, &mut w, wheel);
    let row1 = ui.find("s/list/row@1").unwrap();
    let laid_now = laid(&state, &w);
    assert_eq!(laid_now[list].scrolled, 48.0);
    assert_eq!(laid_now[row1].rect[1], -8, "the pool sits 8 px into the third row");
    let first = w.0.value("items_first").cloned();
    assert!(matches!(first, Some(crate::script::Value::Num(n)) if n == 2.0), "two rows passed: {first:?}");
    // Past the end it stops at the last rows.
    for _ in 0..3000 {
        step(&ui, &mut state, &mut w, wheel);
    }
    let firsts = crate::ui::window_firsts(&ui, &laid(&state, &w));
    assert_eq!(firsts, vec![("items_first".to_string(), 4995), ("items_below".to_string(), 0)]);
}

#[test]
fn the_arrows_keep_the_focus_on_its_item_while_a_window_scrolls() {
    let ui = ui("lumel ui 1\nscreen s\n  anchor top-left\n  input ui\n  shown\npanel s/list\n  width 200\n  \
         height 100\n  scroll on\n  repeat items 8\n  window {total} 20\npanel s/list/row\n  height 20\n  \
         focusable on\n");
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    let mut w = world();
    let items: Vec<crate::script::Value> = (1..=8).map(|k| crate::script::Value::text(&format!("{k}"))).collect();
    w.0.set_value("items", crate::script::Value::list(items)).unwrap();
    w.0.set_value("total", crate::script::Value::Num(50.0)).unwrap();
    let down = Input::default().press_ui(UiKey::Down);
    // Item K (from 1) sits in pool row K - first.
    let item = |state: &UiState, w: &(Game, Player)| {
        let first = match w.0.value("items_first") {
            Some(crate::script::Value::Num(n)) => *n as usize,
            _ => 0,
        };
        let row = &ui.nodes[state.focus[0].unwrap()].row.as_ref().unwrap().1;
        first + row
    };
    step(&ui, &mut state, &mut w, Input::default());
    assert_eq!(item(&state, &w), 1, "the first row has the focus when the screen shows");
    for k in 2..=12 {
        let said = step(&ui, &mut state, &mut w, down).ui;
        let row = &ui.nodes[state.focus[0].unwrap()].path;
        assert_eq!(said, [format!("focus {row}")], "the step names the row the focus is on");
        step(&ui, &mut state, &mut w, Input::default());
        assert_eq!(item(&state, &w), k, "one item further each time");
    }
    // And back up past the top of the pool: the list scrolls back a row at a time.
    let up = Input::default().press_ui(UiKey::Up);
    for k in (1..=11).rev() {
        let said = step(&ui, &mut state, &mut w, up).ui;
        let row = &ui.nodes[state.focus[0].unwrap()].path;
        assert_eq!(said, [format!("focus {row}")], "the step names the row the focus is on");
        step(&ui, &mut state, &mut w, Input::default());
        assert_eq!(item(&state, &w), k, "one item back each time");
    }
}

#[test]
fn a_scroll_panel_scrolls_by_wheel_drag_and_focus_and_cuts_its_children() {
    let rows: String = (1..=5).map(|k| format!("button s/list/b{k}\n  height 40\n  label \"{k}\"\n")).collect();
    let ui = ui(&format!(
        "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  font f\n\
         panel s/list\n  width 200\n  height 100\n  scroll on\n{rows}"
    ));
    let list = ui.find("s/list").unwrap();
    let mut state = UiState::start(&ui);
    let mut w = world();
    let laid = |state: &UiState| layout(&ui, state, (1920, 1080), &values(&[]));
    assert_eq!(
        (laid(&state)[list].scroll_max, laid(&state)[list].rect),
        (100.0, [0, 0, 200, 100]),
        "200 of rows in 100"
    );
    let mut wheel = at(50, 50);
    wheel.wheel = -1;
    step(&ui, &mut state, &mut w, wheel);
    assert_eq!(laid(&state)[list].scrolled, 48.0, "one notch down");
    for _ in 0..5 {
        step(&ui, &mut state, &mut w, wheel);
    }
    assert_eq!(laid(&state)[list].scrolled, 100.0, "never past the end");
    // A drag up by 30 px from where the button went down scrolls back 30.
    step(&ui, &mut state, &mut w, at(50, 50).press_ui(UiKey::Click));
    step(&ui, &mut state, &mut w, at(50, 80));
    assert_eq!(laid(&state)[list].scrolled, 70.0);
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Release));
    // The focus moved by keys to the first row scrolls it into view.
    state.focus[0] = Some(ui.find("s/list/b2").unwrap());
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Up));
    assert_eq!((focus_of(&ui, &state), laid(&state)[list].scrolled), ("s/list/b1".to_string(), 0.0));
    // Rows scrolled out of view are cut from the picture and not hit.
    let frame = crate::ui::frame(&ui, &state, &laid(&state));
    assert!(frame.bounds().is_some_and(|b| b[3] <= 100), "{:?}", frame.bounds());
    let s = step(&ui, &mut state, &mut w, at(50, 150).press_ui(UiKey::Click));
    assert!(s.ui.iter().all(|l| !l.starts_with("pressed")), "{:?}", s.ui);
}

#[test]
fn a_repeat_draws_one_row_per_list_item_and_a_click_selects_one() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  \
        font f\n  scale fixed\npanel s/list\n  repeat crates 4\n  gap 2\nbutton s/list/row\n  width 100\n  \
        height 20\n  label \"{index} {item}\"\n  press set value picked {index}\n  selected {picked} = {index}\n  \
        selected color 1 0 0\n";
    let ui = ui(text);
    let rows: Vec<usize> = (1..=4).map(|k| ui.find(&format!("s/list/row@{k}")).unwrap()).collect();
    assert!(ui.find("s/list/row@5").is_none() && ui.find("s/list/row").is_none(), "4 rows made, the template none");
    let mut w = world();
    let items = ["crate", "barrel"].map(crate::script::Value::text).to_vec();
    w.0.set_value("crates", crate::script::Value::list(items)).unwrap();
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    let laid = layout(&ui, &state, state.size, &Values::of(&w.0));
    assert_eq!((laid[rows[0]].rect, laid[rows[1]].rect), ([0, 0, 100, 20], [0, 22, 100, 42]));
    assert_eq!(laid[rows[1]].text.as_deref(), Some("2 barrel"));
    assert!(!laid[rows[2]].visible && !laid[rows[3]].visible, "two items: rows 3 and 4 hidden");
    // A click on row 2 sets the value its press line names, and row 2 is the selected one.
    let s = step(&ui, &mut state, &mut w, at(50, 32).press_ui(UiKey::Click));
    let set = s.requests.iter().find_map(|r| match r {
        Request::Command(c) => Some(c.clone()),
        _ => None,
    });
    w.0.run(&set.expect("a set value request")).unwrap();
    assert_eq!(w.0.value("picked").map(|v| format!("{v:?}")), Some("Num(2.0)".into()));
    let now = nodes(&ui, &state, &Values::of(&w.0));
    let red = Some([1.0, 0.0, 0.0, 1.0]);
    assert_eq!((now[rows[0]].as_ref().and_then(|n| n.color), now[rows[1]].as_ref().and_then(|n| n.color)), (None, red));
    // A third item shows a third row.
    let items = ["crate", "barrel", "lamp"].map(crate::script::Value::text).to_vec();
    w.0.set_value("crates", crate::script::Value::list(items)).unwrap();
    assert!(layout(&ui, &state, state.size, &Values::of(&w.0))[rows[2]].visible);
}

#[test]
fn hidden_repeat_rows_take_no_focus_and_no_press() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  \
        font f\n  scale fixed\npanel s/list\n  repeat crates 4\nbutton s/list/row\n  width 100\n  height 20\n  \
        label \"{item}\"\n  press set value picked {index}\n";
    let ui = ui(text);
    let row = |k: usize| ui.find(&format!("s/list/row@{k}")).unwrap();
    let mut w = world();
    let items = ["a", "b"].map(crate::script::Value::text).to_vec();
    w.0.set_value("crates", crate::script::Value::list(items)).unwrap();
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    assert_eq!(state.focused(&ui), Some(row(1)));
    // Up from row 1 has nothing visible above: the hidden rows 3 and 4 are not there.
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Up));
    assert_eq!(state.focused(&ui), Some(row(1)));
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Down));
    assert_eq!(state.focused(&ui), Some(row(2)));
    step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Down));
    assert_eq!(state.focused(&ui), Some(row(2)), "row 3 is hidden");
    // An empty list: the focus starts on a hidden row, and Enter presses nothing.
    w.0.set_value("crates", crate::script::Value::list(vec![])).unwrap();
    let s = step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Accept));
    assert!(s.ui.iter().all(|l| !l.starts_with("pressed")) && s.requests.is_empty(), "{:?}", s.ui);
}

#[test]
fn a_button_on_a_pinned_screen_takes_clicks_where_it_is_drawn() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen tag\n  anchor bottom\n  pin crate 0 1 0\n  \
        input ui\n  shown\n  font f\n  scale fixed\nbutton tag/b\n  width 100\n  height 20\n  label \"x\"\n  \
        press set value hit 1\n";
    let ui = ui(text);
    let scene = crate::scene_file::parse("lumel scene 1\nstart 0 1 8 0 0\nobject crate\n  shape box\n  at 0 0 0\n").0;
    let game = Game::from_scene_file(&scene, std::path::Path::new(".")).unwrap();
    let mut w = (game, Player::new(scene.start_camera(), 0.0, false));
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    // Drawn at [910, 520, 1010, 540] (the pin test above): a click in its middle presses it.
    let s = step(&ui, &mut state, &mut w, at(960, 530).press_ui(UiKey::Click));
    assert!(s.ui.contains(&"pressed tag/b".to_string()), "{:?}", s.ui);
}

#[test]
fn an_empty_field_shows_its_hint_in_its_hint_color() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  \
        font f\nbutton s/a\n  width 100\n  height 30\n  text-color 1 1 1\n  edit who\n  label \"Name\"\nbutton s/b\n  width 100\n  height 30\n  text-color 1 1 1\n  \
        hint-color 0.6 0.6 0.6\n  edit who\n  label \"Name\"\n";
    let ui = ui(text);
    let mut state = UiState::start(&ui);
    state.focus[0] = None;
    let laid = layout(&ui, &state, (1920, 1080), &values(&[("who", "")]));
    let colour = |p: &str| laid[ui.find(p).unwrap()].node.as_ref().unwrap().text_color.unwrap();
    assert_eq!(colour("s/a"), [1.0, 1.0, 1.0, crate::ui::live::PLACEHOLDER], "fainter by default");
    assert_eq!(colour("s/b"), [0.6, 0.6, 0.6, 1.0]);
}

#[test]
fn an_empty_field_shows_its_hint_with_values_filled_in_its_hint_font() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nfont g scenes/fonts/strokes.ttf\nscreen s\n  \
        anchor top-left\n  input ui\n  shown\n  font f\nbutton s/a\n  width 100\n  height 30\n  hint-font g\n  \
        edit who\n  label \"{hint}\"\n";
    let ui = ui(text);
    let mut state = UiState::start(&ui);
    state.focus[0] = None;
    let a = ui.find("s/a").unwrap();
    let laid = layout(&ui, &state, (1920, 1080), &values(&[("who", ""), ("hint", "None")]));
    let node = laid[a].node.as_ref().unwrap();
    assert_eq!((node.label.as_deref(), node.font), (Some("None"), Some(1)), "the hint, in font g");
    let laid = layout(&ui, &state, (1920, 1080), &values(&[("who", "x.png"), ("hint", "None")]));
    let node = laid[a].node.as_ref().unwrap();
    assert_eq!((node.label.as_deref(), node.font), (Some("x.png"), Some(0)), "what is typed, in its own font");
}

#[test]
fn two_quick_clicks_on_one_element_are_a_double_click() {
    let text = "lumel ui 1\nscreen s\n  anchor top-left\n  input ui\n  shown\n  scale fixed\n  layout row\n\
        panel s/a\n  width 100\n  height 50\n  on double-click show tip\npanel s/b\n  width 100\n  height 50\n  \
        on double-click show tip\nscreen tip\n  anchor top-left 0 500\n  layer 5\npanel tip/p\n  width 10\n  height 10\n";
    let ui = ui(text);
    let mut w = world();
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    let click = |x| at(x, 20).press_ui(UiKey::Click).press_ui(UiKey::Release);
    let doubled = |s: &Stepped| s.ui.iter().any(|l| l.starts_with("double-click"));
    assert!(!doubled(&step(&ui, &mut state, &mut w, click(50))), "one click is not a double click");
    assert!(!doubled(&step(&ui, &mut state, &mut w, click(150))), "two elements are not");
    let s = step(&ui, &mut state, &mut w, click(150));
    assert!(s.ui.contains(&"double-click s/b".to_string()), "{:?}", s.ui);
    assert!(!doubled(&step(&ui, &mut state, &mut w, click(150))), "a third click starts again");
    for _ in 0..crate::ui::live::DOUBLE_STEPS + 1 {
        step(&ui, &mut state, &mut w, Input::default());
    }
    assert!(!doubled(&step(&ui, &mut state, &mut w, click(150))), "too slow");
    // An element's own double-click line: a whole second for s/a.
    let ui = self::ui(
        &text.replace("on double-click show tip\npanel s/b", "on double-click show tip\n  double-click 1\npanel s/b"),
    );
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    for (x, wait, double) in [(50, 50, true), (150, 50, false)] {
        assert!(!doubled(&step(&ui, &mut state, &mut w, click(x))));
        for _ in 0..wait {
            step(&ui, &mut state, &mut w, Input::default());
        }
        assert_eq!(doubled(&step(&ui, &mut state, &mut w, click(x))), double, "x {x}");
    }
}

#[test]
fn a_live_file_line_draws_the_picture_its_value_names() {
    let dir = std::env::temp_dir().join(format!("lumel-live-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("thumb.png");
    crate::png::save(&png.to_string_lossy(), 2, 2, &[0xFFFFFF; 4]).unwrap();
    let text =
        "lumel ui 1\nscreen s\n  anchor top-left\n  shown\n  scale fixed\nimage s/pic\n  width 40\n  height 40\n  \
        file {thumb}\n";
    let ui = ui(text);
    let state = UiState::start(&ui);
    let path = png.to_string_lossy().replace('\\', "/");
    let laid = layout(&ui, &state, (1920, 1080), &values(&[("thumb", &path)]));
    let frame = crate::ui::frame(&ui, &state, &laid);
    assert!(frame.atlas.width > 0 && frame.atlas.height > 0, "the picture went into the atlas");
    // An icon named by a value, relative to the UI file's folder.
    let svg = "<svg viewBox=\"0 0 20 20\" fill=\"none\" stroke=\"currentColor\"><path d=\"M2 2h16\"/></svg>";
    std::fs::write(dir.join("line.svg"), svg).unwrap();
    let icon_ui = format!("{}\n", text.replace("file {thumb}", "file {icon}"));
    let (file, _) = parse(&icon_ui);
    let ui2 = Ui::build(&[(dir.join("t.ui").to_string_lossy().into_owned(), file)]);
    let laid2 = layout(&ui2, &state, (1920, 1080), &values(&[("icon", "line.svg")]));
    let drawn = crate::ui::frame(&ui2, &state, &laid2);
    assert!(drawn.atlas.height > 0, "the icon was drawn into the atlas");
    let none = layout(&ui, &state, (1920, 1080), &values(&[("thumb", "")]));
    assert!(laid[ui.find("s/pic").unwrap()].node.as_ref().unwrap().live_file.is_some());
    assert_eq!(none[ui.find("s/pic").unwrap()].node.as_ref().unwrap().live_file.as_deref(), Some(""));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn screens_side_by_side_each_take_the_mouse_and_a_click_gives_the_keys() {
    // Two panels as screens of their own, left and right, both taking keys.
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen a\n  anchor top-left\n  input ui\n  shown\n  \
        font f\n  scale fixed\n  width 400\n  height 100\nbutton a/name\n  width 200\n  height 30\n  edit who\n\
        screen b\n  anchor top-left 500 0\n  input ui\n  shown\n  font f\n  scale fixed\n  width 400\n  height 100\n\
        button b/go\n  width 100\n  height 30\n  label \"Go\"\n  press show tip\n\
        screen tip\n  anchor top-left 0 500\n  layer 5\npanel tip/p\n  width 10\n  height 10\n";
    let ui = ui(text);
    let (name, go) = (ui.find("a/name").unwrap(), ui.find("b/go").unwrap());
    let mut w = world();
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    assert_eq!(state.focused(&ui), Some(go), "the screen shown last has the keys");
    // A click on the lower screen's field gives that screen the keys: typing goes there.
    step(&ui, &mut state, &mut w, at(50, 15).press_ui(UiKey::Click).press_ui(UiKey::Release));
    assert_eq!(state.focused(&ui), Some(name));
    assert!(state.to_words(&ui).contains("keys=a"), "{}", state.to_words(&ui));
    assert_eq!(UiState::from_words(&ui, &state.to_words(&ui)).unwrap().input_screen(&ui), ui.screen("a"));
    state.typed = "Zoë".into();
    let s = step(&ui, &mut state, &mut w, Input::default());
    assert!(s.requests.contains(&Request::Text { name: "who".into(), text: "Zoë".into() }), "{:?}", s.requests);
    // The other screen's button still takes a click, and its screen the keys.
    step(&ui, &mut state, &mut w, at(550, 15).press_ui(UiKey::Click));
    assert!(state.stack.contains(&ui.screen("tip").unwrap()), "the button pressed");
    assert_eq!(state.input_screen(&ui), ui.screen("b"));
}

#[test]
fn a_text_field_takes_a_click_typing_and_enter_and_sets_its_value() {
    use crate::ui::field::Edit;
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  input ui\n  shown\n  \
        font f\n  scale fixed\n  layout row\nbutton s/go\n  width 100\n  height 30\n  label \"Go\"\n\
        button s/name\n  width 200\n  height 30\n  padding 0 8\n  edit who\n  on change show tip\n  \
        on submit hide tip\nscreen tip\n  anchor top-left\npanel tip/p\n  width 10\n  height 10\n";
    let ui = ui(text);
    let (go, name) = (ui.find("s/go").unwrap(), ui.find("s/name").unwrap());
    let mut w = world();
    w.0.set_value("who", crate::script::Value::text("Bo")).unwrap();
    let mut state = UiState::start(&ui);
    state.size = (1920, 1080);
    assert_eq!(state.focused(&ui), Some(go));
    // The mouse over the field takes no focus; a click does, with the caret at the end of "Bo".
    step(&ui, &mut state, &mut w, at(150, 15));
    assert_eq!(state.focused(&ui), Some(go), "hovering a field doesn't focus it");
    step(&ui, &mut state, &mut w, at(290, 15).press_ui(UiKey::Click));
    assert_eq!(state.focused(&ui), Some(name));
    assert_eq!(state.fields[0].1.caret, 2);
    // Dragged left with the button down: it selects from the caret.
    step(&ui, &mut state, &mut w, at(100, 15));
    assert_eq!(state.fields[0].1.selection(), (0, 2), "a drag selects");
    step(&ui, &mut state, &mut w, at(290, 15).press_ui(UiKey::Release));
    step(&ui, &mut state, &mut w, at(290, 15).press_ui(UiKey::Click).press_ui(UiKey::Release));
    assert_eq!(state.fields[0].1.selection(), (2, 2), "a click puts the caret back");
    // Typing (any characters) changes the value and runs on change; Enter runs on submit.
    state.typed = format!("{}Zoë", Edit::Left.code(true, true));
    let s = step(&ui, &mut state, &mut w, Input::default());
    assert!(s.ui.contains(&"change s/name".to_string()), "{:?}", s.ui);
    assert!(s.requests.contains(&Request::Text { name: "who".into(), text: "Zoë".into() }), "{:?}", s.requests);
    assert!(state.stack.contains(&ui.screen("tip").unwrap()), "on change ran");
    w.0.set_value("who", crate::script::Value::text("Zoë")).unwrap();
    let laid = layout(&ui, &state, state.size, &Values::of(&w.0));
    assert_eq!(laid[name].text.as_deref(), Some("Zoë"));
    let caret = laid[name].caret.expect("a caret while editing");
    assert!(caret[0] > laid[name].rect[0] + 8 && caret[2] - caret[0] == 1 && caret[3] > caret[1], "{caret:?}");
    assert!(laid[go].caret.is_none() && laid[name].selection.is_none());
    // While the field is focused, the mouse over another button doesn't take the focus.
    step(&ui, &mut state, &mut w, at(50, 15));
    assert_eq!(state.focused(&ui), Some(name));
    state.typed = Edit::Submit.code(false, false).to_string();
    let s = step(&ui, &mut state, &mut w, Input::default());
    assert!(s.ui.contains(&"submit s/name".to_string()) && !state.stack.contains(&ui.screen("tip").unwrap()));
    // Typed braces are text, never values.
    state.typed = "{score}".into();
    step(&ui, &mut state, &mut w, Input::default());
    assert_eq!(layout(&ui, &state, state.size, &Values::of(&w.0))[name].text.as_deref(), Some("Zoë{score}"));
}

#[test]
fn a_pinned_screen_sits_on_its_object_and_hides_behind_the_camera() {
    let ui = ui("lumel ui 1\nscreen tag\n  anchor bottom\n  width 100\n  height 20\n  pin crate 0 1 0\n  shown\n");
    let scene = |yaw: &str| {
        crate::scene_file::parse(&format!(
            "lumel scene 1\nstart 0 1 8 {yaw} 0\nobject crate\n  shape box\n  at 0 0 0\n"
        ))
        .0
    };
    let state = UiState::start(&ui);
    let laid_from = |yaw: &str| {
        let s = scene(yaw);
        let game = Game::from_scene_file(&s, std::path::Path::new(".")).unwrap();
        let pins = crate::ui::pins(&ui, &game, &s.start_camera(), 16.0 / 9.0);
        layout(&ui, &state, (1920, 1080), &Values { pins, ..Values::default() })
    };
    // 1 m above the crate is level with the camera: the picture's middle; anchor bottom sits on it.
    let laid = laid_from("0");
    assert!(laid[0].visible);
    assert_eq!(laid[0].rect, [910, 520, 1010, 540]);
    let behind = laid_from("180");
    assert!(!behind[0].visible, "the camera looks away: hidden");
}

fn focus_of(ui: &Ui, state: &UiState) -> String {
    state.focused(ui).map_or("none".into(), |f| ui.nodes[f].path.clone())
}

#[test]
fn a_state_can_set_a_percent_size() {
    let ui = ui("lumel ui 1\nscreen s\n  anchor top-left\n  width 400\n  height 100\n  layout row\n  shown\n\
        panel s/p\n  width 100\n  hover width 50%\n");
    let p = ui.find("s/p").unwrap();
    let mut state = UiState::start(&ui);
    state.under = Some(p);
    let laid = layout(&ui, &state, (1920, 1080), &values(&[]));
    assert_eq!(laid[p].rect[2] - laid[p].rect[0], 200, "half of 400 while hovered");
}

#[test]
fn the_mouse_reports_enter_click_drag_drop_and_right_click() {
    let ui = ui(CARD);
    let mut state = UiState::start(&ui);
    let mut w = world();
    // Below the button, on the card.
    let s = step(&ui, &mut state, &mut w, at(150, 95));
    assert!(s.ui.is_empty(), "no enter or leave lines here: {:?}", s.ui);
    let s = step(&ui, &mut state, &mut w, at(150, 95).press_ui(UiKey::Click));
    assert!(s.ui.contains(&"click s/card".to_string()) && s.ui.contains(&"show tip".to_string()), "{:?}", s.ui);
    let s = step(&ui, &mut state, &mut w, at(180, 97));
    assert!(s.ui.contains(&"drag s/card 30 2".to_string()), "{:?}", s.ui);
    let s = step(&ui, &mut state, &mut w, Input::default().press_ui(UiKey::Release));
    assert!(s.ui.contains(&"drop s/card 30 2".to_string()) && state.down.is_none(), "{:?}", s.ui);
    // The right click on the button reaches it (the tip covers only its 10 px corner).
    let laid = layout(&ui, &state, state.size, &values(&[]));
    let b = laid[ui.find("s/card/b").unwrap()].rect;
    let (bx, by) = (((b[0] + b[2]) / 2) as i16, ((b[1] + b[3]) / 2) as i16);
    let s = step(&ui, &mut state, &mut w, at(bx, by).press_ui(UiKey::RightClick));
    assert!(s.ui.contains(&"right-click s/card/b".to_string()), "{:?}", s.ui);
    // Layer 5 stays above a layer 0 screen shown after it.
    let tip = ui.screen("tip").unwrap();
    state.show(&ui, 0);
    assert_eq!(state.stack, [0, tip], "the tip stays on top");
}

#[test]
fn a_disabled_button_is_not_pressed() {
    let ui = ui(CARD);
    let b = ui.find("s/card/b").unwrap();
    let mut state = UiState::start(&ui);
    state.focus[0] = Some(b);
    let mut w = world();
    let enter = Input::default().press_ui(UiKey::Accept);
    let pressed = |s: &Stepped| s.ui.iter().any(|l| l == "pressed s/card/b");
    assert!(pressed(&step(&ui, &mut state, &mut w, enter)));
    w.0.set_value("off", crate::script::value::Value::Num(1.0)).unwrap();
    assert!(!pressed(&step(&ui, &mut state, &mut w, enter)), "disabled {{off}} = 1");
}

#[test]
fn rows_read_other_lists_and_hide_by_comparison() {
    let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  shown\n  font f\n\
        panel s/list\n  repeat names 3\n  panel s/list/row\n    layout row\n    text s/list/row/name\n      \
        label \"{item} {kinds.{index}}\"\n    panel s/list/row/box\n      width 4\n      height 4\n      \
        hidden {kinds.{index}} != box\n    button s/list/row/size\n      edit size_{index}\n      \
        selected {pick} != {index}\npanel s/swatch\n  width 4\n  height 4\n  color {tint}\n";
    let ui = ui(text);
    let named = [
        ("names", "2"),
        ("names.1", "crate"),
        ("names.2", "lamp"),
        ("kinds", "2"),
        ("kinds.1", "box"),
        ("kinds.2", "light"),
        ("pick", "2"),
        ("tint", "1 0.5 0"),
    ];
    let state = UiState::start(&ui);
    let laid = layout(&ui, &state, (1920, 1080), &values(&named));
    let text = |p: &str| laid[ui.find(p).unwrap()].text.clone();
    assert_eq!(text("s/list/row@2/name").as_deref(), Some("lamp light"));
    assert!(laid[ui.find("s/list/row@1/box").unwrap()].visible);
    assert!(!laid[ui.find("s/list/row@2/box").unwrap()].visible, "hidden: light != box");
    assert_eq!(ui.nodes[ui.find("s/list/row@2/size").unwrap()].edit.as_deref(), Some("size_2"));
    let selected = |p: &str| laid[ui.find(p).unwrap()].node.as_ref().is_some_and(|n| n.selected);
    assert!(selected("s/list/row@1/size") && !selected("s/list/row@2/size"));
    let swatch = laid[ui.find("s/swatch").unwrap()].node.as_ref().and_then(|n| n.color);
    assert_eq!(swatch, Some([1.0, 0.5, 0.0, 1.0]), "a value of three words is a color");
    // Row 3 is past the list's end: none of it is worked out, and it doesn't show.
    let now = super::nodes(&ui, &state, &values(&named));
    assert!(now[ui.find("s/list/row@3/size").unwrap()].is_none() && now[ui.find("s/list/row@3").unwrap()].is_none());
    assert!(now[ui.find("s/list/row@2/size").unwrap()].is_some());
    assert!(!laid[ui.find("s/list/row@3/name").unwrap()].visible);
}
