//! Where things are on the studio's screen for a run file (`run.rs`): a UI element's
//! middle, the Scene tree's row showing a name; and the pictures its `shot` lines save.

use super::Studio;

/// The separate play window's size (as the window opens it).
pub const GAME_WINDOW: (usize, usize) = (1280, 720);

/// How a run draws its shots.
pub enum Painter<'a> {
    Cpu(lumel::render::RenderSettings),
    #[cfg(windows)]
    Gpu(&'a mut dyn lumel::gpu12::Card),
    #[cfg(not(windows))]
    None(std::marker::PhantomData<&'a ()>),
}

/// The path of the Scene tree's row on screen that shows `label` (an object's name, `Environment`...).
pub(super) fn tree_row(s: &Studio, label: &str) -> Option<String> {
    let k = s.tree.iter().position(|r| r.label == label)?;
    let on_screen = k.checked_sub(s.tree_first)? + 1;
    let path = format!("pane_scene/list/row@{on_screen}");
    // Only a row inside the list's box can be clicked (one scrolled below it can't).
    let laid = s.laid();
    let (row, list) = (laid[s.ui.find(&path)?].rect, laid[s.ui.find("pane_scene/list")?].rect);
    let y = (row[1] + row[3]) / 2;
    (list[1] <= y && y < list[3]).then_some(path)
}

/// The middle of UI element `path` now, in picture pixels.
pub fn middle(s: &Studio, path: &str) -> Option<[i16; 2]> {
    let i = s.ui.find(path)?;
    let laid = s.laid();
    let [x0, y0, x1, y1] = laid[i].rect;
    laid[i].visible.then_some([((x0 + x1) / 2) as i16, ((y0 + y1) / 2) as i16])
}

/// Saves the studio's picture, or (`game`) the separate play window's at its opening size.
pub(super) fn shoot(s: &Studio, painter: &mut Painter, file: &str, game: bool) -> Result<(), String> {
    if game && !s.separate() {
        return Err("shot-game: the game is not playing in a separate window".into());
    }
    let mut glyphs = lumel::text::Glyphs::default();
    let (w, h) = if game { GAME_WINDOW } else { s.size };
    match painter {
        Painter::Cpu(settings) => {
            let mut r = lumel::render::Renderer::with_settings(w, h, *settings);
            match game {
                true => _ = s.draw_game_cpu(&mut r),
                false => _ = s.draw_cpu(&mut r, &mut glyphs),
            }
            lumel::png::save(file, w, h, r.pixels())
        }
        #[cfg(windows)]
        Painter::Gpu(gpu) => {
            gpu.resize(w, h)?;
            match game {
                true => _ = s.draw_game_gpu(&mut **gpu)?,
                false => _ = s.draw_gpu(&mut **gpu, &mut glyphs)?,
            }
            gpu.finish()?;
            lumel::png::save(file, w, h, &gpu.pixels()?)
        }
        #[cfg(not(windows))]
        Painter::None(_) => Err("no renderer".into()),
    }
}
