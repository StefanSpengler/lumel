//! What a script asks of the game around the world, carried out: the
//! [`Ask`]s and [`Query`]s of `script::game_api` and `script::input_api`
//! (`script_host.rs` hands them here), and the lines and labels of
//! `script::draw_api` (into the scene's marks). The tables (`get_T`,
//! `set_T`, `T_names`): timers and tracks are the world's own, run as their
//! commands (`start-timer`, `play-track`) do; sounds, buses and the UI go to
//! the stepper (`outside.rs`), checked against what it said exists, and are
//! written into the game's [`Outside`](super::outside::Outside) at once so
//! a script reads back what it set. Keys, bindings, kept values and the
//! cursor are the world's own.

use super::outside::{Ask as Out, SoundInfo};
use super::schema::SETTINGS;
use super::{Ease, Game};
use crate::control::bind::{Button, Cursor};
use crate::control::command::Command;
use crate::math::Vec3;
use crate::script::host::{Ask, Query, SoundOptions, Table};
use crate::script::Value;
use crate::ui::Action;

/// Sounds the game's view keeps between the stepper's tells (as many as the sound keeps).
const MAX_SOUNDS: usize = 256;

fn button(key: &str) -> Result<Button, String> {
    Button::from_name(key).ok_or_else(|| format!("no key or button called {key}"))
}

fn ease(name: &str) -> Result<Ease, String> {
    Ease::from_name(name).ok_or_else(|| format!("no ease called {name} (eases: linear, in, out, in-out)"))
}

/// One word, as timers and values are named.
fn word(what: &str, name: &str) -> Result<(), String> {
    match !name.is_empty() && name.len() <= 64 && !name.contains(char::is_whitespace) {
        true => Ok(()),
        false => Err(format!("'{name}' is not a {what} name (one word, at most 64 letters)")),
    }
}

fn point(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
}

fn vec_value(p: Vec3) -> Value {
    Value::Vec([p.x as f64, p.y as f64, p.z as f64])
}

/// A value as a .ui line's words (`set_ui`): numbers, on/off, words.
fn words(value: &Value) -> Result<Vec<String>, String> {
    let n = |x: &f64| format!("{x}");
    Ok(match value {
        Value::Num(x) => vec![n(x)],
        Value::Bool(b) => vec![if *b { "on" } else { "off" }.to_string()],
        Value::Str(s) => s.split_whitespace().map(str::to_string).collect(),
        Value::Vec(v) => v.iter().map(n).collect(),
        Value::List(l) => {
            let items = l.0.borrow();
            let numbers: Option<Vec<String>> =
                items.iter().map(|v| if let Value::Num(x) = v { Some(n(x)) } else { None }).collect();
            numbers.ok_or("a list for a UI line holds numbers only")?
        }
        other => return Err(format!("a UI line takes numbers, on/off or words, not a {}", other.ty().name())),
    })
}

/// A .ui line's words read back as a value: a number, numbers, on/off, or the words.
fn word_value(words: &[String]) -> Value {
    let numbers: Option<Vec<f64>> = words.iter().map(|w| w.parse().ok()).collect();
    match (numbers, words) {
        (Some(n), _) if n.len() == 1 => Value::Num(n[0]),
        (Some(n), _) if !n.is_empty() => Value::list(n.into_iter().map(Value::Num).collect()),
        (_, [w]) if w == "on" || w == "off" => Value::Bool(w == "on"),
        _ => Value::text(&words.join(" ")),
    }
}

impl Game {
    /// A bus of the game's tree by name (lowercase), or the message listing
    /// them (once the stepper said which exist; before, any bus name passes).
    pub(super) fn known_bus(&self, name: &str) -> Result<String, String> {
        let o = &self.around.outside;
        if let Some(b) = o.buses.iter().find(|b| b.name.eq_ignore_ascii_case(name)) {
            return Ok(b.name.clone());
        }
        if !o.known {
            return crate::audio::bus_name(name).map_err(|e| e.1);
        }
        let names: Vec<&str> = o.buses.iter().map(|b| b.name.as_str()).collect();
        let hint = crate::script::did_you_mean(name, names.iter().copied());
        Err(format!("there is no sound bus called {name}{hint} (buses: {})", names.join(", ")))
    }

