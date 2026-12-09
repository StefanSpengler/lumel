//! The sound commands carried out (`control::sound_command`: `play-sound`,
//! `stop-sound`, `set bus`, `add bus`): each goes through the same ask as
//! its script built-in (`play_sound`, `stop_sound`, `set_bus`), so a sound a
//! command starts has a handle scripts reach and a bus a command sets reads
//! back at once (`get_bus`). The stepper carries the asks out (`outside.rs`).

use super::outside::Ask as Out;
use super::{Ease, Game, ObjectId};
use crate::control::command::{Command, Place};
use crate::control::sound_command::BusSet;
use crate::script::host::SoundOptions;

impl Game {
    /// Runs a sound command (`this`, `other`: whose lines it is, for `at self`/`at other`).
    pub(super) fn run_sound(
        &mut self,
        command: &Command,
        this: Option<ObjectId>,
        other: Option<ObjectId>,
    ) -> Result<(), String> {
        match command {
            Command::PlaySound(s) => {
                let at = match &s.at {
                    None => None,
                    Some(Place::Point(p)) => Some(p.map(|v| v as f64)),
                    Some(Place::Object(name)) => {
                        let id = self.target(name, this, other)?;
                        let p = self.get(id).map_or(crate::math::Vec3::ZERO, |t| t.place_at(self.rules.time));
                        Some([p.x as f64, p.y as f64, p.z as f64])
                    }
                };
                let options = SoundOptions {
                    at,
                    bus: s.bus.as_deref().map(std::rc::Rc::from),
                    looping: s.looping,
                    volume: s.volume as f64,
                    pitch: s.pitch as f64,
                    ..SoundOptions::default()
                };
                let handle = self.new_sound_handle();
                self.start_sound(handle as f64, &s.cue, options, s.ui_file)
            }
            Command::StopSound { cue, seconds } => {
                self.known_cue(cue)?;
                for s in self.around.outside.sounds.iter_mut().filter(|s| s.cue.eq_ignore_ascii_case(cue)) {
                    s.playing = *seconds > 0.0 && s.playing;
                }
                self.ask_outside(Out::StopCue { cue: cue.clone(), seconds: *seconds })
            }
            Command::SetBus { name, set: BusSet::Volume { volume, seconds, ease } } => {
                self.bus_volume(name, *volume, false, *seconds, *ease)
            }
            Command::SetBus { name, set: BusSet::Muted(on) } => self.bus_muted(name, *on),
            Command::AddBus { name, amount } => self.bus_volume(name, *amount, true, 0.0, Ease::Linear),
            _ => Ok(()),
        }
    }

    /// Bus `name`'s volume goes to `volume` (or by it, `relative`; 0 to 1) over `seconds`: told and readable at once.
    pub(super) fn bus_volume(
        &mut self,
        name: &str,
        volume: f32,
        relative: bool,
        seconds: f32,
        ease: Ease,
    ) -> Result<(), String> {
        let bus = self.known_bus(name)?;
        if let Some(b) = self.around.outside.buses.iter_mut().find(|b| b.name == bus) {
            b.volume = if relative { b.volume + volume } else { volume }.clamp(0.0, 1.0);
        }
        self.ask_outside(Out::BusVolume { bus, volume, relative, seconds, ease })
    }

    /// Bus `name` mutes or sounds again: told and readable at once.
    pub(super) fn bus_muted(&mut self, name: &str, muted: bool) -> Result<(), String> {
        let bus = self.known_bus(name)?;
        if let Some(b) = self.around.outside.buses.iter_mut().find(|b| b.name == bus) {
            b.muted = muted;
        }
        self.ask_outside(Out::BusMuted { bus, muted })
    }
}

#[cfg(test)]
mod tests {
    use crate::camera::Camera;
    use crate::control::command::Command;
    use crate::math::Vec3;

    /// An ask made before a step (a bind's command) survives that step; one nobody takes goes after the next.
    #[test]
    fn an_ask_made_before_a_step_lives_through_it() {
        let mut game = super::Game::from_scene(crate::scene::Scene::default(), Camera::new(Vec3::ZERO));
        let mut player = crate::control::Player::new(Camera::new(Vec3::ZERO), 0.0, false);
        game.run(&Command::parse_line("set bus music volume 0.5").unwrap()).unwrap();
        game.step(&mut player);
        assert_eq!(game.take_asks().len(), 1, "the step kept it for whoever carries asks out");
        game.run(&Command::parse_line("set bus music muted on").unwrap()).unwrap();
        game.step(&mut player);
        game.step(&mut player);
        assert!(game.take_asks().is_empty(), "untaken for a whole step, it is let go");
    }
}
