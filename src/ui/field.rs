//! Text fields: a button with `edit NAME` is a one-line text field whose
//! text is the named value NAME (`set_value`, `set value`, `{NAME}`).
//!
//! While it has the focus it edits a copy of the value: typed characters
//! (any Unicode) replace the selection, the caret and selection move by
//! characters, words (ctrl) and to the ends, shift extends the selection,
//! and the field keeps its own undo. Each change sets the value to the text
//! (as text, [`Request::Text`]), runs its `on change` lines and reports `change PATH`;
//! Enter runs `on submit` and reports `submit PATH`. Copy and cut ask the
//! window to put the selection on the clipboard ([`Request::Copy`]); a paste
//! arrives as typed text, so a recording replays it without the clipboard.
//!
//! A step's typed text and edit keys come in [`UiState::typed`]: plain
//! characters, and each edit key as one character from Unicode's private
//! use area ([`Edit::code`]). Play scripts write them as `type "TEXT"` and
//! `edit [ctrl+][shift+]KEY` lines. A click in the field puts the caret
//! under the mouse and a drag selects; the mouse over a field doesn't take
//! the focus, and while one is focused, the mouse over others doesn't either.

use super::live::Event;
use super::{Request, Stepped, Ui, UiState, Values};

/// The most characters a field holds, and the undo steps it keeps.
pub const MAX_CHARS: usize = 1000;
const UNDO_STEPS: usize = 100;
/// Edit keys travel as characters from here (`U+F700`, as other systems
/// send function keys): four per key, for shift and ctrl.
const BASE: u32 = 0xF700;

/// An edit key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    Submit,
    SelectAll,
    Copy,
    Cut,
    Undo,
    Redo,
}

impl Edit {
    pub const ALL: [Edit; 12] = [
        Edit::Left,
        Edit::Right,
        Edit::Home,
        Edit::End,
        Edit::Backspace,
        Edit::Delete,
        Edit::Submit,
        Edit::SelectAll,
        Edit::Copy,
        Edit::Cut,
        Edit::Undo,
        Edit::Redo,
    ];

    /// Its name in play scripts (`edit ctrl+left`).
    pub fn name(self) -> &'static str {
        ["left", "right", "home", "end", "backspace", "delete", "enter", "select-all", "copy", "cut", "undo", "redo"]
            [self as usize]
    }

    /// The character it travels as, with shift (extend the selection) and ctrl (by words).
    pub fn code(self, shift: bool, ctrl: bool) -> char {
        char::from_u32(BASE + self as u32 * 4 + shift as u32 + 2 * ctrl as u32).expect("in the private use area")
    }

    /// The edit key (with shift and ctrl) a character stands for, if it is one.
    pub fn decode(c: char) -> Option<(Edit, bool, bool)> {
        let n = (c as u32).checked_sub(BASE)?;
        let edit = *Edit::ALL.get((n / 4) as usize)?;
        Some((edit, n & 1 != 0, n & 2 != 0))
    }

    /// `ctrl+shift+left` and the like as its character.
    pub fn read(words: &str) -> Option<char> {
        let (mut shift, mut ctrl, mut edit) = (false, false, None);
        for w in words.split('+') {
            match w.to_ascii_lowercase().as_str() {
                "shift" => shift = true,
                "ctrl" => ctrl = true,
                other if edit.is_none() => edit = Some(Edit::ALL.into_iter().find(|e| e.name() == other)?),
                _ => return None,
            }
        }
        Some(edit?.code(shift, ctrl))
    }

    /// What [`Edit::read`] reads back to `c`.
    pub fn words(c: char) -> Option<String> {
        let (edit, shift, ctrl) = Edit::decode(c)?;
        Some(format!("{}{}{}", if ctrl { "ctrl+" } else { "" }, if shift { "shift+" } else { "" }, edit.name()))
    }
}

/// A field being edited: its text, the caret and the selection's other end
/// (character positions), and its undo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub text: Vec<char>,
    pub caret: usize,
    pub anchor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The last change was typing: more typing joins its undo step.
    typing: bool,
}