    /// A cue a sound may play, or the message listing them (once the stepper said which exist).
    pub(super) fn known_cue(&self, cue: &str) -> Result<(), String> {
        let o = &self.around.outside;
        if !o.known || o.cues.iter().any(|c| c.eq_ignore_ascii_case(cue)) {
            return Ok(());
        }
        let hint = crate::script::did_you_mean(cue, o.cues.iter().map(String::as_str));
        match o.cues.is_empty() {
            true => Err(format!("there is no sound cue called {cue} (the scene and its UI declare none)")),
            false => Err(format!("there is no sound cue called {cue}{hint} (cues: {})", o.cues.join(", "))),
        }
    }

    /// A UI element that exists (`screen`: a screen), or the message saying there is none.
    fn known_element(&self, path: &str, screen: bool) -> Result<(), String> {
        let ui = &self.around.outside.ui;
        let list = if screen { &ui.screens } else { &ui.paths };
        if !self.around.outside.known || list.iter().any(|s| s == path) {
            return Ok(());
        }
        let hint = crate::script::did_you_mean(path, list.iter().map(String::as_str));
        match screen && ui.paths.iter().any(|p| p == path) {
            true => Err(format!("'{path}' is an element, not a screen (screens: {})", ui.screens.join(", "))),
            false if screen => Err(format!("the UI has no screen '{path}'{hint} (screens: {})", ui.screens.join(", "))),
            false => Err(format!("the UI has no element '{path}'{hint}")),
        }
    }

    /// Sound `handle` as last told, or the message saying no sound has it.
    fn sound(&self, handle: f64) -> Result<&SoundInfo, String> {
        let found = self.around.outside.sounds.iter().find(|s| s.handle as f64 == handle);
        found.ok_or_else(|| format!("no sound has the handle {handle} (play_sound gives them)"))
    }

    fn sound_mut(&mut self, handle: f64) -> Option<&mut SoundInfo> {
        self.around.outside.sounds.iter_mut().find(|s| s.handle as f64 == handle)
    }

    /// Writes a UI action's effect on what scripts see (shown screens, settings, buses) into the game's view.
    fn mirror_ui(&mut self, action: &Action) {
        let o = &mut self.around.outside;
        let setting = |name: &str| SETTINGS.iter().position(|s| s.0 == name).expect("a setting");
        let shift = |v: &Value, by: i32, relative: bool, (lo, hi): (i32, i32)| {
            let now = if let Value::Num(n) = v { *n as i32 } else { 0 };
            Value::Num((if relative { now + by } else { by }).clamp(lo, hi) as f64)
        };
        match action {
            Action::Show(s) => {
                o.shown.retain(|x| x != s);
                o.shown.push(s.clone());
            }
            Action::Hide(s) => o.shown.retain(|x| x != s),
            Action::Toggle(s) => match o.shown.iter().position(|x| x == s) {
                Some(i) => drop(o.shown.remove(i)),
                None => o.shown.push(s.clone()),
            },
            Action::TextSize { percent, relative } => {
                let i = setting("text_size");
                o.settings[i] = shift(&o.settings[i], *percent, *relative, crate::ui::TEXT_SIZES);
            }
            Action::UiScale { percent, relative } => {
                let i = setting("ui_scale");
                o.settings[i] = shift(&o.settings[i], *percent, *relative, crate::ui::UI_SCALES);
            }
            Action::Sensitivity(d) => o.settings[setting("sensitivity")] = Value::Num(*d as f64),
            Action::InvertY(on) => o.settings[setting("invert_y")] = Value::Bool(*on),
            _ => {}
        }
    }

