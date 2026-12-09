//! One fixed step of the studio (1/60 s): its keys, the UI, the view camera,
//! the game while it plays, the Files panel, then what the UI is handed.

use super::input::Input;
use super::{look, prefs, Studio};
use lumel::render::RenderSettings;

impl Studio {
    /// One fixed step (1/60 s): the studio's keys, the view camera, the UI, then the game if it plays.
    pub fn step(&mut self, input: &Input) {
        if let Some(size) = input.resize {
            self.size = (size.0.max(1), size.1.max(1));
        }
        let typing = self.field_focused();
        for &key in &input.keys {
            if !(typing && key.plain_letter()) {
                self.key(key, typing);
            }
        }
        self.publish_values();
        if input.click {
            self.menu_at(input);
        }
        let menus_before = self.open_menus();
        let stepped = self.step_ui(input, typing);
        if input.click {
            self.click_away(&menus_before);
        }
        self.react(&stepped, input);
        self.drag_handle(input);
        look::fly(self, input, typing);
        self.step_game(input, typing);
        self.files_step();
        self.publish();
    }

    /// The game plays in a window of its own, beside the studio.
    pub fn separate(&self) -> bool {
        self.playing.is_some() && self.prefs.play_in == prefs::PlayIn::Separate
    }

    /// Whether a text field has the keys now.
    pub fn field_focused(&self) -> bool {
        self.state.focused(&self.ui).is_some_and(|f| self.ui.nodes[f].edit.is_some())
    }

    /// The UI's step with this step's mouse and typing.
    fn step_ui(&mut self, input: &Input, typing: bool) -> lumel::ui::Stepped {
        use lumel::control::UiKey;
        let mut ui_input = lumel::control::Input::default();
        // A click where the mouse already rests still lands on what is under it.
        let pressing = input.click || input.release || input.right_down;
        ui_input.pointer = if pressing { input.pointer.or(self.state.pointer) } else { input.pointer };
        ui_input.wheel = input.wheel;
        ui_input.resize = input.resize.map(|(w, h)| [w.min(u16::MAX as usize) as u16, h.min(u16::MAX as usize) as u16]);
        let presses =
            [(input.click, UiKey::Click), (input.release, UiKey::Release), (input.right_down, UiKey::RightClick)];
        for (on, key) in presses {
            if on {
                ui_input = ui_input.press_ui(key);
            }
        }
        // A field moves its caret and submits with these keys itself (`typed`).
        for key in input.keys.iter().filter_map(|k| k.ui_key()).filter(|_| !typing) {
            ui_input = ui_input.press_ui(key);
        }
        self.state.typed = if typing { input.typed.clone() } else { String::new() };
        let mut settings = RenderSettings::default();
        lumel::ui::advance(&self.ui, &mut self.state, &mut self.store_player, &mut self.store, &ui_input, &mut settings)
    }

    /// The game's step while it plays and isn't paused.
    fn step_game(&mut self, input: &Input, typing: bool) {
        let Some(play) = &mut self.playing else { return };
        if play.paused {
            return;
        }
        // In a separate window the game takes that window's keys and mouse; the studio keeps its own.
        let game_input = match self.prefs.play_in == prefs::PlayIn::Separate {
            true => self.play_input.take().unwrap_or_default(),
            false => look::game_input(input, typing, self.flying, self.game.mouse().sensitivity),
        };
        let mut settings = self.settings;
        lumel::game::advance(&mut play.player, &mut self.game, &game_input, &mut settings);
        play.steps += 1;
        self.collect_script_lines();
    }

    /// New script prints and errors go to the output.
    fn collect_script_lines(&mut self) {
        let Some(play) = &mut self.playing else { return };
        let lines = self.game.script_lines();
        // (Both lists stop growing at 1000 lines; a run that long shows no more of them here.)
        if (lines.log.len(), lines.errors.len()) == play.seen {
            return;
        }
        let (seen_log, seen_err) = play.seen;
        let log: Vec<String> = lines.log.iter().skip(seen_log).cloned().collect();
        let errors: Vec<String> = lines.errors.iter().skip(seen_err).cloned().collect();
        play.seen = (lines.log.len(), lines.errors.len());
        for l in log {
            self.say("info", l);
        }
        for e in errors {
            self.say("error", e);
        }
    }
}
