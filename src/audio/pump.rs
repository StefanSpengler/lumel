//! The device side of the mix: events come in as the game sends them,
//! frames go out in whatever chunk sizes the device asks for.
//!
//! The pump mixes block after block with the same [`Mixer`] and the same
//! event order as [`super::render`] (time, then arrival), so every frame it
//! hands out is the offline render's frame at that game time. It only mixes
//! a block once the game has committed past its end; until then the device
//! gets silence (counted in `gaps`).
//!
//! The lag rule. The lead is how far the game's committed time is past the
//! frame the device plays next, looked at before every fill. Its normal size
//! depends on the device (a fill of N frames needs up to N + 799 committed,
//! and a gap can leave up to N more) and on the game (commits come in whole
//! steps, two at once at 30 fps), so a fixed limit either lets stalls pile up
//! or skips in steady play. Instead, over each [`WINDOW`] of device time the
//! pump keeps the smallest lead it saw and the biggest fill. Only if even
//! the smallest lead was above 2 x fill + [`MAX_LEAD_STEPS`] steps (more
//! than steady play can reach) is the surplus mixed and thrown away (counted
//! in `skipped`), down to fill + 2 steps, which still covers a fill. So
//! steady play never skips, and after a stall the sound is back in time
//! within half a second.
//!
//! Events waiting for a later block are held in a fixed list of
//! [`PENDING`], the last [`RESERVE`] of them for stops only, so a stop is
//! always taken. When it is full, the furthest-future start makes room (or
//! the new event, if it is that start), then the latest setting; counted in
//! `dropped`, so events planned far ahead never stop the present from
//! playing. No allocation after `new`.

use super::event::{Bank, Event, Timed};
use super::mixer::{Mixer, MixerSettings};
use super::queue::Receiver;
use super::BLOCK;
use std::sync::Arc;

/// Events waiting for their block, at most.
pub const PENDING: usize = 4096;
/// Places in the waiting list only stops may take.
pub const RESERVE: usize = 256;
/// Device frames the lag rule looks over at once (0.5 s).
pub const WINDOW: u64 = 24_000;
/// Steps of lead past twice the biggest fill that count as falling behind.
pub const MAX_LEAD_STEPS: u64 = 3;
/// Banks waiting for their frame, at most (more: the newest replaces the last).
pub const BANKS: usize = 8;
const STEP: u64 = super::STEP;

pub struct Pump {
    pub mixer: Mixer,
    bank: Arc<Bank>,
    /// Banks to mix from at a game frame, in arrival order.
    banks: Vec<(u64, Arc<Bank>)>,
    pending: Vec<Timed>,
    block: Vec<f32>,
    /// Frames of `block` already handed out (BLOCK: none left).
    read: usize,
    /// Silent frames given while waiting for the game.
    pub gaps: u64,
    /// Frames mixed and thrown away to catch up.
    pub skipped: u64,
    /// Events dropped because the waiting list was full.
    pub dropped: u64,
    /// This window's smallest lead, biggest fill and device frames so far.
    lowest: u64,
    widest: u64,
    seen: u64,
}

fn is_start(e: &Timed) -> bool {
    matches!(e.event, Event::Play(_))
}

fn is_stop(e: &Timed) -> bool {
    matches!(e.event, Event::Stop(_) | Event::StopAll)
}

impl Pump {
    pub fn new(bank: Arc<Bank>, settings: MixerSettings) -> Pump {
        Pump {
            mixer: Mixer::new(settings),
            bank,
            banks: Vec::with_capacity(BANKS),
            pending: Vec::with_capacity(PENDING),
            block: vec![0.0; BLOCK * 2],
            read: BLOCK,
            gaps: 0,
            skipped: 0,
            dropped: 0,
            lowest: u64::MAX,
            widest: 0,
            seen: 0,
        }
    }

    /// [`Pump::new`] for a device that starts at game frame `time` (the game
    /// is already running): its first frame is that frame, not frame 0.
    pub fn starting_at(bank: Arc<Bank>, settings: MixerSettings, time: u64) -> Pump {
        Pump { mixer: Mixer::starting_at(settings.clone(), time), ..Pump::new(bank, settings) }
    }

    /// Mixes from `bank` from the next block on. It must hold every sound
    /// and cue of the old one at the same places (banks only grow; a sound
    /// may be a reloaded file's new samples), so playing voices carry on;
    /// returns the old one.
    pub fn set_bank(&mut self, bank: Arc<Bank>) -> Arc<Bank> {
        std::mem::replace(&mut self.bank, bank)
    }

