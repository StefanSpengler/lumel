//! A scene's input bindings in the running game (`control::bind` reads
//! them): each step, before the player moves, every `bind` line whose input
//! fired runs its action in file order. A command runs here (`Game::run`;
//! an `add` scaled by the wheel's notches or the mouse's counts), `camera
//! NAME` asks for that camera, and a UI action waits for the UI, which
//! takes it after the step (`Game::take_ui_actions`). Only the step's input
//! counts, so a replay fires the same bindings.

use super::Game;
use crate::control::bind::{fired, BindAction, BindInput, Binding, Cursor};
use crate::control::command::Command;
use crate::control::Input;

/// What the game keeps of a scene's bindings.
#[derive(Clone, Debug, Default)]
pub struct Binds {
    pub list: Vec<Binding>,
    pub cursor: Cursor,
    /// UI actions fired and not yet taken by the UI, as their words.
    asked: Vec<Vec<String>>,
}

impl Binds {
    pub fn new(list: Vec<Binding>, cursor: Cursor) -> Binds {
        Binds { list, cursor, asked: Vec::new() }
    }
}

impl Game {
    /// Fires the bindings `input` triggers (see the module doc); only the
    /// UI's with `ui_only` (a menu has the keys: a key may still close it).
    pub fn bind_step(&mut self, input: &Input, ui_only: bool) {
        if self.keys_read != 0 {
            // What scripts read with `held` and `pressed`: a menu that has the keys lets only releases through.
            let down = if ui_only { 0 } else { input.bound_down & self.keys_read };
            if down != 0 || input.bound_up != 0 {
                self.keys_held = (self.keys_held | down) & !input.bound_up;
                (self.keys_down, self.keys_step) = (down, self.steps + 1);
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
                BindAction::Command(Command::Add { kind, name, prop, amount }) => {
                    let amount = amount.map(|a| a * n as f32);
                    let _ = self.run(&Command::Add { kind, name, prop, amount });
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
    pub fn key(&self, b: crate::control::bind::Button, pressed: bool) -> bool {
        match pressed {
            true => self.keys_step == self.steps && self.keys_down & b.bit() != 0,
            false => self.keys_held & b.bit() != 0,
        }
    }

    /// The scene's `cursor` line (free when it has none).
    pub fn cursor(&self) -> Cursor {
        self.binds.cursor
    }
}