    /// Checks a setting's new value and writes it (the cursor here, the rest for the stepper).
    fn set_setting(&mut self, name: &str, value: &Value) -> Result<(), String> {
        let Some(i) = SETTINGS.iter().position(|s| s.0 == name) else {
            let names: Vec<&str> = SETTINGS.iter().map(|s| s.0).collect();
            let hint = crate::script::did_you_mean(name, names.iter().copied());
            return Err(format!("there is no setting called {name}{hint} (settings: {})", names.join(", ")));
        };
        let (key, ty, _) = SETTINGS[i];
        if value.ty() != ty {
            return Err(format!("{key} takes a {}, not a {}", ty.name(), value.ty().name()));
        }
        let range = |(lo, hi): (i32, i32), n: f64| match n == n.trunc() && (lo as f64..=hi as f64).contains(&n) {
            true => Ok(()),
            false => Err(format!("{key} takes a whole number from {lo} to {hi}, got {n}")),
        };
        match (key, value) {
            ("text_size", Value::Num(n)) => range(crate::ui::TEXT_SIZES, *n)?,
            ("ui_scale", Value::Num(n)) => range(crate::ui::UI_SCALES, *n)?,
            ("sensitivity", Value::Num(n)) if !(*n > 0.0 && *n <= 100.0) => {
                return Err(format!("sensitivity takes above 0, up to 100 degrees, got {n}"))
            }
            ("cursor", Value::Str(s)) => {
                self.binds.cursor = match &**s {
                    "locked" => Cursor::Locked,
                    "free" => Cursor::Free,
                    other => return Err(format!("cursor takes locked or free, not \"{other}\"")),
                };
                return Ok(());
            }
            _ => {}
        }
        self.around.outside.settings[i] = value.clone();
        self.ask_outside(Out::Setting(key, value.clone()))
    }

    /// A new sound (`play_sound`): checked, told to the stepper, and readable at once.
    pub(super) fn start_sound(
        &mut self,
        handle: f64,
        cue: &str,
        o: SoundOptions,
        ui_file: Option<usize>,
    ) -> Result<(), String> {
        self.known_cue(cue)?;
        let bus = o.bus.as_deref().map(|b| self.known_bus(b)).transpose()?;
        let start = crate::sound::Start {
            at: o.at.map(point),
            bus: bus.clone(),
            looping: o.looping,
            volume: o.volume as f32,
            pitch: o.pitch as f32,
            fade: (o.fade * crate::control::STEPS_PER_SECOND as f64).round() as u32,
            start: o.start as f32,
            ui_file,
        };
        let outside = &self.around.outside;
        let i = outside.cues.iter().position(|c| c.eq_ignore_ascii_case(cue));
        let (own_bus, own_loop) =
            i.and_then(|i| outside.cue_kinds.get(i).cloned()).unwrap_or(("effects".to_string(), false));
        let info = SoundInfo {
            handle: handle as u32,
            cue: cue.to_string(),
            bus: bus.unwrap_or(own_bus),
            looping: o.looping.unwrap_or(own_loop),
            pitch: start.pitch,
            volume: start.volume,
            at: start.at,
            playing: true,
        };
        self.ask_outside(Out::Sound { handle: handle as u32, cue: cue.to_string(), start })?;
        // Without a stepper (headless commands) nothing replaces the list: it keeps the newest.
        let sounds = &mut self.around.outside.sounds;
        if sounds.len() >= MAX_SOUNDS {
            sounds.remove(0);
        }
        sounds.push(info);
        Ok(())
    }

