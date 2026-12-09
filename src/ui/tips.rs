//! Tooltips from lines: `tip "TEXT"` on any element, and four values the
//! UI fills in while the mouse rests on it (or on something inside it):
//! `{tip}` (the text, its values filled in), `{tip_on}` (1, else 0), and
//! `{tip_x}` `{tip_y}` (where to put it: 16 picture pixels right of and
//! below the mouse). A screen of the file draws it however the game likes:
//!
//! ```text
//! screen tooltip
//!   anchor top-left {tip_x} {tip_y}     a live anchor moves the screen
//!   scale fixed                         the values are picture pixels
//!   hidden {tip_on} = 0
//!   layer 50
//!   text tooltip/t
//!     label "{tip}"
//! ```
//!
//! Why values and not a built-in box: the look stays in the game's files
//! like every other screen, and scripts can read the same values. The rest
//! counts the UI's own fixed steps, so a replay shows it on the same frame.

use super::build::Ui;
use super::layout::Values;
use super::state::UiState;

/// Steps the mouse rests before a tip shows (half a second) unless the
/// element with the tip has a `tip-delay` line.
pub const DELAY: u32 = 30;
/// Picture pixels from the mouse to the tip's corner.
const OFFSET: i32 = 16;

/// `values` with the tip's four values added.
pub fn values(ui: &Ui, state: &UiState, values: &Values) -> Values {
    let mut at = state.under;
    let (mut text, mut delay) = (None, DELAY);
    while let Some(n) = at {
        if let Some(t) = &ui.nodes[n].tip {
            (text, delay) = (Some(t.clone()), ui.nodes[n].tip_delay);
            break;
        }
        at = ui.nodes[n].parent;
    }
    let on = text.is_some() && state.resting >= delay && state.down.is_none();
    let [x, y] = state.pointer.map_or([0, 0], |p| [p[0] as i32 + OFFSET, p[1] as i32 + OFFSET]);
    let text = text.map(|t| super::layout::fill(&t, values, state.text_size)).unwrap_or_default();
    // Read before the game's values (a script's own `tip` is not the tip's).
    let over = vec![
        ("tip".into(), if on { text } else { String::new() }),
        ("tip_on".into(), if on { "1" } else { "0" }.into()),
        ("tip_x".into(), x.to_string()),
        ("tip_y".into(), y.to_string()),
    ];
    Values { over: std::rc::Rc::new(over), ..values.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Input;

    const FILE: &str = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  shown\n  \
        font f\n  panel s/a\n    width 100\n    height 100\n    tip \"Brightness (brightness)\"\n\
        screen tooltip\n  anchor top-left {tip_x} {tip_y}\n  scale fixed\n  hidden {tip_on} = 0\n  shown\n  font f\n  \
        text tooltip/t\n    label \"{tip}\"\n";

    #[test]
    fn a_tip_shows_after_the_mouse_rests_and_follows_it() {
        let (file, problems) = crate::ui::parse(FILE);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(crate::ui::parse(&file.to_text()).0.to_text(), file.to_text());
        let ui = Ui::build(&[("t.ui".into(), file)]);
        let scene = crate::scene_file::parse("lumel scene 1\n").0;
        let mut game = crate::game::Game::from_scene_file(&scene, std::path::Path::new(".")).unwrap();
        let mut player = crate::control::Player::new(scene.start_camera(), 0.0, false);
        let mut state = UiState::start(&ui);
        let mut input = Input::default();
        input.pointer = Some([40, 50]);
        let mut settings = crate::render::RenderSettings::default();
        let tip = ui.find("tooltip/t").unwrap();
        let mut laid = Vec::new();
        for step in 0..=DELAY {
            crate::ui::advance(&ui, &mut state, &mut player, &mut game, &input, &mut settings);
            input.pointer = None;
            laid = crate::ui::layout(&ui, &state, (800, 600), &Values::of(&game));
            assert_eq!(laid[tip].visible, step >= DELAY, "step {step}");
        }
        assert_eq!(laid[tip].text.as_deref(), Some("Brightness (brightness)"));
        assert_eq!([laid[tip].rect[0], laid[tip].rect[1]], [56, 66]);
        // Its own tip-delay: a tenth of a second (6 steps).
        let quick =
            FILE.replace("tip \"Brightness (brightness)\"\n", "tip \"Brightness (brightness)\"\n    tip-delay 0.1\n");
        let ui = Ui::build(&[("t.ui".into(), crate::ui::parse(&quick).0)]);
        let mut state = UiState::start(&ui);
        input.pointer = Some([40, 50]);
        for step in 0..=6 {
            crate::ui::advance(&ui, &mut state, &mut player, &mut game, &input, &mut settings);
            input.pointer = None;
            laid = crate::ui::layout(&ui, &state, (800, 600), &Values::of(&game));
            assert_eq!(laid[tip].visible, step >= 6, "step {step}");
        }
    }
}
