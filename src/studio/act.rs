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
//! | `view_click 1`      | a click in the view: pick what is under the mouse |
//! | `clear_output 1`    | empty the output panel |

use super::input::{Input, Key};
use super::prefs::PlayIn;
use super::{look, Playing, Studio};
use lumel::control::command::Command;
use lumel::control::Player;
use lumel::ui::{Request, Stepped};

/// Text typed into a property field, with the object and row it was typed
/// for: a click elsewhere may change the selection before it is kept.
#[derive(Clone, Debug)]
pub struct Typed {
    /// The field's value name (`v2_3`).
    pub name: String,
    pub text: String,
    pub object: String,
    pub row: super::rows::PropRow,
}

impl Studio {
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
                if let Some(f) = self.ui.find("studio/top/find/field") {
                    self.state.focus[self.ui.nodes[f].screen] = Some(f);
                }
            }
            Key::SelectAll if !typing => self.selected = self.doc.file.objects.iter().map(|o| o.name.clone()).collect(),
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
        self.rebuild();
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
                    self.commit(path);
                    // Enter is done with the field: the studio's keys (Ctrl+Z...) work again.
                    if let Some(f) = self.ui.find(path) {
                        self.state.focus[self.ui.nodes[f].screen] = None;
                    }
                }
                (Some("drag"), Some(path)) => {
                    let n: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
                    if let [dx, dy] = n[..] {
                        self.dragged(path, dx, dy);
                    }
                }
                (Some("drop"), _) => self.dropped(),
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
        match (name, k) {
            ("pick", Some(k)) => self.pick_row(k, input.ctrl, input.shift),
            ("fold", Some(k)) => {
                if let Some(row) = self.tree.get(k) {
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
            ("view_click", _) => look::pick(self, input.ctrl),
            ("clear_output", _) => self.output.clear(),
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
                for r in &self.tree[a.min(b)..=a.max(b)] {
                    if !self.selected.contains(&r.name) {
                        self.selected.push(r.name.clone());
                    }
                }
            }
            (true, _, _, _) => match self.selected.iter().position(|s| s == name) {
                Some(i) => _ = self.selected.remove(i),
                None => self.selected.push(name.to_string()),
            },
            _ => self.selected = vec![name.to_string()],
        }
    }

    /// Sets the selected object's line `keyword` to `rest`; a refused edit goes to the output.
    pub(super) fn edit(&mut self, keyword: &str, rest: &str, merge: Option<&str>) {
        let [object] = &self.selected[..] else { return };
        let object = object.clone();
        self.edit_object(&object, keyword, rest, merge);
    }

    /// Sets `object`'s line `keyword` to `rest` (nothing while playing).
    fn edit_object(&mut self, object: &str, keyword: &str, rest: &str, merge: Option<&str>) {
        if self.playing.is_some() {
            return;
        }
        match self.doc.set(object, keyword, rest, merge) {
            Ok(()) => self.rebuild(),
            Err(e) => self.say("error", format!("{object}: {e}")),
        }
    }

    /// Property row `row`'s line with field `i` set to `text`.
    pub(super) fn row_line(row: &super::rows::PropRow, i: usize, text: &str) -> Option<(String, String)> {
        let mut words: Vec<String> = row.fields.iter().map(|f| f.1.clone()).collect();
        *words.get_mut(i)? = text.trim().to_string();
        Some((row.keyword.clone(), words.join(" ")))
    }

    /// Keeps a field's text with the object and row on screen now (`vI_K`: field I of row K).
    fn keep_typed(&mut self, name: &str, text: &str) {
        let k = name.split_once('_').and_then(|(_, k)| k.parse::<usize>().ok()).filter(|&k| k >= 1);
        let (Some(k), [object]) = (k, &self.selected[..]) else { return };
        let Some(row) = self.props.get(k - 1).cloned() else { return };
        let typed = Typed { name: name.to_string(), text: text.to_string(), object: object.clone(), row };
        self.typed.retain(|t| t.name != name);
        self.typed.push(typed);
    }

    /// A field's typed text goes into the file (`submit` or the focus leaving it),
    /// on the object it was typed for.
    fn commit(&mut self, path: &str) {
        let Some(f) = self.ui.find(path) else { return };
        let Some(name) = self.ui.nodes[f].edit.clone() else { return };
        let Some(i) = self.typed.iter().position(|t| t.name == name) else { return };
        let typed = self.typed.remove(i);
        let field = name.strip_prefix('v').and_then(|r| r.split_once('_')).and_then(|(f, _)| f.parse::<usize>().ok());
        let Some(field) = field.filter(|&f| f >= 1) else { return };
        if let Some((keyword, rest)) = Self::row_line(&typed.row, field - 1, &typed.text) {
            self.edit_object(&typed.object, &keyword, &rest, None);
        }
    }
}
