//! Input bindings: which key, mouse button, mouse axis or the scroll wheel
//! runs what, from a scene file's `bind` lines, and whether the cursor is
//! locked to the window (`cursor`). This file owns the names ([`Button`],
//! [`BindInput`]), one `bind` line's words ([`Binding`]) and how one step's
//! input fires them ([`fired`]); the game carries the actions out
//! (`game::Game::bind_step`), the window fills the input.
//!
//! ```text
//! bind KEY [release] ACTION...     on the press (or the release) of KEY
//! bind wheel add ...               scaled by the notches turned (up is +1 a notch)
//! bind mouse-x add ...             scaled by the mouse's counts (right +, down + for mouse-y)
//! cursor locked|free               locked: hidden, kept in the window, every move turns the
//!                                  view (free, the default: turning needs a button held)
//! ```
//!
//! KEY: a to z, 0 to 9, f1 to f12, space, enter, tab, backspace, shift,
//! ctrl, alt, up, down, left, right, mouse-left, mouse-right, mouse-middle,
//! mouse-4, mouse-5 (Escape stays the menus' and the window's). ACTION is a
//! command (`set ...`, `add ...`, `play-track`, `stop-track`; see
//! `command`), `camera NAME` (that camera goes live) or any UI action
//! (`show pause`, `toggle map`...; the scene's UI files run it). An axis
//! takes only `add`. A bound key does only what its bind lines say: its
//! default job (W walks, F flips shadows...) is off. A scene without bind
//! lines keeps every default control. Recordings store the bound presses,
//! notches and counts, so replays fire the same bindings.

use super::command::{Command, Wrong};

/// A key or mouse button a scene can bind. Its index is its bit in [`super::Input`]'s masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button(u8);

/// Every button's name, in bit order.
const NAMES: [&str; 64] = [
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "space",
    "enter",
    "tab",
    "backspace",
    "shift",
    "ctrl",
    "alt",
    "up",
    "down",
    "left",
    "right",
    "mouse-left",
    "mouse-right",
    "mouse-middle",
    "mouse-4",
    "mouse-5",
];

/// Windows virtual-key codes of the keyboard buttons, in bit order (mouse buttons have none).
const VIRTUAL_KEYS: [u32; 59] = {
    let mut codes = [0u32; 59];
    let mut i = 0;
    while i < 26 {
        codes[i] = b'A' as u32 + i as u32;
        i += 1;
    }
    while i < 36 {
        codes[i] = b'0' as u32 + (i - 26) as u32;
        i += 1;
    }
    while i < 48 {
        codes[i] = 0x70 + (i - 36) as u32; // F1..F12
        i += 1;
    }
    let rest = [0x20, 0x0D, 0x09, 0x08, 0x10, 0x11, 0x12, 0x26, 0x28, 0x25, 0x27];
    while i < 59 {
        codes[i] = rest[i - 48];
        i += 1;
    }
    codes
};

impl Button {
    pub const MOUSE_LEFT: Button = Button(59);
    pub const MOUSE_RIGHT: Button = Button(60);
    pub const MOUSE_MIDDLE: Button = Button(61);
    pub const MOUSE_4: Button = Button(62);
    pub const MOUSE_5: Button = Button(63);

    pub fn name(self) -> &'static str {
        NAMES[self.0 as usize]
    }

    /// The button with this name, ignoring case.
    pub fn from_name(name: &str) -> Option<Button> {
        NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| Button(i as u8))
    }

    /// The keyboard button with this Windows virtual-key code.
    pub fn from_virtual_key(code: u32) -> Option<Button> {
        VIRTUAL_KEYS.iter().position(|&c| c == code).map(|i| Button(i as u8))
    }

    pub fn bit(self) -> u64 {
        1 << self.0
    }

    /// Every button, in bit order.
    pub fn all() -> impl Iterator<Item = Button> {
        (0..64).map(Button)
    }
}

/// The first words of the UI's actions (`ui` reads the rest; a test there
/// keeps this list the same as its own).
pub const UI_ACTIONS: [&str; 15] = [
    "show",
    "hide",
    "toggle",
    "back",
    "pause",
    "resume",
    "restart",
    "quit",
    "scene",
    "text-size",
    "play",
    "volume",
    "sensitivity",
    "invert-y",
    "camera",
];

