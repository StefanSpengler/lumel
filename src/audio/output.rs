//! The live device: a thread of its own that keeps the speakers fed.
//!
//! [`Output::start`] never fails: with no audio system, no output device,
//! a device that won't open, `mute`, or the environment variable
//! `LUMEL_MUTE=1`, it runs a silent device that still takes the game's
//! events and mixes on pace, so the game behaves the same either way. The
//! thread waits on the device's "need more" event and writes
//! [`super::Pump`] blocks straight into the device buffer: no locks,
//! allocation or file reads in that loop. When Windows picks another
//! default output, or the device disappears, it closes the stream and opens
//! the new default, and the mix carries on where it was.

use super::event::{Bank, Timed};
use super::mixer::MixerSettings;
use super::pump::{Pump, PENDING};
use super::queue::{Queue, Receiver, Sender};
use crate::sys::audio_thread::{wait_any, ComThread, Event, ProAudio};
use crate::sys::audio_watch::DefaultOutputWatch;
use crate::sys::wasapi::{Enumerator, Stream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone, Debug)]
pub struct OutputSettings {
    pub mixer: MixerSettings,
    /// A silent device, whatever is plugged in.
    pub mute: bool,
    /// Events the queue holds.
    pub queue: usize,
    /// The game frame the device starts at (the game may be running already).
    pub start: u64,
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings { mixer: MixerSettings::default(), mute: false, queue: PENDING, start: 0 }
    }
}

/// How the device is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputStats {
    /// The device's name; None while silent.
    pub device: Option<String>,
    /// Why it is silent, if it is.
    pub silent_because: Option<String>,
    /// Frames per period with small periods (IAudioClient3), else None.
    pub period_frames: Option<u32>,
    pub buffer_frames: u32,
    /// Frames handed to the device.
    pub played: u64,
    /// Silent frames while waiting for the game (start-up included).
    pub gaps: u64,
    /// Frames mixed and thrown away because the device fell behind.
    pub skipped: u64,
    /// Times the stream was opened again (device change or loss).
    pub reopened: u32,
    /// Events dropped because the queue was full (starts, replaced settings).
    pub dropped: u64,
    /// Events the device dropped because its waiting list was full (far-future starts first).
    pub waiting_dropped: u64,
    /// Events that didn't fit in the queue and wait in the game for the next commit.
    pub held: usize,
}

#[derive(Default)]
struct Info {
    device: Option<String>,
    silent_because: Option<String>,
    period_frames: Option<u32>,
    buffer_frames: u32,
}

struct Shared {
    stop: AtomicBool,
    changed: Arc<AtomicBool>,
    wake: Arc<Event>,
    played: AtomicU64,
    gaps: AtomicU64,
    skipped: AtomicU64,
    waiting_dropped: AtomicU64,
    reopened: AtomicU32,
    /// Written only when the stream opens or fails, never in the steady loop.
    info: Mutex<Info>,
    /// Tests: each bus's heard volume in the device's mixer, while silent.
    #[cfg(test)]
    heard: Mutex<Vec<f32>>,
}

