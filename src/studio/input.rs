//! One fixed step of the studio's input: the mouse, the shortcut keys, the
//! keys held to fly, and typed text. The window and run files both fill
//! it, so a run file drives exactly what a person does.

/// A shortcut pressed this step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Ctrl+S
    Save,
    /// Ctrl+Z
    Undo,
    /// Ctrl+Y or Ctrl+Shift+Z
    Redo,
    /// Esc: leave a field, close a menu, else clear the selection.
    Escape,
    /// F: frame the selection in the view.
    Frame,
    /// F5: play, or pause and resume while playing.
    Play,
    /// Shift+F5: stop and go back to editing.
    Stop,
    /// F10: one step while paused.
    Step,
    /// Ctrl+F: the find field.
    Find,
    /// Ctrl+A: select every object.
    SelectAll,
    /// W, E, R: the move, rotate and scale handles.
    MoveTool,
    RotateTool,
    ScaleTool,
    /// The arrows move the focus in the panel that has the keys; Enter acts on what has it.
    Up,
    Down,
    Left,
    Right,
    Enter,
}

impl Key {
    pub const ALL: [Key; 18] = [
        Key::Save,
        Key::Undo,
        Key::Redo,
        Key::Escape,
        Key::Frame,
        Key::Play,
        Key::Stop,
        Key::Step,
        Key::Find,
        Key::SelectAll,
        Key::MoveTool,
        Key::RotateTool,
        Key::ScaleTool,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Enter,
    ];

    /// How run files write it.
    pub fn name(self) -> &'static str {
        match self {
            Key::Save => "ctrl+s",
            Key::Undo => "ctrl+z",
            Key::Redo => "ctrl+y",
            Key::Escape => "escape",
            Key::Frame => "f",
            Key::Play => "f5",
            Key::Stop => "shift+f5",
            Key::Step => "f10",
            Key::Find => "ctrl+f",
            Key::SelectAll => "ctrl+a",
            Key::MoveTool => "w",
            Key::RotateTool => "e",
            Key::ScaleTool => "r",
            Key::Up => "up",
            Key::Down => "down",
            Key::Left => "left",
            Key::Right => "right",
            Key::Enter => "enter",
        }
    }

    pub fn from_name(name: &str) -> Option<Key> {
        Key::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }

    /// Only when no text field has the keys (the letter would be typed, or the caret moved, instead).
    pub fn plain_letter(self) -> bool {
        matches!(self, Key::Frame | Key::MoveTool | Key::RotateTool | Key::ScaleTool) || self.ui_key().is_some()
    }

    /// The UI's key it is: the arrows and Enter go to the panels.
    pub fn ui_key(self) -> Option<lumel::control::UiKey> {
        use lumel::control::UiKey;
        Some(match self {
            Key::Up => UiKey::Up,
            Key::Down => UiKey::Down,
            Key::Left => UiKey::Left,
            Key::Right => UiKey::Right,
            Key::Enter => UiKey::Accept,
            _ => return None,
        })
    }
}

/// Keys held for flying the view (and walking while playing), one bit each.
pub const W: u8 = 1;
pub const A: u8 = 2;
pub const S: u8 = 4;
pub const D: u8 = 8;
pub const UP: u8 = 16;
pub const DOWN: u8 = 32;
pub const FAST: u8 = 64;

/// The held-key bit of a run file's word, or of a key name.
pub fn held_bit(name: &str) -> Option<u8> {
    Some(match name.to_ascii_lowercase().as_str() {
        "w" => W,
        "a" => A,
        "s" => S,
        "d" => D,
        "e" | "space" => UP,
        "q" => DOWN,
        "shift" => FAST,
        _ => return None,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    /// Where the mouse moved to this step (picture pixels).
    pub pointer: Option<[i16; 2]>,
    /// The left button went down / up; the right button went down / up.
    pub click: bool,
    pub release: bool,
    pub right_down: bool,
    pub right_up: bool,
    /// Ctrl and Shift held (for a click: add to, or extend, the selection).
    pub ctrl: bool,
    pub shift: bool,
    pub wheel: i16,
    /// Mouse counts moved this step (turns the view while the right button is down).
    pub look: [i32; 2],
    /// Fly keys held ([`W`] ...).
    pub held: u8,
    pub keys: Vec<Key>,
    /// Text and a field's edit keys (`ui::field`), for the focused field.
    pub typed: String,
    /// The window's new size.
    pub resize: Option<(usize, usize)>,
}