/// What a binding listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindInput {
    Button(Button),
    Wheel,
    MouseX,
    MouseY,
}

impl BindInput {
    pub fn name(self) -> &'static str {
        match self {
            BindInput::Button(b) => b.name(),
            BindInput::Wheel => "wheel",
            BindInput::MouseX => "mouse-x",
            BindInput::MouseY => "mouse-y",
        }
    }

    pub fn is_axis(self) -> bool {
        !matches!(self, BindInput::Button(_))
    }
}

/// What a binding does.
#[derive(Clone, Debug, PartialEq)]
pub enum BindAction {
    Command(Command),
    /// That camera goes live.
    Camera(String),
    /// A UI action's words, as written (the UI reads and runs them).
    Ui(Vec<String>),
}

/// One `bind` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub input: BindInput,
    /// Fires when the button is let go instead of pressed.
    pub release: bool,
    pub action: BindAction,
}

/// The `cursor` line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Free,
    Locked,
}

impl Cursor {
    pub fn name(self) -> &'static str {
        match self {
            Cursor::Free => "free",
            Cursor::Locked => "locked",
        }
    }
}

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

/// The words after `cursor`.
pub fn cursor(args: &[&str]) -> Result<Cursor, Wrong> {
    match args {
        [w] if w.eq_ignore_ascii_case("locked") => Ok(Cursor::Locked),
        [w] if w.eq_ignore_ascii_case("free") => Ok(Cursor::Free),
        _ => Err(wrong("syntax", "this cursor line doesn't read", "write cursor locked or cursor free")),
    }
}

impl Binding {
    /// The words after `bind`.
    pub fn parse(args: &[&str]) -> Result<Binding, Wrong> {
        let usage = "write it as bind KEY [release] ACTION, like 'bind e set camera follow fov 40 0.2'";
        let Some((input, rest)) = args.split_first() else {
            return Err(wrong("syntax", "bind needs an input and an action", usage));
        };
        let input = match input.to_ascii_lowercase().as_str() {
            "wheel" => BindInput::Wheel,
            "mouse-x" => BindInput::MouseX,
            "mouse-y" => BindInput::MouseY,
            name => BindInput::Button(Button::from_name(name).ok_or_else(|| {
                let what = format!("'{input}' is not a key, mouse button, mouse-x, mouse-y or wheel");
                wrong("unknown_input", what, format!("use one of: {}, wheel, mouse-x, mouse-y", NAMES.join(" ")))
            })?),
        };
        let (release, rest) = match rest {
            [r, rest @ ..] if r.eq_ignore_ascii_case("release") => (true, rest),
            _ => (false, rest),
        };
        let Some((word, words)) = rest.split_first() else {
            return Err(wrong("syntax", "bind needs an action after the input", usage));
        };
        if word.eq_ignore_ascii_case("level") {
            let fix = "write bind INPUT scene FILE.scene";
            return Err(wrong("syntax", "levels are now scenes: this action is scene FILE", fix));
        }
        let action = match word.to_ascii_lowercase().as_str() {
            k if super::command::KEYWORDS.contains(&k) => BindAction::Command(Command::parse(k, words)?),
            "camera" => match words {
                [name] => BindAction::Camera(name.to_string()),
                _ => return Err(wrong("syntax", "camera needs one camera name", "write bind KEY camera NAME")),
            },
            k if UI_ACTIONS.contains(&k) => BindAction::Ui(rest.iter().map(|w| w.to_string()).collect()),
            other => {
                let what = format!("'{other}' is not an action");
                let commands = super::command::KEYWORDS.join(", ");
                let fix = format!("use a command ({commands}), camera NAME or a UI action ({})", UI_ACTIONS.join(", "));
                return Err(wrong("unknown_action", what, fix));
            }
        };
        let adds = matches!(action, BindAction::Command(Command::Add { .. } | Command::AddObject { .. }));
        if input.is_axis() && (release || !adds) {
            let what = format!("{} turns by amounts, so it can only add", input.name());
            let fix = format!("write bind {} add camera|object NAME PROPERTY AMOUNT", input.name());
            return Err(wrong("syntax", what, fix));
        }
        Ok(Binding { input, release, action })
    }