type Snapshot = (Vec<char>, usize, usize);

/// What one edit did.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Done {
    Nothing,
    Changed,
    Submit,
    Copy(String),
    Cut(String),
}

/// A letter, digit or `_`: what a word jump stops at the ends of.
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Field {
    /// A field holding `text`, the caret at its end.
    pub fn new(text: &str) -> Field {
        let text: Vec<char> = text.chars().filter(|c| !c.is_control()).take(MAX_CHARS).collect();
        let n = text.len();
        Field { text, caret: n, anchor: n, ..Field::default() }
    }

    pub fn string(&self) -> String {
        self.text.iter().collect()
    }

    /// The selection, start first (empty: the caret).
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn word_left(&self, mut i: usize) -> usize {
        while i > 0 && !word(self.text[i - 1]) {
            i -= 1;
        }
        while i > 0 && word(self.text[i - 1]) {
            i -= 1;
        }
        i
    }

    fn word_right(&self, mut i: usize) -> usize {
        let n = self.text.len();
        while i < n && word(self.text[i]) {
            i += 1;
        }
        while i < n && !word(self.text[i]) {
            i += 1;
        }
        i
    }

    /// Keeps the text before a change for undo (typing joins the last step).
    fn save(&mut self, typing: bool) {
        if !(typing && self.typing) {
            if self.undo.len() == UNDO_STEPS {
                self.undo.remove(0);
            }
            self.undo.push((self.text.clone(), self.caret, self.anchor));
        }
        self.redo.clear();
        self.typing = typing;
    }

    /// The selection replaced by `chars` (as many as there is room for), the caret after them.
    fn replace(&mut self, chars: &[char]) {
        let (a, b) = self.selection();
        let room = MAX_CHARS - (self.text.len() - (b - a));
        let chars = &chars[..chars.len().min(room)];
        self.text.splice(a..b, chars.iter().copied());
        self.caret = a + chars.len();
        self.anchor = self.caret;
    }

    /// Types `chars` over the selection; a run of more than one (a paste) is its own undo step.
    fn insert(&mut self, chars: &[char]) -> Done {
        let (a, b) = self.selection();
        if chars.is_empty() || (a == b && self.text.len() >= MAX_CHARS) {
            return Done::Nothing;
        }
        self.save(chars.len() == 1);
        self.replace(chars);
        Done::Changed
    }

    fn apply(&mut self, edit: Edit, shift: bool, ctrl: bool) -> Done {
        let n = self.text.len();
        let (a, b) = self.selection();
        match edit {
            Edit::Left | Edit::Right | Edit::Home | Edit::End => {
                let to = match edit {
                    Edit::Left if ctrl => self.word_left(self.caret),
                    Edit::Left if a != b && !shift => a,
                    Edit::Left => self.caret.saturating_sub(1),
                    Edit::Right if ctrl => self.word_right(self.caret),
                    Edit::Right if a != b && !shift => b,
                    Edit::Right => (self.caret + 1).min(n),
                    Edit::Home => 0,
                    _ => n,
                };
                self.caret = to;
                if !shift {
                    self.anchor = to;
                }
                self.typing = false;
                Done::Nothing
            }
            Edit::Backspace | Edit::Delete => {
                if a == b {
                    let other = match (edit, ctrl) {
                        (Edit::Backspace, false) => a.saturating_sub(1),
                        (Edit::Backspace, true) => self.word_left(a),
                        (_, false) => (a + 1).min(n),
                        (_, true) => self.word_right(a),
                    };
                    if other == a {
                        return Done::Nothing;
                    }
                    self.anchor = other;
                }
                self.save(false);
                self.replace(&[]);
                Done::Changed
            }
            Edit::Submit => Done::Submit,
            Edit::SelectAll => {
                (self.anchor, self.caret) = (0, n);
                self.typing = false;
                Done::Nothing
            }
            Edit::Copy | Edit::Cut if a == b => Done::Nothing,
            Edit::Copy => Done::Copy(self.text[a..b].iter().collect()),
            Edit::Cut => {
                let cut = self.text[a..b].iter().collect();
                self.save(false);
                self.replace(&[]);
                Done::Cut(cut)
            }
            Edit::Undo | Edit::Redo => {
                let (from, to) = match edit {
                    Edit::Undo => (&mut self.undo, &mut self.redo),
                    _ => (&mut self.redo, &mut self.undo),
                };
                let Some((text, caret, anchor)) = from.pop() else { return Done::Nothing };
                to.push((std::mem::replace(&mut self.text, text), self.caret, self.anchor));
                (self.caret, self.anchor, self.typing) = (caret, anchor, false);
                Done::Changed
            }
        }
    }

    /// The caret under picture column `x`, from each caret position's column `columns`.
    pub fn caret_at(columns: &[i32], x: i32) -> usize {
        let mut best = 0;
        for (k, &c) in columns.iter().enumerate() {
            if (c - x).abs() < (columns[best] - x).abs() {
                best = k;
            }
        }
        best
    }
}

