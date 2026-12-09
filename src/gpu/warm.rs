//! Starting the graphics card early. Making a Direct3D device takes the
//! driver about 200 ms (RTX 3060 Ti, measured in this process twice: the
//! second device costs as much as the first, so it is the driver's own
//! set-up, not loading its files), and the split-sum table (`render::brdf`)
//! about 30 ms more. Neither needs the window or the scene, so
//! [`warm_up`] starts both on threads of their own as soon as the program
//! knows it will draw on the card, and [`super::GpuRenderer`] takes the
//! result when it is made: reading the scene and opening the window happen
//! meanwhile. What is made here is everything the renderer keeps that does
//! not depend on the picture's size; a renderer made with other options
//! (or with no warm-up) makes its own, as before.

use super::{materials, open_device, pipeline::Pipeline, textures::GpuTextures, timer::Timer, tone, GpuOptions};
use crate::sys::d3d11::{Context, Device};
use std::sync::Mutex;
use std::thread::JoinHandle;

/// The parts of a renderer that only need the device.
pub struct Core {
    pub device: Device,
    pub ctx: Context,
    pub software: bool,
    pub adapter: String,
    pub pipe: Pipeline,
    pub timer: Timer,
    pub textures: GpuTextures,
    pub materials: materials::GpuMaterials,
    pub tone: tone::GpuTone,
}

/// A warm-up in flight: the thread making the parts.
type Job = JoinHandle<Result<Core, String>>;

/// A warm-up in flight and the options it was started with.
static STARTED: Mutex<Option<(GpuOptions, Job)>> = Mutex::new(None);

/// Starts making the device and the size-independent parts on another
/// thread. Call it once, early; a second call while one runs does nothing.
pub fn warm_up(options: GpuOptions) {
    let mut started = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    if started.is_none() {
        *started = Some((options, std::thread::spawn(move || Core::new(options))));
    }
}

/// The warm-up's parts if one was started with `options` (waiting for it to
/// finish), else `None`. Either way, nothing is left in flight.
pub fn take(options: GpuOptions) -> Option<Result<Core, String>> {
    let (with, job) = STARTED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let core = job.join().unwrap_or_else(|_| Err("the graphics card's start-up thread panicked".to_string()));
    same(with, options).then_some(core)
}

/// Waits for a warm-up nobody took and drops what it made. Call it before
/// the program exits: a thread killed inside the driver could leave it locked.
pub fn settle() {
    let job = STARTED.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((_, job)) = job {
        let _ = job.join();
    }
}

/// Whether a warm-up started with `with` made what `options` asks for.
fn same(with: GpuOptions, options: GpuOptions) -> bool {
    with.software == options.software && with.debug == options.debug
}

impl Core {
    /// Makes the device and the parts; the split-sum table is worked out on
    /// a thread of its own while the driver sets the device up.
    pub fn new(options: GpuOptions) -> Result<Core, String> {
        let table = std::thread::spawn(crate::render::brdf::dfg);
        let (device, ctx, software) = open_device(options)?;
        let _ = table.join(); // a panic there panics again in `GpuMaterials::new`, on this thread
        Core::on(device, ctx, software)
    }

    /// The parts on a device already open (`lumel batch` keeps one: `super::sharing_device`).
    pub fn on(device: Device, ctx: Context, software: bool) -> Result<Core, String> {
        let adapter =
            crate::sys::dxgi::adapter_name(&device).map(|(name, _)| name).unwrap_or_else(|_| "unknown".into());
        let pipe = Pipeline::new(&device, std::mem::size_of::<super::constants::FrameConstants>())?;
        Ok(Core {
            timer: Timer::new(&device)?,
            textures: GpuTextures::new(&device)?,
            materials: materials::GpuMaterials::new(&device)?,
            tone: tone::GpuTone::new(&device)?,
            pipe,
            adapter,
            software,
            device,
            ctx,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warm_up_with_other_options_is_not_used() {
        let card = GpuOptions::default();
        let warp = GpuOptions { software: true, debug: false };
        let debug = GpuOptions { software: false, debug: true };
        assert!(same(card, card) && same(warp, warp));
        assert!(!same(warp, card) && !same(card, warp) && !same(debug, card));
    }
}
