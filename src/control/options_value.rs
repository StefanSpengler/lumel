//! The rows of the scene's property table an options screen changes: the
//! window (its size, fullscreen, vsync, anti-aliasing, renderer) and which button
//! makes each move (`key-forward`...). As scene properties, a scene's lines
//! set them, `set scene` (a UI button's command) and scripts' `get_scene`
//! and `set_scene` read and change them while the game runs, with no code
//! of their own.
//!
//! The window's are read by the window each frame (`src/window.rs`):
//! `--size`, `--no-vsync` and `--no-aa` on the command line win over the
//! scene's lines. A `key-*` property is the bindings seen one way: it reads
//! as the first button that makes the move now (`none` if none does), and
//! setting it takes the move from every button and gives it to that one
//! (`unbind move MOVE`, then `bind KEY move MOVE`; `game::binds`). A scene
//! loaded later keeps the run's window and keys unless it has lines of its own.

use super::bind::KEY_WORDS;
use super::scene_value::{info, word_info, Info, SWITCH};

/// The renderers `renderer` names, in `card_switch::Kind` order (a new backend adds its word here).
pub const RENDERERS: [&str; 2] = ["d3d12", "vulkan"];

/// `renderer`'s word for a renderer that was removed: `d3d11` (Direct3D 11) reads as `d3d12`, so
/// old scenes and scripts still open (a scene file says so in a warning, `old_renderer`).
pub fn renderer_word(word: &str) -> &str {
    if word.eq_ignore_ascii_case("d3d11") {
        "d3d12"
    } else {
        word
    }
}

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the player's.
pub(super) const ROWS: [Info; 16] = [
    info(
        "window-size",
        &[(64.0, 16384.0), (64.0, 16384.0)],
        "window-size W H",
        "the window's drawing area in pixels, whole numbers; fullscreen covers the screen instead and comes back \
         to this (default 1280 720)",
    ),
    info("fullscreen", SWITCH, "fullscreen on|off", "the window covers the whole screen, borderless (default off)"),
    info(
        "vsync",
        SWITCH,
        "vsync on|off",
        "frames wait for the monitor, so none tear; off draws as fast as it can (default on)",
    ),
    info("antialias", SWITCH, "antialias on|off", "edges are smoothed (default on)"),
    word_info(
        "renderer",
        &RENDERERS,
        "renderer d3d12|vulkan",
        "which graphics card renderer draws the window: d3d12 (Direct3D 12) or vulkan; changed while the game \
         runs, the window switches with no restart and the world runs on untouched; if the new one can't start, \
         the old one keeps drawing and this goes back to it (default d3d12; --vulkan and --cpu on the command \
         line win)",
    ),
    word_info("key-forward", &KEY_WORDS, "key-forward KEY|none", "the button that walks forward (default w)"),
    word_info("key-back", &KEY_WORDS, "key-back KEY|none", "the button that walks back (default s)"),
    word_info("key-left", &KEY_WORDS, "key-left KEY|none", "the button that steps left (default a)"),
    word_info("key-right", &KEY_WORDS, "key-right KEY|none", "the button that steps right (default d)"),
    word_info("key-jump", &KEY_WORDS, "key-jump KEY|none", "the button that jumps, or rises flying (default space)"),
    word_info("key-down", &KEY_WORDS, "key-down KEY|none", "the button that sinks while flying (default q)"),
    word_info("key-run", &KEY_WORDS, "key-run KEY|none", "the button held to run, or fly fast (default shift)"),
    word_info("key-turn-left", &KEY_WORDS, "key-turn-left KEY|none", "the button that turns left (default left)"),
    word_info("key-turn-right", &KEY_WORDS, "key-turn-right KEY|none", "the button that turns right (default right)"),
    word_info("key-look-up", &KEY_WORDS, "key-look-up KEY|none", "the button that looks up (default up)"),
    word_info("key-look-down", &KEY_WORDS, "key-look-down KEY|none", "the button that looks down (default down)"),
];

#[cfg(test)]
mod tests {
    use crate::control::command::{SceneValue, Value};

    #[test]
    fn an_old_scenes_d3d11_opens_on_direct3d_12_with_a_note() {
        let d3d12 = Value::Name("d3d12".into());
        // A script's or a command's `renderer d3d11` reads as d3d12.
        assert_eq!(SceneValue::Renderer.read(&["D3D11"]).unwrap(), d3d12);
        let (file, problems) = crate::scene_file::parse("lumel scene 1\nrenderer d3d11\n");
        assert_eq!(file.scene_lines[0].value, (SceneValue::Renderer, d3d12));
        let [note] = &problems[..] else { panic!("one note: {problems:?}") };
        assert!(
            !note.error && note.kind == "old_renderer" && note.what.contains("Direct3D 11 was removed"),
            "{note:?}"
        );
        // The words of today stay as they are, without a note.
        assert!(crate::scene_file::parse("lumel scene 1\nrenderer vulkan\n").1.is_empty());
        assert!(SceneValue::Renderer.read(&["d3d10"]).is_err(), "no other old words");
    }
}
