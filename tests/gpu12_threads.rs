//! Direct3D 12 on several threads at once, as a test binary runs it: a
//! process gets one device per card, shared by every renderer, each with its
//! own queue. NVIDIA's driver dies when a queue is made or let go of while
//! another thread makes or lets go of a resource (`sys::com::alone`), so the
//! two never overlap. Runs on the graphics card; a PC without Direct3D 12 skips quietly.

#![cfg(windows)]

use lumel::sys::com::{alone, beside};
use lumel::sys::d3d12::{create_device, Device, Queue, Resource, ResourceDesc, HEAP_UPLOAD, STATE_GENERIC_READ};
use std::time::{Duration, Instant};

/// How long this thread holds a release (or a queue) while another waits:
/// far longer than making a queue takes (about 15 ms on an RTX 3060 Ti).
const HOLD: Duration = Duration::from_millis(300);

/// The card's device, or `None` where Direct3D 12 can't open.
fn card() -> Option<Device> {
    let device = create_device(false, false).ok()?;
    if std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert_ne!(device.adapter, "Microsoft Basic Render Driver", "LUMEL_EXPECT_GPU is set but the card didn't open");
    }
    Some(device)
}

fn buffer(device: &Device) -> Resource {
    device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(256, 0), STATE_GENERIC_READ, None).expect("a buffer")
}

/// Runs `other` on another thread while this one is inside [`alone`] (or
/// [`beside`]) for [`HOLD`]: when this one left, and what `other` gave.
fn while_held<T: Send>(queue: bool, other: impl FnOnce() -> T + Send) -> (Instant, T) {
    std::thread::scope(|s| {
        let mut handle = None;
        let hold = || {
            handle = Some(s.spawn(other));
            std::thread::sleep(HOLD);
            Instant::now()
        };
        let left = if queue { alone(hold) } else { beside(hold) };
        (left, handle.expect("spawned").join().expect("the other thread"))
    })
}

#[test]
fn a_queue_is_made_and_let_go_of_only_while_no_resource_is() {
    let Some(device) = card() else { return };
    // This thread is inside a resource's release: the queue waits for it, made and gone.
    let on = device.clone();
    let (left, made) = while_held(false, move || {
        drop(Queue::new(&on).expect("a queue"));
        Instant::now()
    });
    assert!(made > left, "a queue was made while a resource was let go of");
    let queue = Queue::new(&device).expect("a queue");
    let (left, gone) = while_held(false, move || {
        drop(queue);
        Instant::now()
    });
    assert!(gone > left, "a queue was let go of while a resource was");
}

#[test]
fn a_resource_is_made_and_let_go_of_only_while_no_queue_is() {
    let Some(device) = card() else { return };
    let old = buffer(&device);
    // This thread is making or letting go of a queue: the resources wait for it, let go and made.
    let (left, gone) = while_held(true, move || {
        drop(old);
        Instant::now()
    });
    assert!(gone > left, "a resource was let go of while a queue was");
    let (left, made) = while_held(true, move || {
        let _new = buffer(&device);
        Instant::now()
    });
    assert!(made > left, "a resource was made while a queue was");
}
