//! `view on`: a panel the game's picture draws into. The frame's panes (the
//! live camera and every shown one, each in its viewport) are fitted into
//! the panel's box instead of the whole picture, so a game's split screens
//! and picture-in-picture keep working inside it. The camera's picture
//! takes the box's shape: a narrower box shows less at the sides (the lens
//! keeps its vertical angle), it is never stretched.
//!
//! Uses: a menu with the game running behind a frame, a level select with a
//! live preview, an editor around its scene. The panel itself should have
//! no fill (it is drawn over the picture like any panel), and the window
//! pixels outside every pane are the UI's to cover.

use super::build::Ui;
use super::layout::Laid;
use crate::camera::Viewport;
use crate::render::Pane;

/// The box of the first shown `view on` panel, in picture pixels (x0, y0, x1, y1).
pub fn view_box(ui: &Ui, laid: &[Laid]) -> Option<[i32; 4]> {
    (0..ui.nodes.len())
        .find(|&i| {
            let view = laid[i].node.as_ref().map_or(ui.nodes[i].view, |n| n.view);
            view && laid[i].visible && laid[i].rect[2] > laid[i].rect[0] && laid[i].rect[3] > laid[i].rect[1]
        })
        .map(|i| laid[i].rect)
}

/// `panes` (viewports as fractions of the whole picture) fitted into `rect`
/// on a `size` picture. Without a box they are as given.
pub fn fit(panes: &[Pane], rect: Option<[i32; 4]>, size: (usize, usize)) -> Vec<Pane> {
    let Some([x0, y0, x1, y1]) = rect else { return panes.to_vec() };
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let (bx, by) = (x0.max(0) as f32 / w, y0.max(0) as f32 / h);
    let (bw, bh) =
        ((x1.min(size.0 as i32) - x0.max(0)).max(0) as f32 / w, (y1.min(size.1 as i32) - y0.max(0)).max(0) as f32 / h);
    panes
        .iter()
        .map(|p| {
            let v = p.viewport;
            let viewport = Viewport { x: bx + v.x * bw, y: by + v.y * bh, width: v.width * bw, height: v.height * bh };
            Pane { viewport, ..*p }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    #[test]
    fn panes_fit_into_the_box() {
        let camera = Camera::new(crate::math::Vec3::new(0.0, 1.0, 5.0));
        let map = Pane { viewport: Viewport { x: 0.75, y: 0.0, width: 0.25, height: 0.25 }, ..Pane::full(camera) };
        let out = fit(&[Pane::full(camera), map], Some([480, 100, 1440, 640]), (1920, 1080));
        assert_eq!(out[0].viewport.pixels(1920, 1080), Some([480, 100, 960, 540]));
        assert_eq!(out[1].viewport.pixels(1920, 1080), Some([1200, 100, 240, 135]));
        assert_eq!(fit(&[Pane::full(camera)], None, (1920, 1080))[0], Pane::full(camera));
    }

    #[test]
    fn the_first_shown_view_panel_gives_the_box() {
        let text = "lumel ui 1\nscreen s\n  shown\n  scale fixed\n  anchor top-left\n  width 400\n  height 300\n  \
                    padding 10\n  panel s/hidden\n    hidden on\n    view on\n    height 50\n  panel s/v\n    view on\n    grow 1\n";
        let (file, problems) = crate::ui::parse(text);
        assert!(problems.is_empty(), "{problems:?}");
        let ui = Ui::build(&[("a.ui".into(), file)]);
        let state = crate::ui::UiState::start(&ui);
        let laid = crate::ui::layout(&ui, &state, (800, 600), &crate::ui::Values::default());
        assert_eq!(view_box(&ui, &laid), Some([10, 10, 390, 290]));
    }
}
