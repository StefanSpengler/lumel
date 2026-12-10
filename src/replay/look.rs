//! Looking at the frame a replay reached: its picture (on the processor, or
//! the card with `--gpu`), the pixels a check hashes, and `inspect`'s line.

use super::Run;
use crate::cli::{Backend, Cli};
use crate::headless;
use lumel::render::{Pane, Renderer};
use lumel::ui::Frame;

/// The panes and the UI over them at `size`, as the window shows this frame.
fn view(run: &Run, size: (usize, usize)) -> (Vec<Pane>, Frame, lumel::ui::Values) {
    let (game, player, session) = (&run.game, &run.player, &run.session);
    let panes = game.panes(player, game.view(player), 1.0);
    let values = headless::ui_values(game, session, &panes, size);
    let panes = session.fit(panes, size, &values);
    (panes, session.frame(size, &values), values)
}

/// This frame drawn on the processor into `renderer` (its size), UI included.
pub fn pixels(run: &Run, renderer: &mut Renderer, glyphs: &mut lumel::text::Glyphs) -> Vec<u32> {
    let (panes, ui, _) = view(run, (renderer.width(), renderer.height()));
    let threads = renderer.settings.threads;
    renderer.settings = lumel::render::RenderSettings { threads, ..run.settings };
    renderer.render_panes(run.game.scene(), &panes, run.player.time());
    headless::draw_ui(renderer, &ui, glyphs);
    renderer.pixels().to_vec()
}

/// `--shot`: this frame at `--size`, on the processor or with `--gpu` the card.
pub fn shot(cli: &Cli, run: &Run, path: &str) -> Result<(), String> {
    let size = (cli.width, cli.height);
    let mut glyphs = lumel::text::Glyphs::default();
    let pixels = match cli.backend() {
        #[cfg(windows)]
        Backend::Gpu { software } => {
            let (panes, ui, _) = view(run, size);
            let mut card = lumel::gpu12::headless_card(cli.d3d12, size, run.settings, software)?;
            card.set_settings(run.settings);
            card.render_panes(run.game.scene(), &panes, run.player.time())?;
            card.draw_ui(&ui, &mut glyphs)?;
            card.pixels()?
        }
        _ => pixels(run, &mut Renderer::with_settings(size.0, size.1, run.settings), &mut glyphs),
    };
    lumel::png::save(path, size.0, size.1, &pixels)
}

/// `--inspect`: what `inspect` says of this frame, as one JSON object.
pub fn inspect(cli: &Cli, run: &Run) -> String {
    let size = (cli.width, cli.height);
    let (panes, _, values) = view(run, size);
    let (game, time) = (&run.game, run.player.time());
    let live = game.camera_report(&run.player).map(|r| headless::camera_json(&r, game.cameras()));
    let views = game.cameras().filter(|c| c.setup().views).map(|c| headless::views_json(c, size));
    let rules = game.has_rules().then(|| headless::rules_json(game, time));
    let tree = (!run.session.ui.is_empty()).then(|| crate::ui_run::tree_json(&run.session, size, &values));
    let mut renderer = Renderer::with_settings(size.0, size.1, run.settings);
    let pane = panes.first().copied().unwrap_or(Pane::full(game.view(&run.player)));
    let extra = (None, headless::bodies_json(game), headless::scene_props_json(game), None);
    headless::inspect_line(game.scene(), &mut renderer, &pane, time, cli.pixel, (live, views, rules, tree), extra)
}
