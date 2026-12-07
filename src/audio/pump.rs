//! The device side of the mix: events come in as the game sends them,
//! frames go out in whatever chunk sizes the device asks for.
//!
//! The pump mixes block after block with the same [`Mixer`] and the same
//! event order as [`super::render`] (time, then arrival), so the stream of
//! blocks is exactly the offline render. It only mixes a block once the
//! game has committed past its end; until then the device gets silence
//! (counted in `gaps`), and the stream simply continues after the gap. If
//! the game gets more than [`MAX_AHEAD`] blocks ahead (the device fell
//! behind), whole blocks are mixed and thrown away (counted in `skipped`)
//! so the delay can't grow. No allocation after `new`.

use super::event::{Bank, Timed};
use super::mixer::{Mixer, MixerSettings};
use super::BLOCK;
use std::sync::Arc;

/// Events waiting for their block, at most.
pub const PENDING: usize = 4096;
/// Blocks the game may be ahead of the device before blocks are skipped (200 ms).
pub const MAX_AHEAD: u64 = 12;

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
        }
    }

    /// Whether [`Pump::accept`] can take another event.
    pub fn has_room(&self) -> bool {
        self.pending.len() < PENDING
    }

    /// Takes an event; false (and nothing taken) when the waiting list is full.
    pub fn accept(&mut self, e: Timed) -> bool {
        if self.pending.len() == PENDING {
            return false;
        }
        // After every event at the same time or earlier: ties keep arrival order.
        let at = self.pending.iter().rposition(|p| p.time <= e.time).map_or(0, |i| i + 1);
        self.pending.insert(at, e);
        true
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
        let mut at = 0;
        while at < out.len() {
            if self.read == BLOCK {
                while committed >= self.mixer.time() + BLOCK as u64 * (MAX_AHEAD + 1) {
                    self.next_block();
                    self.skipped += BLOCK as u64;
                }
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
