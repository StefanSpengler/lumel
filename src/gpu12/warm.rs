//! Starting the card early and making every pipeline state up front, so no
//! frame waits for the driver to compile a shader. Making a pass's pipeline
//! state is the driver turning its shaders into the card's code: 1 to 15 ms
//! each on an RTX 3060 Ti (more with a cold disk cache), and the first frame
//! of the hub asked for a dozen of them (62 ms before this). Direct3D 12 lets
//! a device make pipeline states on several threads at once, so
//! [`Pipelines::warm`] makes all of them (every pass, the UI's, the outputs',
//! every compute shader on the shared root signature) spread over the
//! processor's cores while the renderer is made. One that fails there is
//! made again when a frame asks for it, which then says why.
//!
//! Opening the device takes the driver about 150 ms and needs neither the
//! window nor the scene, so [`warm_up`] starts the device and the pipeline
//! states on a thread of their own as soon as the program knows it will
//! draw on the card; [`super::D3d12Renderer`] takes them when it is made,
//! reading the scene and opening the window happening meanwhile. `lumel
//! batch` makes a renderer per command: inside [`sharing_device`] they share
//! one device (the frame gate runs every case in one batch).

use super::pipelines::{self, Pipelines, Pso};
use super::ray_shadows::RayShadows;
use super::{outputs, ui};
use crate::sys::d3d12::{create_device, Device, PipelineState, RootSignature};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;

/// One pipeline state to make.
#[derive(Clone, Copy)]
enum Job {
    Pass(Pso),
    Ui(ui::Pass),
    Output(usize),
    Compute(&'static str),
    /// The ray tracing passes' (where the card traces): bounce light's probe
    /// rays, the sun's traced shadow, a traced frame's instances.
    Bounce,
    Shadows,
    Instances,
}

/// What a job made.
enum Made {
    One(PipelineState),
    Rooted((RootSignature, PipelineState)),
    Shadows(RayShadows),
}

/// The ray tracing passes' pipelines, made up front where the card traces;
/// each pass takes its own the first time it runs (and makes it then if it isn't here).
#[derive(Default)]
pub struct Traced {
    pub bounce: Option<(RootSignature, PipelineState)>,
    pub shadows: Option<RayShadows>,
    pub instances: Option<PipelineState>,
}

/// Every compute shader on the shared root signature.
const COMPUTES: [&str; 17] = [
    "cs_bounce_atlas",
    "cs_scatter",
    "cs_spin",
    "cs_cull_mark",
    "cs_cull_blocks",
    "cs_cull_write",
    "cs_cull_args",
    "cs_occl_hiz",
    "cs_bloom_down",
    "cs_bloom_up",
    "cs_bloom_last",
    "cs_meter",
    "cs_adapt",
    "cs_fog_light",
    "cs_fog_sum",
    "cs_sky_view",
    "cs_aerial",
];

/// A device and a root signature shared by the threads that make pipeline states.
struct Shared<'a>(&'a Device, &'a RootSignature);

// SAFETY: ID3D12Device is free-threaded (its Create* calls may run on several
// threads at once: "Multi-engine synchronization" and "Free-threaded" in the
// Direct3D 12 docs), and a root signature never changes once made.
unsafe impl Sync for Shared<'_> {}

impl Shared<'_> {
    fn make(&self, job: Job) -> Result<Made, String> {
        let Shared(device, root) = *self;
        Ok(match job {
            Job::Pass(p) => Made::One(pipelines::make(device, root, p)?),
            Job::Ui(p) => Made::One(ui::make(device, root, p)?),
            Job::Output(k) => Made::One(outputs::make(device, root, k)?),
            Job::Compute(entry) => Made::One(pipelines::make_compute(device, root, entry)?),
            Job::Bounce => Made::Rooted(super::bounce_inputs::pipeline(device, super::bounce_rays::DXIL)?),
            Job::Shadows => Made::Shadows(RayShadows::new(device)?),
            Job::Instances => Made::One(device.compute_pipeline(root, super::accel_card::DXIL)?),
        })
    }
}