/// The game's handle on the live device. Dropping it stops the thread.
pub struct Output {
    sender: Sender,
    banks: std::sync::mpsc::Sender<(Arc<Bank>, u64)>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    pub fn start(bank: Arc<Bank>, settings: OutputSettings) -> Output {
        let mute = settings.mute || std::env::var("LUMEL_MUTE").is_ok_and(|v| v == "1");
        let (sender, receiver) = Queue::channel(settings.queue);
        let wake = Arc::new(Event::new().expect("an event handle"));
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            changed: Arc::new(AtomicBool::new(false)),
            wake,
            played: AtomicU64::new(0),
            gaps: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            waiting_dropped: AtomicU64::new(0),
            reopened: AtomicU32::new(0),
            info: Mutex::new(Info::default()),
            #[cfg(test)]
            heard: Mutex::new(Vec::new()),
        });
        let pump = Pump::starting_at(bank, settings.mixer, settings.start);
        let s = shared.clone();
        let (banks, new_banks) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("lumel audio".into())
            .spawn(move || run(&s, Feed { pump, rx: receiver, banks: new_banks }, mute))
            .expect("the audio thread");
        Output { sender, banks, shared, thread: Some(thread) }
    }

    /// Mixes from `bank` from game frame `from` on: a bigger one with every
    /// sound and cue of the last at the same places (a new scene, a changed
    /// file). Call it before sending events that use what is new; the device
    /// takes it after reading those events and swaps at `from`
    /// ([`Pump::set_bank_at`]).
    pub fn set_bank(&mut self, bank: Arc<Bank>, from: u64) {
        let _ = self.banks.send((bank, from));
    }

    /// Adds an event to the step being built.
    pub fn send(&mut self, event: Timed) {
        self.sender.send(event);
    }

    /// Hands the step's events over; the game has reached frame `through`.
    /// Returns how many events were dropped (queue full); stops never are.
    pub fn commit(&mut self, bank: &Bank, through: u64) -> usize {
        self.sender.commit(bank, through)
    }

    /// Acts as if Windows had picked another default output (tests the reopening).
    #[cfg(test)]
    pub fn pretend_default_changed(&self) {
        self.shared.changed.store(true, Ordering::Release);
        self.shared.wake.set();
    }

    /// The volume each bus is heard at in the device's mixer (tests; a silent device only).
    #[cfg(test)]
    pub fn heard(&self) -> Vec<f32> {
        self.shared.heard.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn stats(&self) -> OutputStats {
        let s = &self.shared;
        let info = s.info.lock().unwrap_or_else(|e| e.into_inner());
        OutputStats {
            device: info.device.clone(),
            silent_because: info.silent_because.clone(),
            period_frames: info.period_frames,
            buffer_frames: info.buffer_frames,
            played: s.played.load(Ordering::Relaxed),
            gaps: s.gaps.load(Ordering::Relaxed),
            skipped: s.skipped.load(Ordering::Relaxed),
            reopened: s.reopened.load(Ordering::Relaxed),
            dropped: self.sender.queue().dropped(),
            waiting_dropped: s.waiting_dropped.load(Ordering::Relaxed),
            held: self.sender.held(),
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What the thread mixes from: the pump, the queue and new banks.
struct Feed {
    pump: Pump,
    rx: Receiver,
    banks: std::sync::mpsc::Receiver<(Arc<Bank>, u64)>,
}

impl Feed {
    /// Takes the queued events, then any new bank (sent before those events);
    /// returns the committed time.
    fn take(&mut self) -> u64 {
        let committed = self.pump.take_from(&mut self.rx);
        while let Ok((bank, from)) = self.banks.try_recv() {
            self.pump.set_bank_at(bank, from);
        }
        committed
    }
}

fn run(shared: &Shared, mut feed: Feed, mute: bool) {
    let _com = ComThread::init();
    let _pro = ProAudio::start();
    let watch = if mute {
        Err("muted".to_string())
    } else {
        Enumerator::new().and_then(|e| DefaultOutputWatch::new(e, shared.changed.clone(), shared.wake.clone()))
    };
    let Ok(buffer_event) = Event::new() else {
        // No event to wait on a device with: stay a silent device (still reading the queue) until stopped.
        while !shared.stop.load(Ordering::Acquire) {
            silent(shared, &mut feed, false);
        }
        return;
    };
    let mut first = true;
    while !shared.stop.load(Ordering::Acquire) {
        shared.changed.store(false, Ordering::Release);
        let opened = match &watch {
            Ok(w) => w.enumerator().default_output().and_then(|d| Ok((Stream::open(&d, &buffer_event)?, d.name()))),
            Err(e) => Err(e.clone()),
        };
        if !first {
            shared.reopened.fetch_add(1, Ordering::Relaxed);
        }
        first = false;
        let mut info = shared.info.lock().unwrap_or_else(|e| e.into_inner());
        match opened {
            Ok((stream, name)) => {
                *info = Info {
                    device: Some(name),
                    silent_because: None,
                    period_frames: stream.period_frames,
                    buffer_frames: stream.buffer_frames,
                };
                drop(info);
                play(shared, &stream, &buffer_event, &mut feed);
                stream.stop();
            }
            Err(why) => {
                *info = Info { silent_because: Some(why), ..Info::default() };
                drop(info);
                silent(shared, &mut feed, watch.is_ok());
            }
        }
    }
}

/// Feeds the stream until the thread stops, the default output changes, or the device is lost.
fn play(shared: &Shared, stream: &Stream, buffer_event: &Event, from: &mut Feed) {
    let mut feed = || -> Result<(), i32> {
        let committed = from.take();
        let pump = &mut from.pump;
        let room = stream.room()?;
        if room > 0 {
            stream.write(room, |out| pump.fill(out, committed))?;
            shared.played.fetch_add(room as u64, Ordering::Relaxed);
            shared.gaps.store(pump.gaps, Ordering::Relaxed);
            shared.skipped.store(pump.skipped, Ordering::Relaxed);
        }
        shared.waiting_dropped.store(pump.dropped, Ordering::Relaxed);
        Ok(())
    };
    if feed().is_err() || stream.start().is_err() {
        return;
    }
    loop {
        wait_any(&[buffer_event, &shared.wake], 200);
        if shared.stop.load(Ordering::Acquire) || shared.changed.load(Ordering::Acquire) || feed().is_err() {
            return;
        }
    }
}

/// No device: keep taking events and mixing on pace, and try the default
/// output again every second (at once when Windows says it changed).
fn silent(shared: &Shared, feed: &mut Feed, retry: bool) {
    for _ in 0..if retry { 100 } else { u32::MAX } {
        wait_any(&[&shared.wake], 10);
        if shared.stop.load(Ordering::Acquire) || shared.changed.load(Ordering::Acquire) {
            return;
        }
        let committed = feed.take();
        feed.pump.catch_up(committed);
        shared.waiting_dropped.store(feed.pump.dropped, Ordering::Relaxed);
        #[cfg(test)]
        {
            let heard = (0..super::MAX_BUSES).map(|b| feed.pump.mixer.heard(super::Bus(b as u8)));
            *shared.heard.lock().unwrap_or_else(|e| e.into_inner()) = heard.collect();
        }
    }
}
