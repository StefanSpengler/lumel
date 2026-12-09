//! The docked panels on screen (`dock.rs` says where each one sits): each
//! panel is a `.ui` screen of its own placed over its place's box, its tab
//! strip filled, and tabs clicked or dragged to another place.
//!
//! Values for the `.ui`: per place `left_on`, `right_on`, `bottom_on` (1:
//! it holds a panel, so its box takes room); per panel NAME: `NAME_on`
//! (shown), `NAME_x` `NAME_y` `NAME_w` `NAME_h` (its box, UI pixels),
//! `NAME_tabs` (the titles of the panels sharing its place) and `NAME_me`
//! (its own tab's number); while a tab is dragged, `drop_on` and the
//! outline's box `drop_x` `drop_y` `drop_w` `drop_h`.

use super::dock::{Dock, PLACES};
use super::Studio;
use lumel::ui::Laid;
use std::rc::Rc;

/// A layout and the states, values and size it was laid out with.
pub(super) type LaidWith = (lumel::ui::UiState, lumel::ui::Values, (usize, usize), Rc<Vec<Laid>>);

/// Pixels a tab must be dragged before the panel is picked up.
const PICK_UP: f32 = 6.0;
/// The share of the view near an edge that docks there.
const EDGE: f32 = 0.25;

/// The `.ui` boxes the places' panels sit over.
const BOXES: [&str; 3] = ["studio/main/left", "studio/main/right", "studio/main/centre/bottom"];
const VIEW: &str = "studio/main/centre/view";
/// A panel's head (its tab strip) in UI pixels: all a folded panel under the view shows.
pub const HEAD: f32 = 48.0;

/// A panel being dragged by its tab, and where it would land now.
#[derive(Clone, Debug, PartialEq)]
pub struct TabDrag {
    pub panel: String,
    pub to: Option<usize>,
}

/// The panels the UI files hold: every screen named `pane_NAME`, by NAME.
pub fn panels(ui: &lumel::ui::Ui) -> Vec<String> {
    let names = ui.screens.iter().map(|&s| ui.nodes[s].path.as_str());
    names.filter_map(|n| n.strip_prefix("pane_")).map(str::to_string).collect()
}

/// A panel's title on its tab.
pub fn title(panel: &str) -> String {
    let mut t = panel.replace(['_', '-'], " ");
    if let Some(first) = t.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    t
}

impl Studio {
    /// The layout from the person's settings, fitted to the panels the UI files have.
    pub(super) fn fit_dock(&mut self) {
        let panels = panels(&self.ui);
        self.prefs.dock = std::mem::take(&mut self.prefs.dock).fitted(&panels);
    }

    /// "Reset layout": the panels where they first were.
    pub fn reset_layout(&mut self) {
        self.prefs.dock = Dock::default();
        self.fit_dock();
        self.say("info", "Layout reset".into());
    }

    /// A click on tab `arg` ("scene 2": the 2nd tab of the strip on the Scene panel).
    pub(super) fn click_tab(&mut self, arg: &str) {
        let Some((panel, k)) = arg.split_once(' ') else { return };
        let (Some((place, _)), Ok(k)) = (self.prefs.dock.find(panel), k.trim().parse::<usize>()) else { return };
        if k >= 1 {
            self.prefs.dock.show(place, k - 1);
        }
    }

    /// A tab dragged (`pane_NAME/head/tabs/tab@K`): once it moves a little the panel is picked
    /// up, and where the mouse is now decides where it would land.
    pub(super) fn drag_tab(&mut self, path: &str, dx: f32, dy: f32) -> bool {
        let Some(tab) = tab_of(path) else { return false };
        if self.tab_drag.is_none() && (dx * dx + dy * dy).sqrt() < PICK_UP {
            return true;
        }
        let Some(panel) = self.prefs.dock.find(&tab.0).and_then(|(p, _)| self.prefs.dock.places[p].get(tab.1)).cloned()
        else {
            return true;
        };
        let laid = self.laid();
        let to = self.drop_place(&laid);
        self.tab_drag = Some(TabDrag { panel, to });
        true
    }

    /// The tab let go: the panel moves where the outline showed.
    pub(super) fn drop_tab(&mut self) {
        if let Some(TabDrag { panel, to: Some(to) }) = self.tab_drag.take() {
            self.prefs.dock.put(&panel, to);
        }
    }

    /// The UI laid out now. A frame asks several times (panels, handles, view, drawing):
    /// the same states, values and size are laid out once.
    pub(super) fn laid(&self) -> Rc<Vec<Laid>> {
        let values = lumel::ui::Values::of(&self.store);
        let mut last = self.laid_last.borrow_mut();
        if let Some((state, was, size, laid)) = last.as_ref() {
            if *size == self.size && *was == values && *state == self.state {
                return laid.clone();
            }
        }
        let laid = Rc::new(lumel::ui::layout(&self.ui, &self.state, self.size, &values));
        *last = Some((self.state.clone(), values, self.size, laid.clone()));
        laid
    }

