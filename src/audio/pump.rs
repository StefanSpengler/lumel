//! The device side of the mix: events come in as the game sends them,
//! frames go out in whatever chunk sizes the device asks for.
//!
//! The pump mixes block after block with the same [`Mixer`] and the same
//! event order as [`super::render`] (time, then arrival), so every frame it
//! hands out is the offline render's frame at that game time. It only mixes
//! a block once the game has committed past its end; until then the device
//! gets silence (counted in `gaps`).
//!
//! The lag rule: the device may play at most [`MAX_LEAD`] frames (3 blocks,
//! 50 ms) behind what the game has committed. Further behind (after a
//! hitch, or gaps while the game stalled), the frames in between are mixed
//! and thrown away (counted in `skipped`), so one stall never makes every
//! later sound late. Three blocks is above the normal lead: the game
//! commits one 800-frame step at a time, the device takes 128-960 frames at
//! a time, and a frame that runs two steps adds one more block; so steady
//! play never skips, and after a stall sounds are back in time at once.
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
/// How far (in frames) the device may play behind the game: 3 blocks, 50 ms.
pub const MAX_LEAD: u64 = 3 * BLOCK as u64;

pub struct Pump {
    pub mixer: Mixer,
    bank: Arc<Bank>,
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
            pending: Vec::with_capacity(PENDING),
            block: vec![0.0; BLOCK * 2],
            read: BLOCK,
            gaps: 0,
            skipped: 0,
            dropped: 0,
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
        let end = self.mixer.time() + BLOCK as u64;
        let n = self.pending.iter().take_while(|e| e.time < end).count();
        self.mixer.render_block(&self.bank, &self.pending[..n], &mut self.block);
        self.pending.drain(..n);
        self.read = 0;
    }

    /// Fills `out` (stereo, interleaved) with the next frames, the game
    /// having committed every event before frame `committed`.
    pub fn fill(&mut self, out: &mut [f32], committed: u64) {
        if committed > self.playing_at() + MAX_LEAD {
            self.skipped += (BLOCK - self.read) as u64;
            self.read = BLOCK;
            while committed > self.mixer.time() + MAX_LEAD {
                self.next_block();
                self.read = BLOCK;
                self.skipped += BLOCK as u64;
            }
        }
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

    /// Mixes every committed block and throws it away (a silent device keeping pace).
    pub fn catch_up(&mut self, committed: u64) {
        while committed >= self.mixer.time() + BLOCK as u64 {
            self.next_block();
        }
        self.read = BLOCK;
    }
}
