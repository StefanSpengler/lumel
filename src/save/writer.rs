//! The thread that puts saves on the disk, so a game step never waits for
//! one: the temp file, its flush (`sync_all`) and the two write-through
//! moves (`super::write_file`) all happen here, in the order the saves were
//! asked for. At most [`QUEUE`] saves wait for the disk (asking for more
//! waits until one is taken); dropping the writer finishes the queued saves
//! and joins the thread.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::thread::JoinHandle;

/// Saves waiting for the disk at most.
pub const QUEUE: usize = 8;

/// One save to put on the disk: its number, folder, slot and the file's text.
type Job = (u64, PathBuf, String, String);

#[derive(Debug)]
pub struct Writer {
    jobs: Option<SyncSender<Job>>,
    done: Receiver<(u64, Result<(), String>)>,
    thread: Option<JoinHandle<()>>,
    /// Finished saves whose results haven't been taken, by number.
    finished: HashMap<u64, Result<(), String>>,
    /// The last save asked for, and the last one finished (they finish in order).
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
                    let _ = sent.send((id, super::write_file(&dir, &slot, &text)));
                }
            })
            .map_err(|e| format!("can't start the thread that writes saves: {e}"))?;
        Ok(Writer { jobs: Some(jobs), done, thread: Some(thread), finished: HashMap::new(), asked: 0, through: 0 })
    }

    /// Queues `text` as `slot`'s file in `dir` (waits while [`QUEUE`] are
    /// queued); the save's number.
    pub fn ask(&mut self, dir: PathBuf, slot: &str, text: String) -> u64 {
        self.asked += 1;
        let sent = self.jobs.as_ref().map(|jobs| jobs.send((self.asked, dir, slot.to_string(), text)));
        if !matches!(sent, Some(Ok(()))) {
            self.finished.insert(self.asked, Err("the thread that writes saves stopped".into()));
            self.through = self.asked;
        }
        self.asked
    }

    /// Waits until saves up to `id` are on the disk.
    fn wait_through(&mut self, id: u64) {
        while self.through < id {
            match self.done.recv() {
                Ok((done, result)) => {
                    self.finished.insert(done, result);
                    self.through = done;
                }
                Err(_) => {
                    for lost in self.through + 1..=self.asked {
                        self.finished.insert(lost, Err("the thread that writes saves stopped".into()));
                    }
                    self.through = self.asked;
                }
            }
        }
    }

    /// Whether save `id` has finished, without waiting.
    pub fn finished(&mut self, id: u64) -> bool {
        while let Ok((done, result)) = self.done.try_recv() {
            self.finished.insert(done, result);
            self.through = done;
        }
        self.through >= id
    }

    /// Waits until save `id` is on the disk; how it went (taken once).
    pub fn wait(&mut self, id: u64) -> Result<(), String> {
        self.wait_through(id);
        self.finished.remove(&id).unwrap_or(Ok(()))
    }

    /// Waits until every save asked for is on the disk (their results stay to be taken).
    pub fn flush(&mut self) {
        self.wait_through(self.asked);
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
