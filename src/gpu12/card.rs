//! What the headless commands (`shot`, `bench`, `play`, the studio's) need from a graphics card
//! renderer, so the same code drives Direct3D 11 ([`GpuRenderer`]) and
//! Direct3D 12 ([`D3d12Renderer`]). A thin list of the calls both already
//! have, not a layer over them.

use super::D3d12Renderer;
use crate::gpu::GpuRenderer;
use crate::render::{FrameStats, Pane, PassTimes, RenderSettings};
use crate::scene::Scene;
use crate::text::{Glyphs, TextDraw};
use crate::ui::Frame;

pub trait Card {
    fn settings(&self) -> &RenderSettings;
    fn set_settings(&mut self, settings: RenderSettings);
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn adapter(&self) -> &str;
    fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String>;
    fn resize(&mut self, width: usize, height: usize) -> Result<(), String>;
    fn draw_ui(&mut self, frame: &Frame, glyphs: &mut Glyphs) -> Result<(), String>;
    fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) -> Result<(), String>;
    fn finish(&mut self) -> Result<Option<PassTimes>, String>;
    fn take_average_times(&mut self) -> Option<PassTimes>;
    fn frames_drawn(&self) -> u64;
    fn wait_for_frame(&mut self, frame: u64) -> Result<(), String>;
    fn take_frame_times(&mut self) -> Vec<(u64, f32)>;
    fn pixels(&mut self) -> Result<Vec<u32>, String>;
    fn debug_messages(&self) -> Vec<String>;
    /// False on Direct3D 11, which draws no depth of field (it is being retired).
    fn draws_depth_of_field(&self) -> bool;
    /// False on Vulkan, which draws no fog yet.
    fn draws_fog(&self) -> bool {
        true
    }
    /// False on Vulkan, which draws no bounce light yet.
    fn draws_bounce(&self) -> bool {
        true
    }
    /// False on Direct3D 11, which draws area lights as the points or spots they are without a size.
    fn draws_area_lights(&self) -> bool {
        true
    }
    /// The graphics API's name, for warnings about what it leaves out.
    fn api_name(&self) -> &'static str {
        "Direct3D 11"
    }
}

/// The warning for `panes` that ask for depth of field `card` doesn't draw;
/// callers say it once.
pub fn depth_of_field_warning(card: &(impl Card + ?Sized), panes: &[Pane]) -> Option<String> {
    (!card.draws_depth_of_field() && panes.iter().any(|p| p.camera.film.dof.on)).then(|| {
        format!("warning: {} draws no depth of field; the picture is sharp (--d3d12 or --cpu draw it)", card.api_name())
    })
}

/// The warning for a `scene` with fog `card` doesn't draw; callers say it once.
pub fn fog_warning(card: &(impl Card + ?Sized), scene: &crate::scene::Scene) -> Option<String> {
    (!card.draws_fog() && (scene.env.fog_density > 0.0 || scene.env.fog.light > 0.0))
        .then(|| format!("warning: {} draws no fog; the picture is clear", card.api_name()))
}

/// The warning for a `scene` with bounce light `card` doesn't draw; callers say it once.
pub fn bounce_warning(card: &(impl Card + ?Sized), scene: &crate::scene::Scene) -> Option<String> {
    (!card.draws_bounce() && scene.env.bounce.on)
        .then(|| format!("warning: {} draws no bounce light; the shade gets only the sky's light", card.api_name()))
}

/// The warning for a `scene` with lights that have a size, if `card` draws them as points;
/// callers say it once.
pub fn area_light_warning(card: &(impl Card + ?Sized), scene: &crate::scene::Scene) -> Option<String> {
    let sized = scene.lights.iter().any(|l| crate::render::area::Area::of(l, crate::math::Vec3::UP).is_some());
    (!card.draws_area_lights() && sized).then(|| format!("warning: {} draws area lights as points", card.api_name()))
}

