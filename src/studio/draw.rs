//! One studio frame: the scene drawn into the view panel's box (`view on`)
//! by any renderer (the processor, Direct3D 12 or Vulkan), then the studio's UI over the whole picture. The
//! window, `shot --edit`, run files and `bench --edit` all draw through here.

use super::{look, Studio};
#[cfg(windows)]
use lumel::gpu12::Card;
#[cfg(windows)]
use lumel::render::RenderSettings;
use lumel::render::{FrameStats, Pane, Renderer};
use lumel::text::Glyphs;

impl Studio {
    /// The cameras the view draws, fitted into its box: the view camera while editing (and while
    /// the game plays in a separate window), the game's while it plays here.
    pub fn panes(&self) -> Vec<Pane> {
        let panes = match &self.playing {
            Some(p) if !self.separate() => self.game.panes(&p.player, self.game.view(&p.player), 1.0),
            _ => vec![Pane::full(self.camera)],
        };
        lumel::ui::view::fit(&panes, look::view_rect(self), self.size)
    }

    /// The game's cameras over a whole `size` picture: the separate play window's (none while it doesn't play).
    pub fn game_panes(&self) -> Vec<Pane> {
        let Some(p) = &self.playing else { return Vec::new() };
        self.game.panes(&p.player, self.game.view(&p.player), 1.0)
    }

    /// Draws the separate play window's picture on the processor.
    pub fn draw_game_cpu(&self, renderer: &mut Renderer) -> FrameStats {
        renderer.settings.view = self.settings.view;
        renderer.render_panes(self.game.scene(), &self.game_panes(), self.time())
    }

    /// Draws the separate play window's picture on the graphics card.
    #[cfg(windows)]
    pub fn draw_game_gpu(&self, gpu: &mut (impl Card + ?Sized)) -> Result<FrameStats, String> {
        gpu.set_settings(RenderSettings { view: self.settings.view, ..*gpu.settings() });
        gpu.render_panes(self.game.scene(), &self.game_panes(), self.time())
    }

    /// The scene's time in the view: its start while editing.
    pub fn time(&self) -> f32 {
        self.playing.as_ref().map_or(0.0, |p| p.player.time())
    }

    /// What the UI draws now.
    pub fn ui_frame(&self) -> lumel::ui::Frame {
        let laid = self.laid();
        lumel::ui::frame(&self.ui, &self.state, &laid)
    }

    /// Draws the frame on the processor (the renderer must be the studio's size).
    pub fn draw_cpu(&self, renderer: &mut Renderer, glyphs: &mut Glyphs) -> FrameStats {
        renderer.settings.view = self.settings.view;
        let stats = renderer.render_panes(self.game.scene(), &self.panes(), self.time());
        crate::headless::draw_ui(renderer, &self.ui_frame(), glyphs);
        stats
    }

    /// Draws the frame on the graphics card.
    #[cfg(windows)]
    pub fn draw_gpu(&self, gpu: &mut (impl Card + ?Sized), glyphs: &mut Glyphs) -> Result<FrameStats, String> {
        gpu.set_settings(RenderSettings { view: self.settings.view, ..*gpu.settings() });
        let stats = gpu.render_panes(self.game.scene(), &self.panes(), self.time())?;
        gpu.draw_ui(&self.ui_frame(), glyphs)?;
        Ok(stats)
    }
}
