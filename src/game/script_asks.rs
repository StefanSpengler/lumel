//! What a script asks of the game around the world, carried out: the
//! [`Ask`](crate::script::host::Ask)s and [`Query`]s of `script::game_api`
//! and `script::input_api` (`script_host.rs` hands them here), and the
//! lines and labels of `script::draw_api` (into the scene's marks). Timers and
//! tracks run as their commands (`start-timer`, `play-track`) do; keys,
//! bindings, the score, kept values and the cursor are the world's own;
//! sound, the UI and the other settings go to the stepper (`outside.rs`),
//! checked against what it said exists, and are written into the game's
//! [`Outside`](super::outside::Outside) at once so a script reads back what
//! it set.

use super::outside::Ask as Out;
use super::schema::SETTINGS;
use super::{Ease, Game};
use crate::audio::Bus;
use crate::control::bind::{Button, Cursor};
use crate::control::command::Command;
use crate::math::Vec3;
use crate::script::host::{Ask, Query};
use crate::script::Value;
use crate::ui::Action;

fn bus(name: &str) -> Result<Bus, String> {
    Bus::ALL.into_iter().find(|b| b.name() == name).ok_or_else(|| {
        let names: Vec<&str> = Bus::ALL.iter().map(|b| b.name()).collect();
        format!("there is no sound bus called {name} (buses: {})", names.join(", "))
    })
}

fn button(key: &str) -> Result<Button, String> {
    Button::from_name(key).ok_or_else(|| format!("no key or button called {key}"))
}

/// One word, as timers and values are named.
fn word(what: &str, name: &str) -> Result<(), String> {
    match !name.is_empty() && name.len() <= 64 && !name.contains(char::is_whitespace) {
        true => Ok(()),
        false => Err(format!("'{name}' is not a {what} name (one word, at most 64 letters)")),
    }
}

impl Game {
    /// A cue scripts may play, or the message listing them (once the stepper said which exist).
    fn known_cue(&self, cue: &str) -> Result<(), String> {
        let o = &self.around.outside;
        if !o.known || o.cues.iter().any(|c| c.eq_ignore_ascii_case(cue)) {
            return Ok(());
        }
        match o.cues.is_empty() {
            true => Err(format!("there is no sound cue called {cue} (the scene and its UI declare none)")),
            false => Err(format!("there is no sound cue called {cue} (cues: {})", o.cues.join(", "))),
        }
    }

    /// A UI screen that exists, or the message listing them.
    fn known_screen(&self, name: &str) -> Result<(), String> {
        let o = &self.around.outside;
        if !o.known || o.screens.iter().any(|s| s == name) {
            return Ok(());
        }
        Err(format!("the UI has no screen '{name}' (screens: {})", o.screens.join(", ")))
    }