    /// `set_T(which, prop, value, seconds, ease)` (`game_api` checked the property is settable and its type).
    fn table_set(
        &mut self,
        table: Table,
        which: &Value,
        prop: &str,
        value: &Value,
        seconds: f64,
        e: &str,
    ) -> Result<(), String> {
        let name = match which {
            Value::Str(s) => s.to_string(),
            _ => String::new(),
        };
        let (seconds, ease) = (seconds as f32, ease(e)?);
        match table {
            Table::Sound => {
                let Value::Num(h) = which else { return Err("a sound's handle is a number".into()) };
                if self.around.outside.known {
                    self.sound(*h)?;
                }
                let handle = *h as u32;
                match (prop, value) {
                    ("volume", Value::Num(v)) if (0.0..=4.0).contains(v) => {
                        if let Some(s) = self.sound_mut(*h) {
                            s.volume = *v as f32;
                        }
                        self.ask_outside(Out::SoundVolume { handle, volume: *v as f32, seconds, ease, stop: false })
                    }
                    ("volume", _) => Err("a sound's volume goes 0 to 4".into()),
                    (_, Value::Vec(at)) => {
                        if let Some(s) = self.sound_mut(*h) {
                            s.at = Some(point(*at));
                        }
                        self.ask_outside(Out::SoundAt { handle, at: point(*at) })
                    }
                    _ => Err("a sound's at takes a vec".into()),
                }
            }
            Table::Bus => match (prop, value) {
                ("volume", Value::Num(v)) if (0.0..=1.0).contains(v) => {
                    self.bus_volume(&name, *v as f32, false, seconds, ease)
                }
                ("volume", _) => Err("a bus's volume goes 0 to 1".into()),
                (_, Value::Bool(muted)) => self.bus_muted(&name, *muted),
                _ => Err("a bus's muted takes true or false".into()),
            },
            Table::Ui => self.ui_set(&name, prop, value),
            Table::Timer => {
                let steps = self.steps;
                self.rules.timer_set(&name, prop, value, steps)
            }
            Table::Track => {
                let Value::Num(n) = value else { return Err(format!("a track's {prop} takes a number")) };
                if self.object_track_get(&name, "playing").is_none() && self.track_exists(&name).is_ok() {
                    return Err(format!("{name} is a camera's track: get_track reads whether it plays, set_track changes object and scene tracks"));
                }
                self.object_track_set(&name, prop, *n)
            }
        }
    }

    /// `set_ui(path, prop, value)`.
    fn ui_set(&mut self, path: &str, prop: &str, value: &Value) -> Result<(), String> {
        match (prop, value) {
            ("shown", Value::Bool(on)) => {
                self.known_element(path, true)?;
                let action = if *on { Action::Show(path.to_string()) } else { Action::Hide(path.to_string()) };
                self.mirror_ui(&action);
                self.ask_outside(Out::Ui(action))
            }
            ("focused", Value::Bool(true)) => {
                self.known_element(path, false)?;
                let o = &self.around.outside;
                let screen = path.split('/').next().unwrap_or_default();
                if o.known && !o.shown.iter().any(|s| s == screen) {
                    return Err(format!("'{path}' is not on a shown screen (shown: {})", o.shown.join(", ")));
                }
                self.around.outside.focus = Some(path.to_string());
                self.ask_outside(Out::Focus(path.to_string()))
            }
            ("focused", Value::Bool(false)) => {
                Err("the focus moves by setting another element's focused to true".into())
            }
            ("value", value) => {
                self.known_element(path, false)?;
                let ui = self.around.outside.ui.clone();
                let field = ui.fields.iter().find(|f| f.0 == path);
                let name =
                    field.ok_or_else(|| format!("'{path}' is not a field (an edit line names the value it edits)"))?;
                self.set_value(&name.1, value.clone())
            }
            ("shown" | "focused", _) => Err(format!("{prop} takes true or false")),
            _ => {
                self.known_element(path, false)?;
                let (keyword, args, quoted) = match (prop, value) {
                    ("text", Value::Str(s)) => ("label".to_string(), Vec::new(), Some(s.to_string())),
                    ("text", _) => return Err("text takes a text".into()),
                    ("label", _) => return Err("a label's words are its text property".into()),
                    _ => (prop.replace('_', "-"), words(value)?, None),
                };
                crate::ui::live::script_line(&keyword, &args, quoted.as_deref())?;
                let shown = quoted.as_ref().map_or_else(|| args.clone(), |q| vec![q.clone()]);
                let lines = &mut self.around.outside.lines;
                lines.retain(|l| !(l.0 == path && l.1 == keyword));
                lines.push((path.to_string(), keyword.clone(), shown));
                self.ask_outside(Out::UiLine { path: path.to_string(), keyword, args, quoted })
            }
        }
    }

