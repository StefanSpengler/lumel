//! The game's bus tree: master at the root, music, effects and ui under it
//! from the start, and every bus a scene or UI file declares (`bus NAME
//! [PARENT] [volume V] [muted]`) joining it by name. A bus once in the tree
//! keeps its number for the session (the mixer knows buses by number), so a
//! cue, a script or a command finds it by name in any later scene. A
//! declaration's volume and muted are where the bus starts: they apply the
//! first time a line declares it, so a player's volume setting outlives a
//! restart or a new scene. A later line may move a bus under another parent
//! (never under itself or a bus below it). Volumes are kept in percent and
//! blend over steps (`set_bus`, `set bus`), muting keeps the volume.

use super::GameSound;
use crate::audio::{Bus, BusLine, Event, MAX_BUSES};
use crate::control::object_value::Ease;

/// One bus of the tree as the game has it now.
#[derive(Clone, Debug)]
pub(super) struct BusState {
    pub(super) name: String,
    pub(super) parent: Bus,
    /// Percent, 0 to 100.
    pub(super) volume: f32,
    pub(super) muted: bool,
    /// A `bus` line has set its start already.
    declared: bool,
}

/// The four buses every game has, each under the master.
pub(super) fn defaults() -> Vec<BusState> {
    let state = |name: &str| BusState {
        name: name.to_string(),
        parent: Bus::MASTER,
        volume: 100.0,
        muted: false,
        declared: false,
    };
    Bus::DEFAULTS.iter().map(|n| state(n)).collect()
}

/// A bus's volume blending to a script's or command's (percent).
#[derive(Clone, Copy, Debug)]
pub(super) struct BusFade {
    pub(super) bus: Bus,
    from: f32,
    to: f32,
    steps: u32,
    done: u32,
    ease: Ease,
}

impl GameSound {
    /// `lines` join the tree, in order (see the module notes). A parent no
    /// line declared yet, or one that would make a loop, leaves the bus where
    /// it is (`check` names both); past [`MAX_BUSES`] a new bus is left out.
    pub(super) fn declare(&mut self, lines: &[BusLine]) {
        for line in lines {
            let at = match self.bus(&line.name) {
                Some(b) => b,
                None if self.buses.len() < MAX_BUSES => {
                    let mut new = defaults().swap_remove(0);
                    new.name = line.name.clone();
                    self.buses.push(new);
                    Bus(self.buses.len() as u8 - 1)
                }
                None => continue,
            };
            let parent = line.parent.as_deref().map_or(Some(Bus::MASTER), |p| self.bus(p));
            if let Some(parent) = parent.filter(|p| at != Bus::MASTER && !self.above(*p).contains(&at)) {
                if self.buses[at.index()].parent != parent {
                    self.buses[at.index()].parent = parent;
                    self.push(Event::SetBusParent(at, parent));
                }
            }
            if !self.buses[at.index()].declared {
                let b = &mut self.buses[at.index()];
                (b.declared, b.muted) = (true, line.muted);
                if line.volume != 1.0 || line.muted {
                    self.put_bus(at, line.volume * 100.0);
                }
            }
        }
    }

    /// Bus `b` and every bus above it, up to the master.
    fn above(&self, b: Bus) -> Vec<Bus> {
        let (mut out, mut at) = (vec![b], b);
        while at.index() != 0 && out.len() <= MAX_BUSES {
            at = self.buses.get(at.index()).map_or(Bus::MASTER, |s| s.parent);
            out.push(at);
        }
        out
    }

    /// The bus called `name`, in any case.
    pub fn bus(&self, name: &str) -> Option<Bus> {
        self.buses.iter().position(|b| b.name.eq_ignore_ascii_case(name)).map(|i| Bus(i as u8))
    }

    /// A bus's name ("?" for none).
    pub fn bus_name(&self, bus: Bus) -> &str {
        self.buses.get(bus.index()).map_or("?", |b| b.name.as_str())
    }

    /// Every bus: its name, its parent's name (none for the master), volume 0 to 1 and whether it is muted.
    pub fn bus_list(&self) -> Vec<(String, Option<String>, f32, bool)> {
        let parent = |i: usize, b: &super::buses::BusState| (i != 0).then(|| self.bus_name(b.parent).to_string());
        self.buses.iter().enumerate().map(|(i, b)| (b.name.clone(), parent(i, b), b.volume / 100.0, b.muted)).collect()
    }

    /// The bus a script or command names, or why there is none.
    pub(super) fn named_bus(&self, name: &str) -> Result<Bus, String> {
        self.bus(name).ok_or_else(|| {
            let names: Vec<&str> = self.buses.iter().map(|b| b.name.as_str()).collect();
            let hint = crate::script::did_you_mean(name, names.iter().copied());
            format!("there is no sound bus called {name}{hint} (buses: {})", names.join(", "))
        })
    }

    /// A bus's volume in percent.
    pub fn volume(&self, bus: Bus) -> f32 {
        self.buses.get(bus.index()).map_or(0.0, |b| b.volume)
    }

    /// Bus `name` goes to `percent` (or by it, `relative`) over `steps` steps with `ease` (0: now).
    pub fn fade_bus(&mut self, name: &str, percent: f32, relative: bool, steps: u32, ease: Ease) -> Result<(), String> {
        let bus = self.named_bus(name)?;
        self.bus_fades.retain(|f| f.bus != bus);
        let from = self.volume(bus);
        let to = if relative { from + percent } else { percent }.clamp(0.0, 100.0);
        let fade = BusFade { bus, from, to, steps, done: 0, ease };
        match steps {
            0 => self.put_bus(bus, fade.to),
            _ => self.bus_fades.push(fade),
        }
        Ok(())
    }

    /// Bus `name` mutes (silent, its volume kept) or sounds again.
    pub fn mute_bus(&mut self, name: &str, muted: bool) -> Result<(), String> {
        let bus = self.named_bus(name)?;
        self.buses[bus.index()].muted = muted;
        let percent = self.volume(bus);
        self.put_bus(bus, percent);
        Ok(())
    }

    /// Whether bus `bus` is muted.
    pub fn bus_muted(&self, bus: Bus) -> bool {
        self.buses.get(bus.index()).is_some_and(|b| b.muted)
    }

    pub(super) fn put_bus(&mut self, bus: Bus, percent: f32) {
        let Some(b) = self.buses.get_mut(bus.index()) else { return };
        b.volume = percent;
        let volume = if b.muted { 0.0 } else { percent / 100.0 };
        self.push(Event::SetBusVolume(bus, volume));
    }

    /// One step of every bus blend (from `end_step`).
    pub(super) fn step_buses(&mut self) {
        for i in 0..self.bus_fades.len() {
            let f = &mut self.bus_fades[i];
            f.done += 1;
            let t = f.ease.apply(f.done as f32 / f.steps as f32);
            let (bus, percent) = (f.bus, f.from + (f.to - f.from) * t);
            self.put_bus(bus, percent);
        }
        self.bus_fades.retain(|f| f.done < f.steps);
    }
}
