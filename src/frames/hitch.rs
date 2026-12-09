//! Planted hitches, for testing the frame budget gate only: with
//! `LUMEL_TEST_HITCH=KIND@FRAME[,KIND@FRAME...]` set, `bench --gpu` and
//! `play --gpu` put one hitch of that kind inside frame FRAME's own time,
//! so `tests/frame_budget.rs` can prove each kind fails the budget, on a
//! busy PC too. Each is about 8 ms, twice the budget:
//!
//! - `cpu`: processor work (a fixed amount, so a slower or shared core takes longer);
//! - `sleep`: the frame's thread sleeps;
//! - `file`: a blocking read, answered 8 ms later (a socket on this PC: a
//!   real kernel I/O wait, like a file read that goes to the disk);
//! - `lock`: a lock another thread holds for 8 ms;
//! - `stall`: the processor waits for the card to finish 8 ms of drawing;
//! - `card`: 8 ms more drawing on the card, no wait on the processor.
//!
//! Unset, it costs one look at an empty list per frame.

use std::net::UdpSocket;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const HITCH: Duration = Duration::from_millis(8);
/// Steps of [`work`] that take about 8 ms on one core of the PC the budget is for.
const WORK_STEPS: u64 = 12_000_000;
/// Full-screen see-through rectangles that take the card about 8 ms at 1920x1080.
const CARD_QUADS: usize = 400;

/// The planted hitches: (kind, frame).
fn planted() -> &'static [(String, usize)] {
    static PLANTED: OnceLock<Vec<(String, usize)>> = OnceLock::new();
    PLANTED.get_or_init(|| {
        let text = std::env::var("LUMEL_TEST_HITCH").unwrap_or_default();
        text.split(',')
            .filter_map(|h| h.split_once('@'))
            .filter_map(|(kind, frame)| Some((kind.trim().to_string(), frame.trim().parse().ok()?)))
            .collect()
    })
}

/// A fixed amount of processor work.
fn work() -> u64 {
    let mut x = 1u64;
    for i in 0..WORK_STEPS {
        x = std::hint::black_box(x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(i));
    }
    x
}

/// Keeps another thread busy for `time` (a sleep's wake-up drifts by milliseconds).
fn busy_for(time: Duration) {
    let start = std::time::Instant::now();
    while start.elapsed() < time {
        std::hint::spin_loop();
    }
}

/// Frame `frame`'s planted hitch, if any, on `card` (the frame's card,
/// after its drawing is sent).
#[cfg(windows)]
pub fn plant(frame: usize, card: &mut (impl lumel::gpu12::Card + ?Sized)) -> Result<(), String> {
    for (kind, _) in planted().iter().filter(|(_, f)| *f == frame) {
        match kind.as_str() {
            "cpu" => {
                work();
            }
            "sleep" => std::thread::sleep(HITCH),
            "file" => {
                let at = |e: std::io::Error| format!("planted read: {e}");
                let reader = UdpSocket::bind("127.0.0.1:0").map_err(at)?;
                let to = reader.local_addr().map_err(at)?;
                let answer = std::thread::spawn(move || {
                    busy_for(HITCH);
                    UdpSocket::bind("127.0.0.1:0").and_then(|s| s.send_to(&[1], to)).ok();
                });
                reader.recv(&mut [0]).map_err(at)?;
                answer.join().ok();
            }
            "lock" => {
                let (lock, (held, hold)) = (Arc::new(Mutex::new(())), std::sync::mpsc::channel());
                let other = Arc::clone(&lock);
                let holder = std::thread::spawn(move || {
                    let _guard = other.lock();
                    held.send(()).ok();
                    busy_for(HITCH);
                });
                hold.recv().ok();
                drop(lock.lock());
                holder.join().ok();
            }
            "stall" => {
                card.draw_ui(&heavy(card), &mut lumel::text::Glyphs::default())?;
                card.finish()?;
            }
            "card" => card.draw_ui(&heavy(card), &mut lumel::text::Glyphs::default())?,
            other => return Err(format!("LUMEL_TEST_HITCH: no hitch called {other}")),
        }
    }
    Ok(())
}

/// [`CARD_QUADS`] nearly clear rectangles over the whole picture: work for the card, little for the processor.
#[cfg(windows)]
fn heavy(card: &(impl lumel::gpu12::Card + ?Sized)) -> lumel::ui::Frame {
    let (w, h) = (card.width() as i32, card.height() as i32);
    let quad = lumel::ui::Quad { x0: 0, y0: 0, x1: w, y1: h, rgba: [0, 0, 0, 1] };
    lumel::ui::Frame { parts: vec![lumel::ui::Part::Panels(vec![quad; CARD_QUADS])], atlas: Default::default() }
}