    /// [`Pump::set_bank`] from game frame `from` on (a step's start), so
    /// a reloaded sound is heard from the same step as in the game's own mix,
    /// however early or late the device gets it.
    pub fn set_bank_at(&mut self, bank: Arc<Bank>, from: u64) {
        if self.banks.is_empty() && from <= self.mixer.time() {
            self.set_bank(bank);
        } else if self.banks.len() == BANKS {
            self.banks[BANKS - 1].1 = bank;
        } else {
            self.banks.push((from, bank));
        }
    }

    /// The game frame the device gets next.
    pub fn playing_at(&self) -> u64 {
        self.mixer.time() - (BLOCK - self.read) as u64
    }

    /// Takes an event; false if it was the one dropped to keep the list's size.
    pub fn accept(&mut self, e: Timed) -> bool {
        // The last RESERVE places are for stops only, so a stop always finds room.
        let room = if is_stop(&e) { PENDING } else { PENDING - RESERVE };
        if self.pending.len() >= room {
            self.dropped += 1;
            // The list is in time order: the last start is the furthest-future one.
            let victim = match self.pending.iter().rposition(is_start) {
                Some(i) if !(is_start(&e) && e.time >= self.pending[i].time) => Some(i),
                Some(_) => None,
                // No start waiting: the latest setting, if later than this event (or this is a stop).
                None => self
                    .pending
                    .iter()
                    .rposition(|p| !is_stop(p))
                    .filter(|&i| is_stop(&e) || self.pending[i].time > e.time),
            };
            // Only stops left (a full reserve): the latest stop, if later than this one.
            let victim = victim
                .or_else(|| Some(self.pending.len() - 1).filter(|&i| is_stop(&e) && self.pending[i].time > e.time));
            match victim {
                Some(i) => {
                    self.pending.remove(i);
                }
                None => return false,
            }
        }
        // After every event at the same time or earlier: ties keep arrival order.
        let at = self.pending.iter().rposition(|p| p.time <= e.time).map_or(0, |i| i + 1);
        self.pending.insert(at, e);
        true
    }

    /// Moves every event from the queue into the pump; returns the time the
    /// game has committed through.
    pub fn take_from(&mut self, rx: &mut Receiver) -> u64 {
        let committed = rx.queue().committed(); // before popping: every event before it is in the queue
        while let Some(e) = rx.pop() {
            self.accept(e);
        }
        committed
    }

    fn next_block(&mut self) {
        while self.banks.first().is_some_and(|b| b.0 <= self.mixer.time()) {
            self.bank = self.banks.remove(0).1;
        }
        let end = self.mixer.time() + BLOCK as u64;
        let n = self.pending.iter().take_while(|e| e.time < end).count();
        self.mixer.render_block(&self.bank, &self.pending[..n], &mut self.block);
        self.pending.drain(..n);
        self.read = 0;
    }

    /// Fills `out` (stereo, interleaved) with the next frames, the game
    /// having committed every event before frame `committed`.
    pub fn fill(&mut self, out: &mut [f32], committed: u64) {
        let frames = (out.len() / 2) as u64;
        self.lowest = self.lowest.min(committed.saturating_sub(self.playing_at()));
        self.widest = self.widest.max(frames);
        if self.seen >= WINDOW {
            if self.lowest > 2 * self.widest + MAX_LEAD_STEPS * STEP {
                self.discard(self.lowest - (self.widest + 2 * STEP), committed);
            }
            (self.lowest, self.widest, self.seen) = (u64::MAX, 0, 0);
        }
        self.seen += frames;
        let mut at = 0;
        while at < out.len() {
            if self.read == BLOCK {
                if committed < self.mixer.time() + BLOCK as u64 {
                    out[at..].fill(0.0);
                    self.gaps += (out.len() - at) as u64 / 2;
                    return;
                }
                self.next_block();
            }
            let n = ((BLOCK - self.read) * 2).min(out.len() - at);
            out[at..at + n].copy_from_slice(&self.block[self.read * 2..self.read * 2 + n]);
            self.read += n / 2;
            at += n;
        }
    }

    /// Mixes and throws away the next `frames` frames (as far as committed).
    fn discard(&mut self, mut frames: u64, committed: u64) {
        while frames > 0 {
            if self.read == BLOCK {
                if committed < self.mixer.time() + BLOCK as u64 {
                    return;
                }
                self.next_block();
            }
            let n = ((BLOCK - self.read) as u64).min(frames);
            self.read += n as usize;
            self.skipped += n;
            frames -= n;
        }
    }

    /// Mixes every committed block and throws it away (a silent device keeping pace).
    pub fn catch_up(&mut self, committed: u64) {
        while committed >= self.mixer.time() + BLOCK as u64 {
            self.next_block();
        }
        self.read = BLOCK;
    }
}