    /// `get_T(which, prop)`.
    fn table_get(&self, table: Table, which: &Value, prop: &str) -> Result<Value, String> {
        let name = match which {
            Value::Str(s) => s.to_string(),
            _ => String::new(),
        };
        let o = &self.around.outside;
        Ok(match table {
            Table::Sound => {
                let Value::Num(h) = which else { return Err("a sound's handle is a number".into()) };
                let s = self.sound(*h)?;
                match prop {
                    "volume" => Value::Num(s.volume as f64),
                    "at" => s.at.map_or(Value::Nil, vec_value),
                    "cue" => Value::text(&s.cue),
                    "bus" => Value::text(&s.bus),
                    "loop" => Value::Bool(s.looping),
                    _ => Value::Num(s.pitch as f64),
                }
            }
            Table::Bus => {
                let b = self.known_bus(&name)?;
                let info = o.buses.iter().find(|i| i.name == b);
                let (volume, muted) = info.map_or((1.0, false), |i| (i.volume, i.muted));
                match prop {
                    "volume" => Value::Num((volume as f64 * 100.0).round() / 100.0),
                    "muted" => Value::Bool(muted),
                    "parent" => info.and_then(|i| i.parent.as_deref()).map_or(Value::Nil, Value::text),
                    _ => {
                        let on = o.sounds.iter().filter(|s| s.bus == b && s.playing);
                        Value::list(on.map(|s| Value::Num(s.handle as f64)).collect())
                    }
                }
            }
            Table::Ui => {
                let screen = prop == "shown";
                self.known_element(&name, screen)?;
                let line = |keyword: &str| o.lines.iter().find(|l| l.0 == name && l.1 == keyword).map(|l| &l.2);
                match prop {
                    "shown" => Value::Bool(o.shown.contains(&name)),
                    "focused" => Value::Bool(o.focus.as_deref() == Some(name.as_str())),
                    "text" => match line("label") {
                        Some(words) => Value::text(&words.join(" ")),
                        None => o.ui.labels.iter().find(|l| l.0 == name).map_or(Value::Nil, |l| Value::text(&l.1)),
                    },
                    "value" => match o.ui.fields.iter().find(|f| f.0 == name) {
                        Some((_, edits)) => self.value(edits).cloned().unwrap_or_default(),
                        None => return Err(format!("'{name}' is not a field (an edit line names the value it edits)")),
                    },
                    _ => {
                        let keyword = prop.replace('_', "-");
                        if keyword == "label" {
                            return Err("a label's words are its text property".into());
                        }
                        if !crate::ui::live::settable(&keyword) {
                            // Names the lines that exist, as setting one would.
                            return Err(crate::ui::live::script_line(&keyword, &[], None).err().unwrap_or_default());
                        }
                        // As a script set it; nil: as its .ui file has it.
                        line(&keyword).map_or(Value::Nil, |w| word_value(w))
                    }
                }
            }
            Table::Timer => {
                let found = self.rules.timer_get(&name, prop, self.steps);
                found.ok_or_else(|| format!("there is no timer called {name} (start_timer makes one)"))?
            }
            Table::Track => match self.object_track_get(&name, prop) {
                Some(v) => v,
                None => {
                    self.track_exists(&name)?;
                    let camera = self
                        .cameras
                        .as_ref()
                        .is_some_and(|c| c.tracks_playing().iter().any(|t| t.eq_ignore_ascii_case(&name)));
                    match prop {
                        "playing" => Value::Bool(camera),
                        _ => return Err(format!("{name} is a camera's track: get_track reads only whether it plays")),
                    }
                }
            },
        })
    }