/// The value `name`'s text now ("" until it is set).
pub fn value_text(values: &Values, name: &str) -> String {
    values.named.iter().find(|(n, _)| n == name).map_or(String::new(), |(_, t)| t.clone())
}

/// The text field `i` shows: its edit copy while it is being edited, else the value's.
pub fn shown_text(ui: &Ui, state: &UiState, i: usize, values: &Values) -> String {
    match state.fields.iter().find(|(n, _)| *n == i) {
        Some((_, field)) => field.string(),
        None => ui.nodes[i].edit.as_deref().map_or(String::new(), |name| value_text(values, name)),
    }
}

/// The step's typed text and edit keys go to the focused field (a field
/// that lost the focus forgets its edit copy). The events it fires come back.
pub(super) fn step(
    ui: &Ui,
    state: &mut UiState,
    input: &crate::control::Input,
    typed: &str,
    values: &Values,
    out: &mut Stepped,
) -> Vec<Event> {
    let focused = state.focused(ui).filter(|&f| ui.nodes[f].edit.is_some());
    state.fields.retain(|(n, _)| Some(*n) == focused);
    let Some(f) = focused else { return Vec::new() };
    let name = ui.nodes[f].edit.clone().expect("a field");
    if state.fields.is_empty() {
        state.fields.push((f, Field::new(&value_text(values, &name))));
    }
    if super::live::disabled(ui, f, values) {
        return Vec::new();
    }
    // The mouse: a click in the field puts the caret under it, a drag from in it selects.
    let click = input.is_ui_pressed(crate::control::UiKey::Click);
    let dragging = state.down.is_some_and(|(n, _, moved)| n == f && moved) && input.pointer.is_some();
    if let Some([x, y]) = state.pointer.filter(|_| click || dragging) {
        let laid = super::layout(ui, state, state.size, values);
        let [x0, y0, x1, y1] = laid[f].rect;
        let (x, y) = (x as i32, y as i32);
        if dragging || ((x0..x1).contains(&x) && (y0..y1).contains(&y)) {
            let field = &mut state.fields[0].1;
            let all: Vec<usize> = (0..=field.text.len()).collect();
            let font = ui.nodes[f].font.map(|i| &ui.fonts[i]);
            let cols = super::layout::columns(ui, font, laid[f].text_px, &laid[f].text_look, &field.text, &all);
            let k = Field::caret_at(&cols, x - laid[f].text_at.0);
            field.caret = k;
            if !dragging {
                field.anchor = k;
            }
            field.typing = false;
        }
    }
    if typed.is_empty() {
        return Vec::new();
    }
    let field = &mut state.fields[0].1;
    let (mut changed, mut submit) = (false, false);
    let mut run: Vec<char> = Vec::new();
    let mut done = Vec::new();
    for c in typed.chars() {
        match Edit::decode(c) {
            Some((edit, shift, ctrl)) => {
                done.push(field.insert(&std::mem::take(&mut run)));
                done.push(field.apply(edit, shift, ctrl));
            }
            None if !c.is_control() => run.push(c),
            None => {}
        }
    }
    done.push(field.insert(&run));
    for d in done {
        match d {
            Done::Nothing => {}
            Done::Changed => changed = true,
            Done::Submit => submit = true,
            Done::Copy(text) => out.requests.push(Request::Copy(text)),
            Done::Cut(text) => {
                out.requests.push(Request::Copy(text));
                changed = true;
            }
        }
    }
    let path = &ui.nodes[f].path;
    let mut events = Vec::new();
    if changed {
        let text = field.string();
        out.requests.push(Request::Text { name, text });
        out.ui.push(format!("change {path}"));
        events.push(Event::Change);
    }
    if submit {
        out.ui.push(format!("submit {path}"));
        events.push(Event::Submit);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(field: &mut Field, text: &str) -> Vec<Done> {
        let mut done = Vec::new();
        for c in text.chars() {
            done.push(match Edit::decode(c) {
                Some((e, shift, ctrl)) => field.apply(e, shift, ctrl),
                None => field.insert(&[c]),
            });
        }
        done
    }

    #[test]
    fn typing_words_selection_and_undo_edit_like_a_text_box() {
        let mut f = Field::new("");
        typed(&mut f, "héllo wörld");
        assert_eq!((f.string(), f.caret), ("héllo wörld".to_string(), 11), "characters, not bytes");
        typed(&mut f, &Edit::Left.code(false, true).to_string());
        assert_eq!(f.caret, 6, "ctrl+left: the start of the word");
        typed(&mut f, &Edit::Left.code(true, true).to_string());
        assert_eq!(f.selection(), (0, 6), "ctrl+shift+left selects the word before");
        typed(&mut f, "X");
        assert_eq!(f.string(), "Xwörld", "typing replaces the selection");
        typed(&mut f, &Edit::Undo.code(false, false).to_string());
        assert_eq!((f.string(), f.selection()), ("héllo wörld".to_string(), (0, 6)), "undo brings the selection back");
        typed(&mut f, &Edit::Redo.code(false, false).to_string());
        assert_eq!(f.string(), "Xwörld");
        // Typing joins one undo step; a word deleted is its own.
        typed(&mut f, &format!("{} ab", Edit::End.code(false, false)));
        typed(&mut f, &Edit::Backspace.code(false, true).to_string());
        assert_eq!(f.string(), "Xwörld ");
        typed(&mut f, &Edit::Undo.code(false, false).to_string());
        assert_eq!(f.string(), "Xwörld ab");
        typed(&mut f, &Edit::Undo.code(false, false).to_string());
        assert_eq!(f.string(), "Xwörld", "the typed ' ab' went in one step");
        // Shift+Home selects to the start; copy gives it, cut takes it out.
        let done = typed(&mut f, &format!("{}{}", Edit::Home.code(true, false), Edit::Copy.code(false, false)));
        assert_eq!(done[1], Done::Copy("Xwörld".into()));
        let done = typed(&mut f, &Edit::Cut.code(false, false).to_string());
        assert_eq!((done[0].clone(), f.string()), (Done::Cut("Xwörld".into()), String::new()));
        assert_eq!(
            typed(&mut f, &Edit::Backspace.code(false, false).to_string()),
            [Done::Nothing],
            "nothing to delete"
        );
    }

    #[test]
    fn a_field_holds_at_most_its_characters_and_every_edit_key_reads_back() {
        let mut f = Field::new(&"a".repeat(MAX_CHARS - 2));
        assert_eq!(f.insert(&['b'; 5]), Done::Changed);
        assert_eq!(f.text.len(), MAX_CHARS, "a paste is cut to the room left");
        assert_eq!(f.insert(&['c']), Done::Nothing);
        for e in Edit::ALL {
            for (shift, ctrl) in [(false, false), (true, false), (false, true), (true, true)] {
                let c = e.code(shift, ctrl);
                assert_eq!(Edit::decode(c), Some((e, shift, ctrl)));
                assert_eq!(Edit::read(&Edit::words(c).unwrap()), Some(c));
            }
        }
        assert_eq!(Edit::read("ctrl+up"), None);
        assert_eq!(Edit::decode('a'), None);
    }
}
