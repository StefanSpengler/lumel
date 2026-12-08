//! Menus and clicks away: a menu screen (`views`, `playmenu`) opens under
//! the button that opened it (`menu_x`, `menu_y`), and a click outside an
//! open menu closes it; a click off a text field leaves the field.

use super::input::Input;
use super::Studio;

/// Screens of the `.ui` that are menus: a click outside one closes it, and so does Escape.
pub const MENUS: [&str; 4] = ["views", "playmenu", "snapmenu", "kindmenu"];

impl Studio {
    /// A menu opened by this click sits under what was clicked: `menu_x`, `menu_y` (UI pixels).
    pub(super) fn menu_at(&mut self, input: &Input) {
        let values = lumel::ui::Values::of(&self.store);
        let laid = lumel::ui::layout(&self.ui, &self.state, self.size, &values);
        let Some([x, y]) = input.pointer.or(self.state.pointer).map(|p| [p[0] as i32, p[1] as i32]) else { return };
        let menus = self.open_menus();
        let inside = |i: usize| {
            let r = laid[i].rect;
            r[0] <= x && x < r[2] && r[1] <= y && y < r[3]
        };
        let shown = |i: usize| laid[i].visible && self.state.stack.contains(&self.ui.nodes[i].screen);
        if (0..laid.len()).any(|i| shown(i) && menus.contains(&self.ui.nodes[i].screen) && inside(i)) {
            return; // a click in an open menu: it stays where it is
        }
        // The smallest shown box under the mouse that does something when pressed.
        let acts = |i: usize| !self.ui.nodes[i].press.is_empty() || !self.ui.nodes[i].on.is_empty();
        let hit = (0..laid.len())
            .filter(|&i| shown(i) && acts(i) && inside(i))
            .map(|i| laid[i].rect)
            .min_by_key(|r| (r[2] - r[0]) * (r[3] - r[1]));
        if let Some(r) = hit {
            let scale = self.state.dpi as f32 / 96.0;
            self.set_pub("menu_x", format!("{}", (r[0] as f32 / scale).round()));
            self.set_pub("menu_y", format!("{}", (r[3] as f32 / scale + 4.0).round()));
        }
    }

    /// The menu screens shown now.
    pub(super) fn open_menus(&self) -> Vec<usize> {
        MENUS.iter().filter_map(|m| self.ui.screen(m)).filter(|s| self.state.stack.contains(s)).collect()
    }

    /// A click somewhere else closes the menus that were open and leaves the text field.
    pub(super) fn click_away(&mut self, menus_before: &[usize]) {
        let under = self.state.under;
        let in_screen = |s: usize| under.is_some_and(|u| self.ui.nodes[u].screen == s);
        let close: Vec<usize> = menus_before.iter().copied().filter(|&m| !in_screen(m)).collect();
        self.state.stack.retain(|s| !close.contains(s));
        let on_field = under.is_some_and(|u| self.ui.nodes[u].edit.is_some());
        if !on_field {
            self.state.focus.fill(None);
        }
    }
}
