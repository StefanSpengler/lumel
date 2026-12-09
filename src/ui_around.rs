//! The session's side of what scripts see and ask of the game around the
//! world (`game::outside`): before a step it tells the game what the UI
//! holds and shows, what plays, the buses and the player settings
//! ([`Session::tell`]); after it (and before the tell, for what a scene
//! asked as it loaded, a switched-to one's too), it carries out the scripts'
//! asks the way the UI's own actions run ([`Session::carry_out`]: UI actions
//! through `ui::run_action`, element lines through `ui::set_line`, sounds
//! and buses through [`GameSound`](lumel::sound::GameSound), settings into
//! the UI state, the mouse and the renderer's settings), and hands the
//! step's UI happenings to the scripts ([`Session::report_ui`]: `ui(what,
//! path, data)`, `value_changed`). Only for scenes with scripts.
//! (binary only; a part of `ui_run`)

use super::Session;
use lumel::control::Player;
use lumel::game::outside::{Ask, BusInfo, Outside, UiInfo};
use lumel::game::{Event, Game};
use lumel::render::RenderSettings;
use lumel::scene_file::Mouse;
use lumel::script::Value;
use lumel::ui::{Request, Stepped, Ui};
use std::rc::Rc;

/// What `ui` holds as scripts see it: every path (screens first), labels, fields.
fn ui_info(ui: &Ui) -> UiInfo {
    let screens: Vec<String> = ui.screens.iter().map(|&n| ui.nodes[n].path.clone()).collect();
    let mut paths = screens.clone();
    let others = ui.nodes.iter().enumerate().filter(|(i, _)| !ui.screens.contains(i));
    paths.extend(others.map(|(_, n)| n.path.clone()));
    let labels = ui.nodes.iter().filter_map(|n| Some((n.path.clone(), n.label.clone()?))).collect();
    let fields = ui.nodes.iter().filter_map(|n| Some((n.path.clone(), n.edit.clone()?))).collect();
    UiInfo { paths, screens, labels, fields }
}

/// Seconds as whole steps.
fn steps(seconds: f32) -> u32 {
    (seconds * lumel::control::STEPS_PER_SECOND as f32).round() as u32
}

impl Session {
    /// Tells `game` what is around it now (before its step).
    pub(super) fn tell(&mut self, game: &mut Game, settings: &RenderSettings, player: &Player) {
        if !game.has_scripts() {
            return;
        }
        if self.sound.music_wants_handle() {
            self.sound.name_music(game.new_sound_handle());
        }
        let info = self.ui_info.get_or_insert_with(|| Rc::new(ui_info(&self.ui))).clone();
        let (ui, state) = (&self.ui, &self.state);
        let mouse = self.mouse(game);
        let pointer = self.pointer.map(|[x, y]| [x as f32, y as f32]);
        // The ray through the pointer from the camera that is seen, over the whole picture.
        let ray = pointer.map(|[x, y]| {
            let (w, h) = (state.size.0.max(1) as f32, state.size.1.max(1) as f32);
            let (ndc_x, ndc_y) = ((x + 0.5) / w * 2.0 - 1.0, 1.0 - (y + 0.5) / h * 2.0);
            game.view(player).ray(w / h, ndc_x, ndc_y)
        });
        let lines = state.lines.iter().map(|(node, keyword, args, quoted)| {
            let words = quoted.as_ref().map_or_else(|| args.clone(), |q| vec![q.clone()]);
            (ui.nodes[*node].path.clone(), keyword.clone(), words)
        });
        let outside = Outside {
            known: true,
            ui: info,
            shown: state.stack.iter().map(|&s| ui.screen_node(s).path.clone()).collect(),
            focus: state.focused(ui).map(|f| ui.nodes[f].path.clone()),
            lines: lines.collect(),
            cues: self.sound.cue_names(),
            cue_kinds: self.sound.cue_kinds(),
            sounds: self.sound.script_sounds(),
            buses: self
                .sound
                .bus_list()
                .into_iter()
                .map(|(name, parent, volume, muted)| BusInfo { name, parent, volume, muted })
                .collect(),
            settings: vec![
                Value::Num(state.text_size as f64),
                Value::Num(state.ui_scale as f64),
                Value::Num(mouse.sensitivity as f64),
                Value::Bool(mouse.invert_y),
                Value::Bool(settings.shadows),
                Value::text(game.cursor().name()),
            ],
            pointer,
            ray,
        };
        game.set_outside(outside);
    }