macro_rules! card {
    ($t:ty, $dof:expr) => {
        impl Card for $t {
            fn draws_depth_of_field(&self) -> bool {
                $dof
            }
            fn draws_area_lights(&self) -> bool {
                $dof // the one card that draws no depth of field is the one that draws no area lights
            }
            fn settings(&self) -> &RenderSettings {
                &self.settings
            }
            fn set_settings(&mut self, settings: RenderSettings) {
                self.settings = settings;
            }
            fn width(&self) -> usize {
                <$t>::width(self)
            }
            fn height(&self) -> usize {
                <$t>::height(self)
            }
            fn adapter(&self) -> &str {
                <$t>::adapter(self)
            }
            fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String> {
                <$t>::render_panes(self, scene, panes, time)
            }
            fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
                <$t>::resize(self, width, height)
            }
            fn draw_ui(&mut self, frame: &Frame, glyphs: &mut Glyphs) -> Result<(), String> {
                <$t>::draw_ui(self, frame, glyphs)
            }
            fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) -> Result<(), String> {
                <$t>::draw_text(self, glyphs, items)
            }
            fn finish(&mut self) -> Result<Option<PassTimes>, String> {
                <$t>::finish(self)
            }
            fn take_average_times(&mut self) -> Option<PassTimes> {
                <$t>::take_average_times(self)
            }
            fn frames_drawn(&self) -> u64 {
                <$t>::frames_drawn(self)
            }
            fn wait_for_frame(&mut self, frame: u64) -> Result<(), String> {
                <$t>::wait_for_frame(self, frame)
            }
            fn take_frame_times(&mut self) -> Vec<(u64, f32)> {
                <$t>::take_frame_times(self)
            }
            fn pixels(&mut self) -> Result<Vec<u32>, String> {
                <$t>::pixels(self)
            }
            fn debug_messages(&self) -> Vec<String> {
                <$t>::debug_messages(self)
            }
        }
    };
}

card!(GpuRenderer, false);
card!(D3d12Renderer, true);

/// A renderer whose frames stay on the card: Direct3D 12 with `d3d12`, else 11 (`software`: on WARP).
pub fn headless(
    d3d12: bool,
    (width, height): (usize, usize),
    settings: RenderSettings,
    software: bool,
) -> Result<Box<dyn Card>, String> {
    Ok(match d3d12 {
        true => Box::new(D3d12Renderer::headless(width, height, settings, software)?),
        false => {
            let options = crate::gpu::GpuOptions { software, debug: false };
            Box::new(GpuRenderer::headless(width, height, settings, options)?)
        }
    })
}

/// What the window needs besides [`Card`]: the swap chain's pacing and
/// presenting, resizing, and what the title says.
pub trait WindowCard: Card {
    fn wait_for_window(&self);
    fn present(&mut self, vsync: bool) -> Result<bool, String>;
    fn present_count(&self) -> Option<u32>;
    fn last_shown(&self) -> Option<(u32, i64)>;
    fn times(&self) -> Option<PassTimes>;
    /// Shows a picture drawn on the processor (`--cpu`).
    fn show_pixels(&mut self, pixels: &[u32], width: usize, height: usize) -> Result<(), String>;
    /// False where UI isn't drawn yet (the window then draws the world alone): Vulkan.
    fn draws_ui(&self) -> bool {
        true
    }
    /// The renderer as the title names it.
    fn label(&self) -> String;
    /// Draws into window `hwnd` from now on (`card_switch`).
    ///
    /// # Safety
    /// `hwnd` must stay open until [`WindowCard::release_window`] or the renderer drops.
    unsafe fn attach_window(&mut self, hwnd: *mut std::ffi::c_void) -> Result<(), String>;
    /// Lets go of the window's swap chain at once, the card done with it.
    fn release_window(&mut self) -> Result<(), String>;
}

macro_rules! window_card {
    ($t:ty) => {
        fn wait_for_window(&self) {
            <$t>::wait_for_window(self)
        }
        fn present(&mut self, vsync: bool) -> Result<bool, String> {
            <$t>::present(self, vsync)
        }
        fn present_count(&self) -> Option<u32> {
            <$t>::present_count(self)
        }
        fn last_shown(&self) -> Option<(u32, i64)> {
            <$t>::last_shown(self)
        }
        fn times(&self) -> Option<PassTimes> {
            <$t>::times(self)
        }
        unsafe fn attach_window(&mut self, hwnd: *mut std::ffi::c_void) -> Result<(), String> {
            unsafe { <$t>::attach_window(self, hwnd) }
        }
        fn release_window(&mut self) -> Result<(), String> {
            <$t>::release_window(self)
        }
    };
}

impl WindowCard for GpuRenderer {
    window_card!(GpuRenderer);
    fn show_pixels(&mut self, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
        GpuRenderer::show_pixels(self, pixels, width, height)
    }
    fn label(&self) -> String {
        format!("GPU {}", self.adapter())
    }
}

impl WindowCard for D3d12Renderer {
    window_card!(D3d12Renderer);
    fn show_pixels(&mut self, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
        D3d12Renderer::show_pixels(self, pixels, width, height)
    }
    fn label(&self) -> String {
        let rays = if self.traced { ", ray shadows" } else { "" };
        format!("GPU {} | D3D12{rays}", self.adapter())
    }
}
