//! Which graphics card renderer draws a window, and switching it while the
//! game runs, with no restart. The scene property `renderer` (`d3d12`,
//! `vulkan`; scene lines, `set scene`, scripts, binds) names it; the window
//! (`src/window.rs`) calls [`switch`] when it changes. The game world never
//! sees a switch: objects, scripts, physics, the player and the clock live
//! outside the renderer, and every mesh, image and table on the card is sent
//! again by the new renderer's first frame, as on any first frame.
//!
//! A switch, in order: the new renderer is made whole, offscreen (device,
//! pipelines, targets: the slow part) while the old one still owns the
//! window, so a renderer that can't start (no Direct3D 12, a missing feature,
//! [`Opener::fail`]) changes nothing. Then the old one waits for its card
//! and lets go of the window's swap chain at once (a window holds one
//! flip-model swap chain at a time), and the new one makes its own. If that
//! fails, the old one takes the window back.
//!
//! # How to add a renderer (as Vulkan was)
//!
//! A word in `control::options_value::RENDERERS`, a [`Kind`] in the same
//! place, its arm in [`Opener::headless`], and `WindowCard` for its renderer
//! (with `attach_window` and `release_window`).

use crate::control::options_value::RENDERERS;
use crate::gpu12::{D3d12Renderer, WindowCard};
use crate::render::RenderSettings;
use crate::sys::win32::{qpc_ms, qpc_now};
use std::ffi::c_void;

/// A renderer a window can draw with, in [`RENDERERS`] order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    D3d12,
    Vulkan,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::D3d12, Kind::Vulkan];

    /// The other renderer, the window's fallback when this one can't start.
    pub fn other(self) -> Kind {
        match self {
            Kind::D3d12 => Kind::Vulkan,
            Kind::Vulkan => Kind::D3d12,
        }
    }

    /// Its word in the `renderer` property.
    pub fn name(self) -> &'static str {
        RENDERERS[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }
}

/// Where a renderer may be made to fail on purpose ([`Opener::fail`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Making it (its device and everything that needs only the device).
    Open,
    /// Its swap chain on the window, after the old one let go.
    Window,
}

/// How every renderer of one window is opened: the command line's choices.
#[derive(Clone, Copy, Debug, Default)]
pub struct Opener {
    /// `--software`: WARP instead of the card.
    pub software: bool,
    /// `--ray-shadows`: Direct3D 12 and Vulkan trace the sun's shadow whatever the scene says.
    pub ray_shadows: bool,
    /// Opening this renderer fails at this stage, to try the fallback:
    /// `LUMEL_RENDERER_FAIL=d3d12` (or `d3d12-window`) in the window ([`Opener::fail_from_env`]).
    pub fail: Option<(Kind, Stage)>,
}

impl Opener {
    /// `LUMEL_RENDERER_FAIL`: a renderer's name fails it at [`Stage::Open`], `NAME-window` at [`Stage::Window`].
    pub fn fail_from_env() -> Option<(Kind, Stage)> {
        let v = std::env::var("LUMEL_RENDERER_FAIL").ok()?;
        match v.strip_suffix("-window") {
            Some(name) => Kind::from_name(name).map(|k| (k, Stage::Window)),
            None => Kind::from_name(&v).map(|k| (k, Stage::Open)),
        }
    }

    /// Fails when this renderer is made to fail at `stage` ([`Opener::fail`]).
    pub fn check(&self, kind: Kind, stage: Stage) -> Result<(), String> {
        match self.fail == Some((kind, stage)) {
            true => Err(format!("{} was made to fail (LUMEL_RENDERER_FAIL)", kind.name())),
            false => Ok(()),
        }
    }

    /// A renderer of `kind` drawing offscreen, `size` pixels.
    pub fn headless(
        &self,
        kind: Kind,
        (width, height): (usize, usize),
        settings: RenderSettings,
    ) -> Result<Box<dyn WindowCard>, String> {
        if kind == Kind::Vulkan {
            // The window starts a Direct3D 12 warm-up before the scene can say `renderer vulkan`:
            // it finishes and its device goes first, as a Direct3D 12 device made while Vulkan
            // makes one hangs NVIDIA's driver (`gpuvk/tests.rs`, `apart`).
            crate::gpu12::settle_warm_up();
        }
        self.check(kind, Stage::Open)?;
        let size = (width.max(1), height.max(1));
        Ok(match kind {
            Kind::D3d12 => {
                let mut gpu = D3d12Renderer::headless(size.0, size.1, settings, self.software)?;
                if self.ray_shadows {
                    gpu.set_ray_traced_shadows(true)?;
                }
                Box::new(gpu)
            }
            Kind::Vulkan => {
                let mut gpu = crate::gpuvk::VulkanRenderer::headless(size.0, size.1, settings)?;
                if self.ray_shadows {
                    gpu.set_ray_traced_shadows(true)?;
                }
                Box::new(gpu)
            }
        })
    }

    /// A renderer of `kind` drawing into window `hwnd`, which has no swap chain now.
    ///
    /// # Safety
    /// `hwnd` must stay open as long as the renderer.
    pub unsafe fn for_window(
        &self,
        kind: Kind,
        hwnd: *mut c_void,
        size: (usize, usize),
        settings: RenderSettings,
    ) -> Result<Box<dyn WindowCard>, String> {
        let mut card = self.headless(kind, size, settings)?;
        self.check(kind, Stage::Window)?;
        unsafe { card.attach_window(hwnd)? };
        Ok(card)
    }
}

/// How long a switch's two parts took, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    /// Making the new renderer, offscreen.
    pub open_ms: f64,
    /// The old one's card finishing and its swap chain gone, the new one's made, the old one dropped.
    pub hand_over_ms: f64,
}

/// Why a switch didn't happen.
#[derive(Clone, Debug, PartialEq)]
pub struct Failed {
    pub why: String,
    /// The old renderer couldn't take the window back either: nothing draws into it.
    pub window_lost: bool,
}

/// Switches `card`, drawing into window `hwnd`, to a new renderer of `kind`
/// at the same size and settings. On an error `card` is the old renderer,
/// still drawing into the window (unless [`Failed::window_lost`]).
///
/// # Safety
/// `hwnd` must stay open as long as `card`.
pub unsafe fn switch(
    card: &mut Box<dyn WindowCard>,
    hwnd: *mut c_void,
    kind: Kind,
    opener: &Opener,
) -> Result<Times, Failed> {
    let start = qpc_now();
    let kept = |why| Failed { why, window_lost: false };
    let mut new = opener.headless(kind, (card.width(), card.height()), *card.settings()).map_err(kept)?;
    let opened = qpc_now();
    card.release_window().map_err(kept)?;
    let attached = opener.check(kind, Stage::Window).and_then(|()| unsafe { new.attach_window(hwnd) });
    if let Err(why) = attached {
        // Its device goes first: the old one takes the window back alone.
        drop(new);
        return Err(match unsafe { card.attach_window(hwnd) } {
            Ok(()) => kept(why),
            Err(e) => {
                Failed { why: format!("{why}; the old renderer couldn't take the window back: {e}"), window_lost: true }
            }
        });
    }
    drop(std::mem::replace(card, new));
    Ok(Times { open_ms: qpc_ms(start, opened), hand_over_ms: qpc_ms(opened, qpc_now()) })
}