    /// Carries out what the scripts asked (see the module doc); what the UI
    /// did goes into `out`, and what failed into its events as errors.
    pub(super) fn carry_out(&mut self, game: &mut Game, settings: &mut RenderSettings, out: &mut Stepped) {
        // Another game than the last (each gives handles from 1): the old one's sounds end.
        if self.sound_game != Some(game.serial()) {
            if self.sound_game.is_some() {
                self.sound.new_game();
            }
            self.sound_game = Some(game.serial());
        }
        let gone = |found: bool, handle: u32| found.then_some(()).ok_or(format!("no sound has the handle {handle}"));
        for ask in game.take_asks() {
            let done = match ask {
                Ask::Sound { handle, cue, start } => self.sound.play_handle(handle, &cue, start),
                Ask::SoundVolume { handle, volume, seconds, ease, stop } => {
                    gone(self.sound.fade_sound(handle, volume, steps(seconds), ease, stop), handle)
                }
                Ask::SoundAt { handle, at } => gone(self.sound.move_sound(handle, at), handle),
                Ask::BusVolume { bus, volume, relative, seconds, ease } => {
                    self.sound.fade_bus(&bus, volume * 100.0, relative, steps(seconds), ease)
                }
                Ask::BusMuted { bus, muted } => self.sound.mute_bus(&bus, muted),
                Ask::StopCue { cue, seconds } => {
                    self.sound.stop_cue(&cue, steps(seconds));
                    Ok(())
                }
                Ask::Ui(action) => lumel::ui::run_action(&self.ui, &mut self.state, &action, out),
                Ask::Focus(path) => lumel::ui::focus_path(&self.ui, &mut self.state, &path, out),
                Ask::UiLine { path, keyword, args, quoted } => {
                    lumel::ui::set_line(&self.ui, &mut self.state, &path, &keyword, args, quoted)
                }
                Ask::Setting(name, value) => {
                    self.set_setting(game, settings, name, &value);
                    Ok(())
                }
                Ask::Quit => {
                    out.requests.push(Request::Quit);
                    Ok(())
                }
            };
            if let Err(what) = done {
                out.events.push(Event::Error(format!("script: {what}")));
            }
        }
    }

    fn set_setting(&mut self, game: &Game, settings: &mut RenderSettings, name: &str, value: &Value) {
        let mouse = self.mouse(game);
        match (name, value) {
            ("text_size", Value::Num(n)) => self.state.text_size = *n as u16,
            ("ui_scale", Value::Num(n)) => self.state.ui_scale = *n as u16,
            ("sensitivity", Value::Num(n)) => self.mouse = Some(Mouse { sensitivity: *n as f32, ..mouse }),
            ("invert_y", Value::Bool(on)) => self.mouse = Some(Mouse { invert_y: *on, ..mouse }),
            ("shadows", Value::Bool(on)) => settings.shadows = *on,
            _ => {}
        }
    }

    /// Hands what the UI did this step to the scripts (after the field texts became values).
    pub(super) fn report_ui(&self, game: &mut Game, stepped: &Stepped) {
        if !game.has_scripts() {
            return;
        }
        for line in &stepped.ui {
            let mut words = line.split_whitespace();
            let (Some(what), Some(path)) = (words.next(), words.next()) else { continue };
            let numbers: Vec<f64> = words.filter_map(|w| w.parse().ok()).collect();
            let edits = self.ui.find(path).and_then(|i| self.ui.nodes[i].edit.clone());
            let text = edits.as_ref().and_then(|name| game.value(name)).map(|v| match v {
                Value::Str(s) => s.to_string(),
                other => {
                    let mut out = String::new();
                    lumel::script::value::show(other, &mut |_| String::new(), &[], &mut out);
                    out
                }
            });
            let data = match (what, &text, numbers.as_slice()) {
                ("change" | "submit", Some(t), _) => Value::text(t),
                (_, _, [dx, dy]) => Value::Vec([*dx, *dy, 0.0]),
                _ => Value::Nil,
            };
            game.ui_event(what, path, data);
            if let ("change", Some(name), Some(t)) = (what, &edits, &text) {
                game.value_changed(name, t, path);
            }
        }
    }
}