impl Pipelines {
    /// Makes every pipeline state not made yet, on up to eight threads at
    /// once. One that fails stays unmade: a frame that asks for it makes it
    /// again and gets the error.
    pub fn warm(&mut self, device: &Device) {
        let mut jobs: Vec<Job> = Vec::new();
        // The slowest first (the ray tracing passes' shaders are the biggest), so no thread is left with one at the end.
        if device.features().raytracing_tier >= 11 {
            let t = &self.traced;
            let traced = [
                (Job::Bounce, super::bounce_rays::compiled() && t.bounce.is_none()),
                (Job::Shadows, super::ray_shadows::compiled() && t.shadows.is_none()),
                (Job::Instances, super::accel_card::compiled() && t.instances.is_none()),
            ];
            jobs.extend(traced.into_iter().filter(|j| j.1).map(|j| j.0));
        }
        jobs.extend(Pso::ALL.into_iter().filter(|p| self.made[*p as usize].is_none()).map(Job::Pass));
        jobs.extend(ui::Pass::ALL.into_iter().filter(|p| self.ui[*p as usize].is_none()).map(Job::Ui));
        jobs.extend((0..outputs::PASSES).filter(|k| self.outputs[*k].is_none()).map(Job::Output));
        let missing = |e: &&'static str| !self.computes.iter().any(|(c, _)| c == e);
        jobs.extend(COMPUTES.into_iter().filter(missing).map(Job::Compute));
        let shared = Shared(device, &self.root);
        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8).min(jobs.len());
        let made: Vec<(Job, Made)> = std::thread::scope(|s| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    s.spawn(|| {
                        let mut mine = Vec::new();
                        while let Some(&job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                            if let Ok(made) = shared.make(job) {
                                mine.push((job, made));
                            }
                        }
                        mine
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
        });
        for (job, made) in made {
            match (job, made) {
                (Job::Pass(p), Made::One(pso)) => self.made[p as usize] = Some(pso),
                (Job::Ui(p), Made::One(pso)) => self.ui[p as usize] = Some(pso),
                (Job::Output(k), Made::One(pso)) => self.outputs[k] = Some(pso),
                (Job::Compute(entry), Made::One(pso)) => self.computes.push((entry, pso)),
                (Job::Instances, Made::One(pso)) => self.traced.instances = Some(pso),
                (_, Made::Rooted(rooted)) => self.traced.bounce = Some(rooted),
                (_, Made::Shadows(rays)) => self.traced.shadows = Some(rays),
                _ => unreachable!("each job makes its own kind"),
            }
        }
    }

    /// How many pipeline states are made (tests).
    pub fn made_count(&self) -> usize {
        let count = |slots: &[Option<PipelineState>]| slots.iter().filter(|s| s.is_some()).count();
        count(&self.made) + count(&self.ui) + count(&self.outputs) + self.computes.len()
    }
}

/// Every pipeline state on the shared root signature (what [`Pipelines::warm`] makes when none fails).
const ALL: usize = Pso::ALL.len() + ui::PASSES + outputs::PASSES + COMPUTES.len();

impl super::D3d12Renderer {
    /// How many pipeline states the shared root signature has made, of how
    /// many there are: all of them once made (tests: none waits for a frame).
    pub fn pipelines_made(&self) -> (usize, usize) {
        (self.pipes.made_count(), ALL)
    }
}

/// What a renderer needs that the window and the scene don't: the device and every pipeline state.
pub struct Core {
    pub device: Device,
    pub pipes: Pipelines,
}

impl Core {
    /// A device on the card (on WARP with `software`, or when the card has no
    /// Direct3D 12), with the debug layer when asked and installed, and every pipeline state.
    pub fn new(software: bool, debug: bool) -> Result<Core, String> {
        let made = device(software, debug)
            // No debug layer installed: draw without it.
            .or_else(|e| if debug { device(software, false) } else { Err(e) });
        // No card that does Direct3D 12: WARP does it on every Windows 10 PC, said once, as it is slow.
        let device = match (made, software) {
            (Err(why), false) => {
                let warp = create_device(true, false)?;
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| eprintln!("warning: {}", software_line(&why)));
                warp
            }
            (made, _) => made?,
        };
        Core::on(device)
    }

    /// The pipeline states on a device already open (`lumel batch` keeps one: [`sharing_device`]).
    pub fn on(device: Device) -> Result<Core, String> {
        let mut pipes = Pipelines::new(&device)?;
        pipes.warm(&device);
        Ok(Core { device, pipes })
    }
}

/// What drawing on WARP instead of the card means, and why (`doctor` says it too).
pub fn software_line(why: &str) -> String {
    format!("drawing on WARP, Windows' software card, many times slower: the graphics card has no Direct3D 12 ({why})")
}

/// A device: on the card unless `software`. `LUMEL_RENDERER_FAIL=d3d12-card` makes the card's
/// fail (as on a PC whose card has no Direct3D 12), to try the drop to WARP.
fn device(software: bool, debug: bool) -> Result<Device, String> {
    match !software && std::env::var("LUMEL_RENDERER_FAIL").is_ok_and(|v| v == "d3d12-card") {
        true => Err("the card's device was made to fail (LUMEL_RENDERER_FAIL)".into()),
        false => create_device(software, debug),
    }
}

