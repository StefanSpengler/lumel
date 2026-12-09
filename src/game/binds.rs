//! A scene's input bindings in the running game (`control::bind` reads
//! them): each step, before the player moves, every `bind` line whose input
//! fired runs its action in file order. A command runs here (`Game::run`;
//! an `add` scaled by the wheel's notches or the mouse's counts), `camera
//! NAME` asks for that camera, and a UI action waits for the UI, which
//! takes it after the step (`Game::take_ui_actions`). Only the step's input
//! counts, so a replay fires the same bindings. `move` lines are held, not
//! fired: the window asks [`Game::held_moves`] which move keys the held
//! buttons make, and the step's input holds those. `bind` and `unbind`
//! commands change the list while the game runs.

use super::Game;
use crate::control::bind::{default_button, fired, BindAction, BindInput, Binding, Button, Cursor, Unbind, MOVES};
use crate::control::command::Command;
use crate::control::{Input, Key};

/// What the game keeps of a scene's bindings.
#[derive(Clone, Debug, Default)]
pub struct Binds {
    pub list: Vec<Binding>,
    pub cursor: Cursor,
    /// UI actions fired and not yet taken by the UI, as their words.
    asked: Vec<Vec<String>>,
    /// Buttons scripts hear while their default job stays (`watch`): the
    /// window reports them as bound ones but still does what they do.
    pub(super) seen: u64,
    /// Read buttons that went up in the step `keys_step` (`released`).
    up: u64,
}

/// Most bindings a scene keeps (its `bind` lines and those scripts add).
pub const MAX_BINDINGS: usize = 256;

impl Binds {
    pub fn new(list: Vec<Binding>, cursor: Cursor) -> Binds {
        Binds { list, cursor, ..Binds::default() }
    }
}

impl Game {
    /// Fires the bindings `input` triggers (see the module doc); only the
    /// UI's with `ui_only` (a menu has the keys: a key may still close it).
    pub fn bind_step(&mut self, input: &Input, ui_only: bool) {
        let heard = self.keys_read | self.binds.seen;
        if heard != 0 {
            // What scripts read with `held` and `pressed`: a menu that has the keys lets only releases through.
            let down = if ui_only { 0 } else { input.bound_down & heard };
            if down != 0 || input.bound_up != 0 {
                self.keys_held = (self.keys_held | down) & !input.bound_up;
                (self.keys_down, self.keys_step) = (down, self.steps + 1);
                self.binds.up = input.bound_up & heard;
            }
        }
        if self.binds.list.is_empty() || *input == input.without_bound() {
            return;
        }
        for i in 0..self.binds.list.len() {
            let n = fired(&self.binds.list[i], input);
            if n == 0 || ui_only && !matches!(self.binds.list[i].action, BindAction::Ui(_)) {
                continue;
            }
            match self.binds.list[i].action.clone() {
                BindAction::Command(Command::Add { kind, name, prop, amount, from }) => {
                    let amount = amount.map(|a| a * n as f32);
                    let _ = self.run(&Command::Add { kind, name, prop, amount, from });
                }
                BindAction::Command(Command::AddObject { name, prop, amount }) => {
                    let amount = amount.map(|a| a * n as f32);
                    let _ = self.run(&Command::AddObject { name, prop, amount });
                }
                BindAction::Command(command) => {
                    let _ = self.run(&command);
                }
                BindAction::Camera(name) => {
                    let _ = self.use_camera(&name);
                }
                BindAction::Ui(words) => self.binds.asked.push(words),
                // Held, not fired: the window asks `held_moves`.
                BindAction::Move(_) | BindAction::None => {}
            }
        }
    }