    /// The line after `bind`, as `format` writes it.
    pub fn text(&self) -> String {
        let action = match &self.action {
            BindAction::Command(c) => c.to_string(),
            BindAction::Camera(name) => format!("camera {name}"),
            BindAction::Ui(words) => words.join(" "),
        };
        format!("{}{} {action}", self.input.name(), if self.release { " release" } else { "" })
    }
}

/// How many times `binding` fires on `input` this step, and by how much
/// (the scale for an `add`): 1 for a press or release, the notches for the
/// wheel, the counts for a mouse axis; 0: it doesn't fire.
pub fn fired(binding: &Binding, input: &super::Input) -> i32 {
    match binding.input {
        BindInput::Button(b) if binding.release => i32::from(input.bound_up & b.bit() != 0),
        BindInput::Button(b) => i32::from(input.bound_down & b.bit() != 0),
        BindInput::Wheel => input.wheel as i32,
        BindInput::MouseX => input.mouse[0],
        BindInput::MouseY => input.mouse[1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Input;

    #[test]
    fn every_button_has_a_name_and_keys_their_codes() {
        for b in Button::all() {
            assert_eq!(Button::from_name(&b.name().to_uppercase()), Some(b));
        }
        assert_eq!(Button::from_virtual_key(b'E' as u32).map(Button::name), Some("e"));
        assert_eq!(Button::from_virtual_key(b'7' as u32).map(Button::name), Some("7"));
        assert_eq!(Button::from_virtual_key(0x7B).map(Button::name), Some("f12"));
        assert_eq!(Button::from_virtual_key(0x25).map(Button::name), Some("left"));
        assert_eq!(Button::from_virtual_key(0x1B), None, "Escape stays the menus'");
    }

    #[test]
    fn bind_lines_read_and_write_back() {
        for line in [
            "e set camera follow offset -0.5 1.6 0 0.25",
            "mouse-right set camera follow fov 40 0.2",
            "mouse-right release set camera follow fov 60 0.2",
            "wheel add camera follow distance -0.5",
            "mouse-x add camera top offset 0.01 0 0",
            "c camera top",
            "tab toggle map",
            "f5 play-track sweep",
        ] {
            let words: Vec<&str> = line.split_whitespace().collect();
            let b = Binding::parse(&words).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(b.text(), line);
        }
    }

    #[test]
    fn bad_bind_lines_say_what_and_how_to_fix_it() {
        for (line, kind) in [
            ("", "syntax"),
            ("escape set camera c fov 40", "unknown_input"),
            ("e", "syntax"),
            ("e release", "syntax"),
            ("wheel set camera c fov 40", "syntax"),
            ("mouse-x camera top", "syntax"),
            ("wheel release add camera c fov 1", "syntax"),
            ("e set camera c fov 999", "out_of_range"),
            ("e camera", "syntax"),
            ("e jump", "unknown_action"),
        ] {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (k, what, fix) = Binding::parse(&words).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!fix.is_empty());
        }
        let (_, what, fix) = Binding::parse(&["n", "level", "next.scene"]).unwrap_err();
        assert_eq!(
            (what.as_str(), fix.as_str()),
            ("levels are now scenes: this action is scene FILE", "write bind INPUT scene FILE.scene")
        );
    }

    #[test]
    fn presses_releases_notches_and_counts_fire_their_bindings() {
        let bind = |line: &str| Binding::parse(&line.split_whitespace().collect::<Vec<_>>()).unwrap();
        let e = Button::from_name("e").unwrap();
        let input = Input { bound_down: e.bit(), wheel: -2, mouse: [7, 0], ..Input::default() };
        assert_eq!(fired(&bind("e play-track t"), &input), 1);
        assert_eq!(fired(&bind("e release play-track t"), &input), 0);
        assert_eq!(fired(&bind("wheel add camera c distance 1"), &input), -2);
        assert_eq!(fired(&bind("mouse-x add camera c distance 1"), &input), 7);
        assert_eq!(fired(&bind("mouse-y add camera c distance 1"), &input), 0);
    }
}