    /// The place under the mouse: a place's panel (to join its tabs), or the view's edge to dock at.
    fn drop_place(&self, laid: &[Laid]) -> Option<usize> {
        let [x, y] = self.state.pointer.map(|p| [p[0] as i32, p[1] as i32])?;
        let inside = |r: [i32; 4]| r[0] <= x && x < r[2] && r[1] <= y && y < r[3];
        for (p, path) in BOXES.iter().enumerate() {
            let shown = self.ui.find(path).filter(|&i| laid[i].visible);
            if shown.is_some_and(|i| inside(laid[i].rect)) {
                return Some(p);
            }
        }
        let view = laid[self.ui.find(VIEW)?].rect;
        if !inside(view) {
            return None;
        }
        let (fx, fy) = (
            (x - view[0]) as f32 / (view[2] - view[0]).max(1) as f32,
            (y - view[1]) as f32 / (view[3] - view[1]).max(1) as f32,
        );
        match () {
            _ if fx < EDGE => Some(0),
            _ if fx > 1.0 - EDGE => Some(1),
            _ if fy > 1.0 - EDGE => Some(2),
            _ => None,
        }
    }

    /// The box (picture pixels) a panel dropped on place `p` would fill.
    fn drop_box(&self, laid: &[Laid], p: usize) -> Option<[i32; 4]> {
        if let Some(i) = self.ui.find(BOXES[p]).filter(|&i| laid[i].visible) {
            return Some(laid[i].rect);
        }
        let v = laid[self.ui.find(VIEW)?].rect;
        let scale = self.state.dpi as f32 / 96.0;
        let (left, right) = self.side_widths();
        Some(match p {
            0 => [v[0], v[1], v[0] + (left * scale) as i32, v[3]],
            1 => [v[2] - (right * scale) as i32, v[1], v[2], v[3]],
            _ => [v[0], v[3] - (self.prefs.output_height * scale) as i32, v[2], v[3]],
        })
    }
}

/// The panel and tab (from 0) of a tab's path: `pane_scene/head/tabs/tab@2` is ("scene", 1).
fn tab_of(path: &str) -> Option<(String, usize)> {
    let (screen, rest) = path.split_once('/')?;
    let k = rest.strip_prefix("head/tabs/tab@")?.parse::<usize>().ok()?;
    Some((screen.strip_prefix("pane_")?.to_string(), k.checked_sub(1)?))
}

/// Hands the panels' places, tabs and the drop outline to the UI: which places hold a panel
/// first, then (laid out with those) each shown panel's box.
pub fn publish(s: &mut Studio) {
    let scale = s.state.dpi as f32 / 96.0;
    let takeover = s.playing.is_some() && s.prefs.play_in == super::prefs::PlayIn::Window;
    let dock = s.prefs.dock.clone();
    for (p, place) in PLACES.iter().enumerate() {
        s.set_pub(&format!("{place}_on"), if dock.places[p].is_empty() || takeover { "0" } else { "1" });
    }
    let laid = s.laid();
    for (p, _) in PLACES.iter().enumerate() {
        let rect = s.ui.find(BOXES[p]).map(|i| laid[i].rect.map(|v| (v as f32 / scale).round()));
        let titles: Vec<String> = dock.places[p].iter().map(|n| title(n)).collect();
        for (k, panel) in dock.places[p].iter().enumerate() {
            let shown = !takeover && dock.shown_in(p) == Some(panel.as_str());
            s.set_pub(&format!("{panel}_on"), if shown { "1" } else { "0" });
            s.set_list(&format!("{panel}_tabs"), titles.clone());
            s.set_pub(&format!("{panel}_me"), format!("{}", k + 1));
            s.set_pub(&format!("{panel}_place"), PLACES[p]);
            // Folded under the view: only its tab strip shows.
            let folded = p == 2 && s.prefs.bottom_folded;
            s.set_pub(&format!("{panel}_folded"), if folded { "1" } else { "0" });
            if let (true, Some([x0, y0, x1, y1])) = (shown, rect) {
                s.set_pub(&format!("{panel}_x"), format!("{x0}"));
                s.set_pub(&format!("{panel}_y"), format!("{y0}"));
                s.set_pub(&format!("{panel}_w"), format!("{}", (x1 - x0).max(0.0)));
                s.set_pub(&format!("{panel}_h"), format!("{}", (y1 - y0).max(0.0)));
            }
        }
    }
    let outline = s.tab_drag.as_ref().and_then(|d| d.to).and_then(|p| s.drop_box(&laid, p));
    s.set_pub("drop_on", if outline.is_some() { "1" } else { "0" });
    if let Some(r) = outline {
        let [x0, y0, x1, y1] = r.map(|v| (v as f32 / scale).round());
        s.set_pub("drop_x", format!("{x0}"));
        s.set_pub("drop_y", format!("{y0}"));
        s.set_pub("drop_w", format!("{}", x1 - x0));
        s.set_pub("drop_h", format!("{}", y1 - y0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_name_their_panel_and_titles_read_plainly() {
        assert_eq!(tab_of("pane_scene/head/tabs/tab@2"), Some(("scene".to_string(), 1)));
        assert_eq!(tab_of("pane_scene/list/row@2"), None);
        assert_eq!(tab_of("studio/head/tabs/tab@1"), None);
        assert_eq!((title("assets"), title("scene_settings")), ("Assets".to_string(), "Scene settings".to_string()));
    }

    #[test]
    fn a_new_panel_file_is_found_and_docks_on_the_right() {
        let text = "lumel ui 1\nscreen studio\n  shown\nscreen pane_scene\n  shown\nscreen pane_agents\n  shown\n";
        let (file, problems) = lumel::ui::parse(text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let ui = lumel::ui::Ui::build(&[("t.ui".to_string(), file)]);
        assert_eq!(panels(&ui), ["scene", "agents"]);
        let dock = Dock::default().fitted(&panels(&ui));
        assert_eq!(dock.find("agents").map(|(p, _)| PLACES[p]), Some("right"));
        assert_eq!(dock.find("scene").map(|(p, _)| PLACES[p]), Some("left"));
    }
}