    /// `T_names()`.
    fn table_names(&self, table: Table) -> Vec<String> {
        let o = &self.around.outside;
        match table {
            Table::Sound => o.cues.clone(),
            Table::Bus => o.buses.iter().map(|b| b.name.clone()).collect(),
            Table::Ui => o.ui.paths.clone(),
            Table::Timer => self.rules.timer_names(),
            Table::Track => {
                let mut names = self.object_track_names();
                if let Some(c) = &self.cameras {
                    names.extend(c.setup().tracks.iter().map(|t| t.name.clone()));
                }
                names
            }
        }
    }

    /// Carries out a script's ask (see the module doc).
    pub(super) fn script_act(&mut self, ask: Ask) -> Result<(), String> {
        match ask {
            Ask::Sound { handle, cue, options } => self.start_sound(handle, cue, options, None),
            Ask::StopSound { handle, seconds } => {
                if self.around.outside.known {
                    self.sound(handle)?;
                }
                // One fading out still sounds (and is on its bus) until its fade ends.
                if let Some(s) = self.sound_mut(handle).filter(|_| seconds == 0.0) {
                    s.playing = false;
                }
                let (handle, seconds) = (handle as u32, seconds as f32);
                self.ask_outside(Out::SoundVolume { handle, volume: 0.0, seconds, ease: Ease::Linear, stop: true })
            }
            Ask::Set { table, which, prop, value, seconds, ease } => {
                self.table_set(table, which, prop, value, seconds, ease)
            }
            Ask::Ui(words) => {
                let words: Vec<&str> = words.split_whitespace().collect();
                let action = crate::ui::read_action(&words).map_err(|(_, what, fix)| format!("{what} ({fix})"))?;
                if let Action::Show(s) | Action::Hide(s) | Action::Toggle(s) = &action {
                    self.known_element(s, true)?;
                }
                self.mirror_ui(&action);
                self.ask_outside(Out::Ui(action))
            }
            Ask::Timer { name, seconds, repeat } => {
                word("timer", name)?;
                let command = Command::StartTimer { name: name.to_string(), seconds: seconds as f32, repeat };
                self.run_in(&command, None, None)
            }
            Ask::StopTimer(name) => self.run_in(&Command::StopTimer(name.to_string()), None, None),
            Ask::Track { name, play } => {
                self.track_exists(name)?;
                let command = if play { Command::PlayTrack(name.into()) } else { Command::StopTrack(name.into()) };
                self.run_in(&command, None, None)
            }
            Ask::Keep(name) => {
                let ok = !name.is_empty()
                    && name.len() <= 64
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                if !ok {
                    return Err(format!("'{name}' is not a value name (letters, digits and _, at most 64)"));
                }
                // As many as a game has named values: names made up while running can't pile up.
                if self.run.kept.len() >= 1000 && !self.run.kept.contains(name) {
                    return Err("a game keeps at most 1000 values across scenes".into());
                }
                self.run.kept.insert(name.to_string());
                Ok(())
            }
            Ask::Setting { name, value } => self.set_setting(name, value),
            Ask::Quit => self.ask_outside(Out::Quit),
            // The `bind` and `unbind` commands' own path.
            Ask::Bind { key, action } => {
                let line = if action.is_empty() { format!("unbind {key}") } else { format!("bind {key} {action}") };
                let command = Command::parse_line(&line).map_err(|(_, what, fix)| format!("{what} ({fix})"))?;
                self.run(&command)
            }
            Ask::Watch(key) => {
                self.watch_key(button(key)?);
                Ok(())
            }
            Ask::Line { from, to, color } => {
                self.room_for_a_mark()?;
                let rgb = color.iter().fold(0, |rgb, c| rgb << 8 | (c.clamp(0.0, 1.0) * 255.0).round() as u32);
                self.scene.marks.lines.push((point(from), point(to), rgb));
                Ok(())
            }
            Ask::Label { at, text } => {
                self.room_for_a_mark()?;
                self.scene.marks.labels.push((point(at), text.to_string()));
                Ok(())
            }
        }
    }