    /// Writes a UI action's effect on what scripts see (shown screens, settings) into the game's view.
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
            Action::Volume { bus, percent, relative } => {
                let v = &mut o.volumes[bus.index()];
                *v = (if *relative { *v + *percent as f32 } else { *percent as f32 }).clamp(0.0, 100.0);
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
            return Err(format!("there is no setting called {name} (settings: {})", names.join(", ")));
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

    /// Carries out a script's ask (see the module doc).
    pub(super) fn script_act(&mut self, ask: Ask) -> Result<(), String> {
        let at = |v: [f64; 3]| Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
        match ask {
            Ask::Sound { cue, at: point } => {
                self.known_cue(cue)?;
                self.ask_outside(Out::Sound { cue: cue.to_string(), at: point.map(at) })
            }
            Ask::StopSound(cue) => {
                self.known_cue(cue)?;
                self.ask_outside(Out::StopSound(cue.to_string()))
            }
            Ask::Music(cue) => {
                if !cue.is_empty() {
                    self.known_cue(cue)?;
                }
                self.around.outside.music = cue.to_string();
                self.ask_outside(Out::Music(cue.to_string()))
            }
            Ask::Volume { bus: name, percent, seconds, ease } => {
                let b = bus(name)?;
                let e = Ease::from_name(ease)
                    .ok_or_else(|| format!("no ease called {ease} (eases: linear, in, out, in-out)"))?;
                self.around.outside.volumes[b.index()] = percent as f32;
                self.ask_outside(Out::Volume { bus: b, percent: percent as f32, seconds: seconds as f32, ease: e })
            }
            Ask::Ui(words) => {
                let words: Vec<&str> = words.split_whitespace().collect();
                let action = crate::ui::read_action(&words).map_err(|(_, what, fix)| format!("{what} ({fix})"))?;
                if let Action::Show(s) | Action::Hide(s) | Action::Toggle(s) = &action {
                    self.known_screen(s)?;
                }
                self.mirror_ui(&action);
                self.ask_outside(Out::Ui(action))
            }
            Ask::Focus(path) => {
                let o = &self.around.outside;
                let screen = path.split('/').next().unwrap_or_default();
                if o.known && !o.shown.iter().any(|s| s == screen) {
                    return Err(format!("'{path}' is not on a shown screen (shown: {})", o.shown.join(", ")));
                }
                self.around.outside.focus = Some(path.to_string());
                self.ask_outside(Out::Focus(path.to_string()))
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
            Ask::Score(n) => {
                self.score = n as u32;
                Ok(())
            }
            Ask::Keep(name) => {
                let ok = !name.is_empty()
                    && name.len() <= 64
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                if !ok {
                    return Err(format!("'{name}' is not a value name (letters, digits and _, at most 64)"));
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
                self.scene.marks.lines.push((at(from), at(to), rgb));
                Ok(())
            }
            Ask::Label { at: point, text } => {
                self.room_for_a_mark()?;
                self.scene.marks.labels.push((at(point), text.to_string()));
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
            false => Err(format!("there is no track called '{name}' in this scene")),
        }
    }

    /// Answers a script's question (see the module doc).
    pub(super) fn script_query(&mut self, q: Query) -> Result<Value, String> {
        let o = &self.around.outside;
        Ok(match q {
            Query::Shown(screen) => {
                self.known_screen(screen)?;
                Value::Bool(o.shown.iter().any(|s| s == screen))
            }
            Query::Focus => o.focus.as_deref().map_or(Value::Nil, Value::text),
            Query::Music => Value::text(&o.music),
            Query::Volume(name) => Value::Num(o.volumes[bus(name)?.index()].round() as f64),
            Query::TimerLeft(name) => self.timer_left(name).map_or(Value::Nil, Value::Num),
            Query::TrackPlaying(name) => {
                self.track_exists(name)?;
                let camera = self
                    .cameras
                    .as_ref()
                    .is_some_and(|c| c.tracks_playing().iter().any(|t| t.eq_ignore_ascii_case(name)));
                Value::Bool(self.object_track_playing(name) == Some(true) || camera)
            }
            Query::Score => Value::Num(self.score as f64),
            Query::Mouse | Query::MouseRay => {
                let o = &self.around.outside;
                let v = |p: Vec3| Value::Vec([p.x as f64, p.y as f64, p.z as f64]);
                let answer = match q {
                    Query::Mouse => o.pointer.map_or(Value::Nil, |[x, y]| Value::Vec([x as f64, y as f64, 0.0])),
                    _ => o.ray.map_or(Value::Nil, |(from, dir)| {
                        use crate::script::value::{Key, Map, MapData};
                        let mut data = MapData::default();
                        data.set(Key::Str("from".into()), v(from)).expect("two keys fit");
                        data.set(Key::Str("dir".into()), v(dir)).expect("two keys fit");
                        Value::Map(std::rc::Rc::new(Map(std::cell::RefCell::new(data))))
                    }),
                };
                self.around.pointer = true;
                answer
            }
            Query::Setting("cursor") => Value::text(self.binds.cursor.name()),
            Query::Setting(name) => match SETTINGS.iter().position(|s| s.0 == name) {
                Some(i) => o.settings[i].clone(),
                None => {
                    let names: Vec<&str> = SETTINGS.iter().map(|s| s.0).collect();
                    return Err(format!("there is no setting called {name} (settings: {})", names.join(", ")));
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