/// Why the graphics card can't draw through Direct3D 12 (a window then draws on WARP), or `None`.
pub fn card_missing() -> Option<String> {
    device(false, false).err()
}

/// A warm-up in flight: the options it was started with and the thread making the core.
type Started = ((bool, bool), JoinHandle<Result<Core, String>>);
static STARTED: Mutex<Option<Started>> = Mutex::new(None);

/// Starts making the device and every pipeline state on another thread
/// (`software`: on WARP). Call it once, early; a second call while one runs does nothing.
pub fn warm_up(software: bool) {
    let debug = debug_asked();
    let mut started = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    if started.is_none() {
        *started = Some(((software, debug), std::thread::spawn(move || Core::new(software, debug))));
    }
}

/// The warm-up's core if one was started with these options (waiting for
/// it to finish), else `None`. Either way, nothing is left in flight.
pub(super) fn take(software: bool, debug: bool) -> Option<Result<Core, String>> {
    take_from(&STARTED, (software, debug))
}

/// [`take`] from `slot`, for the options `asked`.
fn take_from(slot: &Mutex<Option<Started>>, asked: (bool, bool)) -> Option<Result<Core, String>> {
    let (with, job) = slot.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let core = job.join().unwrap_or_else(|_| Err("the graphics card's start-up thread panicked".to_string()));
    (with == asked).then_some(core)
}

/// True while a warm-up started and nobody took or settled it.
pub fn pending() -> bool {
    STARTED.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Waits for a warm-up nobody took and drops what it made. Call it before
/// the program exits (a thread killed inside the driver could leave it locked)
/// and before Vulkan makes a device (`card_switch.rs`).
pub fn settle() {
    let job = STARTED.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((_, job)) = job {
        let _ = job.join();
    }
}

/// `LUMEL_GPU_DEBUG`: the debug layer, where installed.
pub(super) fn debug_asked() -> bool {
    std::env::var_os("LUMEL_GPU_DEBUG").is_some()
}

thread_local! {
    /// While [`sharing_device`] runs on this thread: the device the last
    /// renderer made (asked for `software`), if any.
    static KEPT: std::cell::RefCell<Option<Option<(bool, Device)>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with the renderers it makes on this thread on one device:
/// opening one takes the driver about 150 ms, and `lumel batch` makes one
/// per command. The device is let go before this returns.
pub fn sharing_device<T>(f: impl FnOnce() -> T) -> T {
    struct LetGo;
    impl Drop for LetGo {
        fn drop(&mut self) {
            KEPT.set(None);
        }
    }
    KEPT.set(Some(None));
    let _let_go = LetGo;
    f()
}

/// A renderer's core: the warm-up's if it was started with these options;
/// inside [`sharing_device`], on the last renderer's device while it works
/// (not with the debug layer: its messages are per device); otherwise all new.
pub(super) fn core(software: bool) -> Result<Core, String> {
    let debug = debug_asked();
    if let Some(core) = take(software, debug) {
        return core;
    }
    if debug || KEPT.with_borrow(Option::is_none) {
        return Core::new(software, debug);
    }
    let kept = KEPT.with_borrow(|k| {
        k.iter().flatten().find(|(s, d)| *s == software && d.removed_reason() == 0).map(|(_, d)| d.clone())
    });
    if let Some(device) = kept {
        return Core::on(device);
    }
    let core = Core::new(software, debug)?;
    KEPT.set(Some(Some((software, core.device.clone()))));
    Ok(core)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pass_is_listed_once_in_order() {
        for (i, p) in Pso::ALL.into_iter().enumerate() {
            assert_eq!(p as usize, i, "{p:?}");
        }
        for (i, p) in ui::Pass::ALL.into_iter().enumerate() {
            assert_eq!(p as usize, i, "{p:?}");
        }
        let mut computes = COMPUTES.to_vec();
        computes.sort_unstable();
        computes.dedup();
        assert_eq!(computes.len(), COMPUTES.len(), "no compute shader twice");
    }

    #[test]
    fn a_warm_up_with_other_options_is_not_used() {
        // A warm-up started for (software, debug), its thread's answer marked so it can be told apart.
        let started =
            |with: (bool, bool)| Mutex::new(Some((with, std::thread::spawn(move || Err(format!("{with:?}"))))));
        let card = (false, false);
        for other in [(true, false), (false, true), (true, true)] {
            let slot = started(other);
            assert!(take_from(&slot, card).is_none(), "{other:?} is not the card's");
            assert!(slot.lock().unwrap().is_none(), "nothing is left in flight");
        }
        let slot = started(card);
        assert!(matches!(take_from(&slot, card), Some(Err(e)) if e == "(false, false)"), "the same options: used");
        assert!(take_from(&slot, card).is_none(), "and taken once");
    }
}
