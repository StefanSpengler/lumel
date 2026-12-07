//! The one-way queue from the game thread to the device thread: a fixed
//! ring of [`Timed`] events with one writer ([`Sender`]) and one reader
//! ([`Receiver`]), no locks and no allocation after it is made.
//!
//! The game adds a step's events with [`Sender::send`] and then calls
//! [`Sender::commit`] with the game time the step ends at; the device only
//! mixes a block once the game has committed past its end. When the ring
//! has no room for a step's events, starts are dropped, lowest priority
//! first (newest on ties), and counted; stops, volumes and positions are
//! never dropped for a start.

use super::event::{Bank, Event, Timed};
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

pub struct Queue {
    slots: Box<[UnsafeCell<MaybeUninit<Timed>>]>,
    /// Next slot to read (only the reader moves it).
    head: AtomicUsize,
    /// Next slot to write (only the writer moves it).
    tail: AtomicUsize,
    committed: AtomicU64,
    dropped: AtomicU64,
}

// One writer and one reader, each owned by one thread; a slot is only read
// after the writer published it with `tail`, and only rewritten after the
// reader gave it back with `head`.
unsafe impl Sync for Queue {}
unsafe impl Send for Queue {}

impl Queue {
    /// A queue holding `capacity` events, as its two ends.
    pub fn channel(capacity: usize) -> (Sender, Receiver) {
        let capacity = capacity.max(2);
        let slots = (0..capacity).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect();
        let q = Arc::new(Queue {
            slots,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            committed: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        });
        (Sender { queue: q.clone(), outbox: Vec::new() }, Receiver { queue: q })
    }

    /// Game time (in frames) through which every event has been sent.
    pub fn committed(&self) -> u64 {
        self.committed.load(Ordering::Acquire)
    }

    /// Starts dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// The game's end. Not `Clone`: one writer only.
pub struct Sender {
    queue: Arc<Queue>,
    outbox: Vec<Timed>,
}

impl Sender {
    /// Adds an event to the step being built.
    pub fn send(&mut self, event: Timed) {
        self.outbox.push(event);
    }

    /// Hands the step's events to the device and says the game has reached
    /// frame `through` (exclusive). Returns how many starts were dropped.
    pub fn commit(&mut self, bank: &Bank, through: u64) -> usize {
        let q = &self.queue;
        let n = q.slots.len();
        let tail = q.tail.load(Ordering::Relaxed);
        let free = n - (tail - q.head.load(Ordering::Acquire));
        let mut dropped = 0;
        while self.outbox.len() > free {
            // The lowest priority start, the newest on ties; with no start left, the newest event.
            let rank = |e: &Timed| match e.event {
                Event::Play(p) => bank.priority(p.source) as u16,
                _ => 256,
            };
            let i = (0..self.outbox.len()).rev().min_by_key(|&i| rank(&self.outbox[i])).unwrap();
            self.outbox.remove(i);
            dropped += 1;
        }
        let written = self.outbox.len();
        for (k, e) in self.outbox.drain(..).enumerate() {
            // The slot is free: the reader is done with everything before `head`.
            unsafe { (*q.slots[(tail + k) % n].get()).write(e) };
        }
        q.tail.store(tail + written, Ordering::Release);
        q.committed.fetch_max(through, Ordering::AcqRel);
        q.dropped.fetch_add(dropped as u64, Ordering::Relaxed);
        dropped
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }
}

/// The device's end. Not `Clone`: one reader only.
pub struct Receiver {
    queue: Arc<Queue>,
}

impl Receiver {
    /// The oldest event not read yet.
    pub fn pop(&mut self) -> Option<Timed> {
        let q = &self.queue;
        let head = q.head.load(Ordering::Relaxed);
        if head == q.tail.load(Ordering::Acquire) {
            return None;
        }
        let e = unsafe { (*q.slots[head % q.slots.len()].get()).assume_init_read() };
        q.head.store(head + 1, Ordering::Release);
        Some(e)
    }

    /// The oldest event not read yet, left in the queue.
    pub fn peek(&self) -> Option<Timed> {
        let q = &self.queue;
        let head = q.head.load(Ordering::Relaxed);
        if head == q.tail.load(Ordering::Acquire) {
            return None;
        }
        Some(unsafe { (*q.slots[head % q.slots.len()].get()).assume_init_read() })
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }
}
