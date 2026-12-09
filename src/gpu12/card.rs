//! What the headless commands (`shot`, `bench`) need from a graphics card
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
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn adapter(&self) -> &str;
    fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String>;
    fn draw_ui(&mut self, frame: &Frame, glyphs: &mut Glyphs) -> Result<(), String>;
    fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) -> Result<(), String>;
    fn finish(&mut self) -> Result<Option<PassTimes>, String>;
    fn take_average_times(&mut self) -> Option<PassTimes>;
    fn frames_drawn(&self) -> u64;
    fn wait_for_frame(&mut self, frame: u64) -> Result<(), String>;
    fn take_frame_times(&mut self) -> Vec<(u64, f32)>;
    fn pixels(&mut self) -> Result<Vec<u32>, String>;
    fn debug_messages(&self) -> Vec<String>;
}

macro_rules! card {
    ($t:ty) => {
        impl Card for $t {
            fn settings(&self) -> &RenderSettings {
                &self.settings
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

card!(GpuRenderer);
card!(D3d12Renderer);
