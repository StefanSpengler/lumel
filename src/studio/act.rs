//! Doing what the person asked: shortcut keys, and what a UI step reports.
//! Buttons in the `.ui` files say what they do with `press set value NAME
//! ARG` (`pick 3`, `mode play`); fields with `edit vI_K` are read when Enter
//! is pressed or the focus leaves them; drags arrive as `drag PATH DX DY`.
//!
//! | NAME ARG            | does |
//! |---|---|
//! | `pick K`            | select tree row K (Ctrl adds or removes it, Shift adds the run from the last pick) |
//! | `fold K`            | fold or open row K's children |
//! | `mode edit|play`    | Stop / Play |
//! | `pause` `step`      | pause or resume; one step while paused |
//! | `toggle K`          | flip property row K (on/off) |
//! | `view NAME`         | what the view draws: lit, shadow, objects, depth, normals |
//! | `play_in view|window` | where Play runs the game |
//! | `view_click 1`      | a click in the view: grab the handle under the mouse, else pick what is there |
//! | `tool move|rotate|scale` | which handles show (W, E, R) |
//! | `space world|local` | the handles follow the world's axes or the object's own |
//! | `snap 1`            | snapping on or off |
//! | `snap_step move|turn|size N` | a tool's snap step |
//! | `clear_output 1`    | empty the output panel |
//! | `tab PANEL K`       | show the Kth tab of the place PANEL sits in (dragging a tab moves the panel: `panes.rs`) |
//!
//! Enter in the find field runs a command when the text is one: `Reset layout`.

use super::input::{Input, Key};
use super::prefs::PlayIn;
use super::{look, Playing, Studio};
use lumel::control::command::Command;
use lumel::control::Player;
use lumel::ui::{Request, Stepped};

/// The find field.
const FIND: &str = "studio/top/find/field";

impl Studio {
    /// Runs `text` if it names a command (any case); whether it did.
    pub fn command(&mut self, text: &str) -> bool {
        match text.trim().to_ascii_lowercase().as_str() {
            "reset layout" => self.reset_layout(),
            _ => return false,
        }
        true
    }

    pub(super) fn key(&mut self, key: Key, typing: bool) {
        match key {
            Key::Save => self.save(),
            Key::Undo if !typing => self.undo(true),
            Key::Redo if !typing => self.undo(false),
            Key::Escape => self.escape(),
            Key::Frame => look::frame_selected(self),
            Key::Play => match &mut self.playing {
                Some(p) => p.paused = !p.paused,
                None => self.play(),
            },
            Key::Stop => self.stop(),
            Key::Step => self.step_once(),
            Key::Find => {
                if let Some(f) = self.ui.find(FIND) {
                    self.state.focus_on(&self.ui, f);
                }
            }
            Key::SelectAll if !typing => self.selected = self.doc.file.objects.iter().map(|o| o.name.clone()).collect(),
            // W and E also fly the view while the right button is held.
            Key::MoveTool | Key::RotateTool | Key::ScaleTool if !typing && !self.flying && self.playing.is_none() => {
                use super::handles::Tool;
                self.tool = match key {
                    Key::MoveTool => Tool::Move,
                    Key::RotateTool => Tool::Rotate,
                    _ => Tool::Scale,
                };
            }
            _ => {}
        }
    }

    /// Whether the window may close now: unsaved edits warn once, and again after any newer edit.
    pub fn may_close(&mut self) -> bool {
        if !self.doc.dirty() || self.close_warned == Some(self.doc.version()) {
            return true;
        }
        self.close_warned = Some(self.doc.version());
        self.say("warning", "Unsaved edits: Ctrl+S saves them; close again to leave without saving".into());
        false
    }

    pub fn save(&mut self) {
        match self.doc.save() {
            Ok(bytes) => {
                let name = self.doc.save_to.clone();
                self.say("info", format!("Saved {name} ({bytes} bytes)"));
            }
            Err(e) => self.say("error", e),
        }
    }

    fn undo(&mut self, back: bool) {
        if self.playing.is_some() {
            return;
        }
        let done = if back { self.doc.undo() } else { self.doc.redo() };
        if done {
            self.rebuild();
        }
    }

    fn escape(&mut self) {
        if let Some(f) = self.state.focused(&self.ui).filter(|&f| self.ui.nodes[f].edit.is_some()) {
            // Leave the field without keeping what was typed.
            self.typed.clear();
            self.state.focus[self.ui.nodes[f].screen] = None;
            self.focused = None;
            return;
        }
        for name in super::menus::MENUS {
            if let Some(menu) = self.ui.screen(name).filter(|s| self.state.stack.contains(s)) {
                self.state.stack.retain(|&s| s != menu);
                return;
            }
        }
        self.selected.clear();
    }

    pub fn play(&mut self) {
        if self.playing.is_some() {
            return;
        }
        self.rebuild_with(false);
        let mut player = Player::new(self.game.start_camera(), 0.0, false);
        player.set_mode(self.game.mode());
        self.game.start(&mut player);
        // No output line: the mode switch shows it.
        self.playing = Some(Playing { player, paused: false, steps: 0, seen: (0, 0) });
    }

    pub fn stop(&mut self) {
        if self.playing.take().is_some() {
            self.rebuild();
        }
    }

