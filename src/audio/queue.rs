//! The one-way queue from the game thread to the device thread: a fixed
//! ring of [`Timed`] events with one writer ([`Sender`]) and one reader
//! ([`Receiver`]), no locks and no allocation after it is made.
//!
//! The game adds a step's events with [`Sender::send`] and then calls
//! [`Sender::commit`] with the game time the step ends at; the device only
//! mixes a block once the game has committed past its end. When the ring
//! has no room for a step's events, starts are dropped first (lowest
//! priority, newest on ties), then settings that a later event of the same
//! step replaces (an older volume of the same voice, say), all counted.
//! Stops and the latest of each setting are never dropped: what still
//! doesn't fit waits in the sender and goes with the next commit, and while
//! it waits the committed time stays at its time, so the device waits
//! (silence) rather than mixing a block without it: live stays the offline
//! render.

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
    /// frame `through` (exclusive). Returns how many events were dropped.
    pub fn commit(&mut self, bank: &Bank, through: u64) -> usize {
        let n = self.queue.slots.len();
        let tail = self.queue.tail.load(Ordering::Relaxed);
        let free = n - (tail - self.queue.head.load(Ordering::Acquire));
        let dropped = if self.outbox.len() > free { self.make_room(bank, self.outbox.len() - free) } else { 0 };
        let q = &self.queue;
        let written = self.outbox.len().min(free);
        for (k, e) in self.outbox.drain(..written).enumerate() {
            // The slot is free: the reader is done with everything before `head`.
            unsafe { (*q.slots[(tail + k) % n].get()).write(e) };
        }
        q.tail.store(tail + written, Ordering::Release);
        // An event still waiting here holds the device back to its time, so
        // no block it belongs to is mixed without it.
        let through = self.outbox.iter().map(|e| e.time).min().map_or(through, |t| t.min(through));
        q.committed.fetch_max(through, Ordering::AcqRel);
        q.dropped.fetch_add(dropped as u64, Ordering::Relaxed);
        dropped
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    /// Events that didn't fit and wait for the next commit.
    pub fn held(&self) -> usize {
        self.outbox.len()
    }

    /// Drops up to `excess` events from the outbox: starts first (lowest
    /// priority, newest on ties), then settings that a later event in the
    /// outbox replaces. Returns how many went.
    fn make_room(&mut self, bank: &Bank, excess: usize) -> usize {
        #[derive(PartialEq)]
        enum Key {
            Volume(u32),
            Position(u32),
            Listener,
            Bus(usize),
        }
        let mut seen = Vec::new();
        let mut rank = vec![None; self.outbox.len()];
        for (i, e) in self.outbox.iter().enumerate().rev() {
            let key = match e.event {
                Event::Play(p) => {
                    rank[i] = Some((0, bank.priority(p.source)));
                    continue;
                }
                Event::Stop(_) | Event::StopAll => continue,
                Event::SetVolume(v, _) => Key::Volume(v.0),
                Event::SetPosition(v, _) => Key::Position(v.0),
                Event::SetListener(_) => Key::Listener,
                Event::SetBusVolume(b, _) => Key::Bus(b.index()),
            };
            if seen.contains(&key) {
                rank[i] = Some((1, 0));
            } else {
                seen.push(key);
            }
        }
        let mut order: Vec<usize> = (0..rank.len()).filter(|&i| rank[i].is_some()).collect();
        order.sort_by_key(|&i| (rank[i], std::cmp::Reverse(i)));
        let mut gone = vec![false; rank.len()];
        order.iter().take(excess).for_each(|&i| gone[i] = true);
        let mut i = 0;
        self.outbox.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
        excess.min(order.len())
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
