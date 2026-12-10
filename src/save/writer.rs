//! The thread that puts saves on the disk, so a game step never waits for
//! one: the temp file, its flush (`sync_all`) and the two write-through
//! moves (`super::write_file`) all happen here, in the order the saves were
//! asked for. At most [`QUEUE`] saves wait for the disk (asking for more
//! waits until one is taken); dropping the writer finishes the queued saves
//! and joins the thread.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::thread::JoinHandle;

/// Saves waiting for the disk at most.
pub const QUEUE: usize = 8;

/// One save to put on the disk: its number, folder, slot and the file's text.
type Job = (u64, PathBuf, String, String);

const STOPPED: &str = "the thread that writes saves stopped";

#[derive(Debug)]
pub struct Writer {
    jobs: Option<SyncSender<Job>>,
    done: Receiver<(u64, Result<(), String>)>,
    thread: Option<JoinHandle<()>>,
    /// Finished saves whose results haven't been taken, oldest first: saves
    /// finish and are taken in the order asked, so this never churns.
    finished: VecDeque<(u64, Result<(), String>)>,
    /// The last save asked for, and the last one finished.
    asked: u64,
    through: u64,
}

impl Writer {
    pub fn start() -> Result<Writer, String> {
        let (jobs, inbox) = sync_channel::<Job>(QUEUE);
        let (sent, done) = channel();
        let thread = std::thread::Builder::new()
            .name("lumel saves".into())
            .spawn(move || {
                for (id, dir, slot, text) in inbox {
                    let result = super::write_file(&dir, &slot, &text);
                    // Let go of the job before telling: whoever waits for this
                    // save then sees none of its memory still held.
                    drop((dir, slot, text));
                    let _ = sent.send((id, result));
                }
            })
            .map_err(|e| format!("can't start the thread that writes saves: {e}"))?;
        let finished = VecDeque::with_capacity(super::TOLD_ROOM);
        Ok(Writer { jobs: Some(jobs), done, thread: Some(thread), finished, asked: 0, through: 0 })
    }

    /// Queues `text` as `slot`'s file in `dir` (waits while [`QUEUE`] are
    /// queued); the save's number.
    pub fn ask(&mut self, dir: PathBuf, slot: &str, text: String) -> u64 {
        self.asked += 1;
        let sent = self.jobs.as_ref().map(|jobs| jobs.send((self.asked, dir, slot.to_string(), text)));
        if !matches!(sent, Some(Ok(()))) {
            self.finished.push_back((self.asked, Err(STOPPED.into())));
            self.through = self.asked;
        }
        self.asked
    }

    /// Takes the results that came in; waits for them until save `id`'s has (if `wait`).
    fn take_results(&mut self, id: u64, wait: bool) {
        while self.through < id {
            let got = if wait { self.done.recv().ok() } else { self.done.try_recv().ok() };
            match got {
                Some((done, result)) => {
                    self.finished.push_back((done, result));
                    self.through = done;
                }
                None if wait => {
                    for lost in self.through + 1..=self.asked {
                        self.finished.push_back((lost, Err(STOPPED.into())));
                    }
                    self.through = self.asked;
                }
                None => return,
            }
        }
    }

    /// Takes the results that came in, without waiting (each step does, so
    /// they wait in [`Writer`]'s own list, not in the channel's blocks).
    pub fn take_ready(&mut self) {
        self.take_results(self.asked, false);
    }

    /// Whether save `id` has finished, without waiting.
    pub fn finished(&mut self, id: u64) -> bool {
        self.take_results(id, false);
        self.through >= id
    }

    /// Waits until save `id` is on the disk; how it went (taken once, in the order asked).
    pub fn wait(&mut self, id: u64) -> Result<(), String> {
        self.take_results(id, true);
        while self.finished.front().is_some_and(|f| f.0 < id) {
            self.finished.pop_front();
        }
        match self.finished.front() {
            Some((done, _)) if *done == id => self.finished.pop_front().expect("looked at above").1,
            _ => Ok(()),
        }
    }

    /// Waits until every save asked for is on the disk (their results stay to be taken).
    pub fn flush(&mut self) {
        self.take_results(self.asked, true);
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // No more saves: the thread writes the queued ones, then ends.
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