    fn room_for_a_mark(&self) -> Result<(), String> {
        match self.scene.marks.has_room() {
            true => Ok(()),
            false => Err(format!("a step draws at most {} lines and labels", crate::scene::MAX_MARKS)),
        }
    }

    /// An object, scene or camera track called `name`, or the message saying there is none.
    fn track_exists(&self, name: &str) -> Result<(), String> {
        let object = self.object_track_playing(name).is_some();
        let camera = self.cameras.as_ref().is_some_and(|c| c.setup().find_track(name).is_some());
        match object || camera {
            true => Ok(()),
            false => {
                let names = self.table_names(Table::Track);
                let hint = crate::script::did_you_mean(name, names.iter().map(String::as_str));
                Err(format!("there is no track called '{name}'{hint} in this scene"))
            }
        }
    }

    /// Answers a script's question (see the module doc).
    pub(super) fn script_query(&mut self, q: Query) -> Result<Value, String> {
        Ok(match q {
            Query::NewSound => Value::Num(self.new_sound_handle() as f64),
            Query::Get { table, which, prop } => self.table_get(table, which, prop)?,
            Query::Names(table) => Value::list(self.table_names(table).iter().map(|n| Value::text(n)).collect()),
            Query::Playing(handle) => {
                let found = self.around.outside.sounds.iter().find(|s| s.handle as f64 == handle);
                Value::Bool(found.is_some_and(|s| s.playing))
            }
            Query::Mouse | Query::MouseRay => {
                let o = &self.around.outside;
                let answer = match q {
                    Query::Mouse => o.pointer.map_or(Value::Nil, |[x, y]| Value::Vec([x as f64, y as f64, 0.0])),
                    _ => o.ray.map_or(Value::Nil, |(from, dir)| {
                        use crate::script::value::{Key, MapData};
                        let mut data = MapData::default();
                        data.set(Key::Str("from".into()), vec_value(from)).expect("two keys fit");
                        data.set(Key::Str("dir".into()), vec_value(dir)).expect("two keys fit");
                        Value::map(data)
                    }),
                };
                self.around.pointer = true;
                answer
            }
            Query::Setting("cursor") => Value::text(self.binds.cursor.name()),
            Query::Setting(name) => match SETTINGS.iter().position(|s| s.0 == name) {
                Some(i) => self.around.outside.settings[i].clone(),
                None => {
                    let names: Vec<&str> = SETTINGS.iter().map(|s| s.0).collect();
                    let hint = crate::script::did_you_mean(name, names.iter().copied());
                    return Err(format!("there is no setting called {name}{hint} (settings: {})", names.join(", ")));
                }
            },
        })
    }

    /// A value the UI shows under its own name (`score`, `time`, `coins_left`,
    /// `text_size`) for `value(NAME)`, when no script set one so called.
    pub(super) fn own_value(&self, name: &str) -> Option<Value> {
        Some(match name {
            "score" => Value::Num(self.score as f64),
            "time" => Value::Num(self.steps as f64 / crate::control::STEPS_PER_SECOND as f64),
            "coins_left" => Value::Num(self.things().filter(|(_, t)| t.collectible && !t.template).count() as f64),
            "text_size" => self.around.outside.settings[0].clone(),
            _ => return None,
        })
    }
}