    fn step_once(&mut self) {
        let Some(p) = &mut self.playing else { return };
        if !p.paused {
            return;
        }
        let mut settings = self.settings;
        lumel::game::advance(&mut p.player, &mut self.game, &lumel::control::Input::default(), &mut settings);
        p.steps += 1;
    }

    /// What the UI's step reported.
    pub(super) fn react(&mut self, stepped: &Stepped, input: &Input) {
        for request in &stepped.requests {
            match request {
                Request::Text { name, text } => {
                    if name == "find" {
                        self.filter = text.clone();
                    } else {
                        self.keep_typed(name, text);
                    }
                }
                Request::Command(Command::SetValue { name, text }) => self.button(name, text, input),
                _ => {}
            }
        }
        for line in &stepped.ui {
            let mut words = line.split(' ');
            match (words.next(), words.next()) {
                (Some("submit"), Some(path)) => {
                    if path == FIND && self.command(&self.filter.clone()) {
                        self.filter.clear();
                        self.set_pub("find", "");
                    }
                    self.commit(path);
                    // Enter is done with the field: the studio's keys (Ctrl+Z...) work again.
                    if let Some(f) = self.ui.find(path) {
                        self.state.focus[self.ui.nodes[f].screen] = None;
                    }
                }
                (Some("drag"), Some(path)) => {
                    let n: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
                    if let [dx, dy] = n[..] {
                        if !self.drag_tab(path, dx, dy) {
                            self.dragged(path, dx, dy);
                        }
                    }
                }
                (Some("drop"), _) => {
                    self.drop_tab();
                    self.dropped()
                }
                _ => {}
            }
        }
        // A field the focus left keeps what was typed in it.
        let now = self.state.focused(&self.ui).filter(|&f| self.ui.nodes[f].edit.is_some());
        if let Some(before) = self.focused.filter(|&b| Some(b) != now) {
            let path = self.ui.nodes[before].path.clone();
            self.commit(&path);
        }
        self.focused = now;
    }

    fn button(&mut self, name: &str, arg: &str, input: &Input) {
        let k = arg.parse::<usize>().ok().filter(|&k| k >= 1).map(|k| k - 1);
        // A tree row on screen is a row of the whole tree from its first row in sight.
        let tree_row = k.map(|k| k + self.tree_first);
        match (name, k) {
            ("pick", Some(_)) => self.pick_row(tree_row.unwrap_or(0), input.ctrl, input.shift),
            ("fold", Some(_)) => {
                if let Some(row) = tree_row.and_then(|k| self.tree.get(k)) {
                    let name = row.name.clone();
                    match self.folded.iter().position(|f| *f == name) {
                        Some(i) => _ = self.folded.remove(i),
                        None => self.folded.push(name),
                    }
                }
            }
            ("toggle", Some(k)) => {
                if let Some(row) = self.props.get(k).cloned() {
                    let flipped = if row.fields.first().is_some_and(|f| f.1 == "on") { "off" } else { "on" };
                    self.edit(&row.keyword, flipped, None);
                }
            }
            ("mode", _) if arg == "play" => self.play(),
            ("mode", _) if arg == "edit" => self.stop(),
            ("pause", _) => self.key(Key::Play, false),
            ("step", _) => self.step_once(),
            ("view", _) => {
                let view = lumel::render::View::from_name(arg).unwrap_or_default();
                self.settings.view = view;
                self.hide("views");
            }
            ("play_in", _) => {
                self.prefs.play_in = PlayIn::from_name(arg).unwrap_or(PlayIn::View);
                self.hide("playmenu");
            }
            ("view_click", _) => {
                if !self.grab_handle() {
                    look::pick(self, input.ctrl)
                }
            }
            ("tool", _) => self.tool = super::handles::Tool::from_name(arg).unwrap_or(self.tool),
            ("space", _) => self.local = arg == "local",
            ("snap", _) => self.prefs.snap.on = !self.prefs.snap.on,
            ("snap_step", _) => {
                self.set_snap_step(arg);
                self.hide("snapmenu");
            }
            ("clear_output", _) => self.output.clear(),
            ("tab", _) => self.click_tab(arg),
            _ => {}
        }
    }

    fn hide(&mut self, screen: &str) {
        if let Some(s) = self.ui.screen(screen) {
            self.state.stack.retain(|&x| x != s);
        }
    }

    /// Selects tree row `k`: alone, toggled in (ctrl), or the run from the last pick (shift).
    fn pick_row(&mut self, k: usize, ctrl: bool, shift: bool) {
        let Some(name) = self.tree.get(k).map(|r| r.name.clone()) else { return };
        self.select(&name, ctrl, shift);
    }

    pub fn select(&mut self, name: &str, ctrl: bool, shift: bool) {
        let last = self.selected.last().and_then(|l| self.tree.iter().position(|r| &r.name == l));
        let here = self.tree.iter().position(|r| r.name == name);
        match (ctrl, shift, last, here) {
            (_, true, Some(a), Some(b)) => {
                let had: std::collections::HashSet<String> = self.selected.iter().cloned().collect();
                let run = self.tree[a.min(b)..=a.max(b)].iter().filter(|r| !had.contains(&r.name));
                let names: Vec<String> = run.map(|r| r.name.clone()).collect();
                self.selected.extend(names);
            }
            (true, _, _, _) => match self.selected.iter().position(|s| s == name) {
                Some(i) => _ = self.selected.remove(i),
                None => self.selected.push(name.to_string()),
            },
            _ => self.selected = vec![name.to_string()],
        }
    }
}