    /// The move keys the player holds when the buttons in `down` ([`Button`]
    /// bits) are held: each held button's `move` lines, and the default move
    /// ([`MOVES`]: W forward...) of a held button no bind line names.
    pub fn held_moves(&self, down: u64) -> Vec<Key> {
        let mut keys = Vec::new();
        for (_, key, name) in MOVES {
            let button = Button::from_name(name).expect("every default is a button");
            if down & button.bit() != 0 && !self.binds(BindInput::Button(button)) {
                keys.push(key);
            }
        }
        for b in &self.binds.list {
            if let (BindInput::Button(button), BindAction::Move(key)) = (b.input, &b.action) {
                if down & button.bit() != 0 && !keys.contains(key) {
                    keys.push(*key);
                }
            }
        }
        keys
    }

    /// The button that makes move `key` now (a `key-*` scene property): the
    /// first `move` line's, else its default button if nothing binds that, else `none`.
    pub fn move_button(&self, key: Key) -> &'static str {
        let line = self.binds.list.iter().find_map(|b| match (b.input, &b.action) {
            (BindInput::Button(button), BindAction::Move(k)) if *k == key => Some(button.name()),
            _ => None,
        });
        let default = default_button(key);
        line.or_else(|| (!self.binds(BindInput::Button(default))).then(|| default.name())).unwrap_or("none")
    }

    /// Makes `button` (a button's name, or `none`) the one button that makes move `key`.
    pub(super) fn set_move_button(&mut self, key: Key, button: &str) {
        self.unbind(Unbind::Move(key));
        if let Some(b) = Button::from_name(button) {
            self.binds.list.push(Binding {
                input: BindInput::Button(b),
                release: false,
                action: BindAction::Move(key),
            });
        }
    }

    /// Takes bindings away (`unbind`): an input's lines, or every way to make a move.
    pub(super) fn unbind(&mut self, what: Unbind) {
        match what {
            Unbind::Input(input) => self.binds.list.retain(|b| b.input != input),
            Unbind::Move(key) => {
                self.binds.list.retain(|b| b.action != BindAction::Move(key));
                let button = BindInput::Button(default_button(key));
                if !self.binds(button) {
                    self.binds.list.push(Binding { input: button, release: false, action: BindAction::None });
                }
            }
        }
    }

    /// The UI actions bindings fired since the last call, in order (the UI runs them).
    pub fn take_ui_actions(&mut self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.binds.asked)
    }

    /// Whether a `bind` line listens to `input` (the window then gives it
    /// to the bindings instead of its default job).
    pub fn binds(&self, input: BindInput) -> bool {
        let read = matches!(input, BindInput::Button(b) if self.keys_read & b.bit() != 0);
        read || self.binds.list.iter().any(|b| b.input == input)
    }

    /// Whether button `b` is held now, or (`pressed`) went down in this
    /// step: what scripts' `held` and `pressed` ask. Only buttons a script
    /// names as a text (`held("e")`) are watched, as a `bind` line's are.
    pub fn key(&self, b: Button, how: crate::script::host::Input) -> bool {
        use crate::script::host::Input as How;
        match how {
            How::Pressed => self.keys_step == self.steps && self.keys_down & b.bit() != 0,
            How::Released => self.keys_step == self.steps && self.binds.up & b.bit() != 0,
            How::Held => self.keys_held & b.bit() != 0,
        }
    }

    /// Listens to button `b` from now on, as a key a script names as a
    /// text is from the start (a name worked out while running).
    pub(super) fn listen_key(&mut self, b: Button) {
        if (self.keys_read | self.binds.seen) & b.bit() == 0 {
            self.keys_read |= b.bit();
        }
    }

    /// The scripts hear button `b` and it keeps its default job (`watch`).
    pub(super) fn watch_key(&mut self, b: Button) {
        self.binds.seen |= b.bit();
        self.keys_read &= !b.bit();
    }

    /// Whether scripts hear button `b` while it keeps its default job: the
    /// window then reports it as it does bound buttons, and does its job too.
    pub fn hears(&self, b: Button) -> bool {
        self.binds.seen & b.bit() != 0
    }

    /// The scene's `cursor` line (free when it has none).
    pub fn cursor(&self) -> Cursor {
        self.binds.cursor
    }
}
