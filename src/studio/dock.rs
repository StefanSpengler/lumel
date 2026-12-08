//! Where the studio's panels sit: three places around the view (left,
//! right, and bottom under the view), each holding its panels as tabs with
//! one shown. A panel is a `.ui` screen named `pane_NAME` (Scene, Files,
//! Properties, Output...); a new screen of that name is a new panel,
//! placed on the right until it is moved (so a future Agents panel needs
//! nothing here). The layout is the person's own: kept in their settings
//! (`prefs.rs`), never in a scene.
//!
//! Dragging a panel's tab by more than a few pixels picks it up; where the
//! mouse is decides where it lands: over a place's panels, it joins them as
//! a tab; over the view's left, right or bottom quarter, it docks there.
//! A plain outline shows where it will land; letting go moves it.

/// The three places, in the order the settings and values name them.
pub const PLACES: [&str; 3] = ["left", "right", "bottom"];

/// The panels as the studio first shows them (and after Reset layout).
pub const DEFAULT: [&[&str]; 3] = [&["scene"], &["properties"], &["files", "output"]];

/// Which panels each place holds, in tab order, and which tab each shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    pub places: [Vec<String>; 3],
    pub shown: [usize; 3],
}

impl Default for Dock {
    fn default() -> Dock {
        Dock { places: DEFAULT.map(|p| p.iter().map(|s| s.to_string()).collect()), shown: [0; 3] }
    }
}

impl Dock {
    /// The place holding `panel` and its tab there.
    pub fn find(&self, panel: &str) -> Option<(usize, usize)> {
        self.places.iter().enumerate().find_map(|(p, tabs)| Some((p, tabs.iter().position(|t| t == panel)?)))
    }

    /// The panel place `p` shows, if it holds any.
    pub fn shown_in(&self, p: usize) -> Option<&str> {
        let tabs = &self.places[p];
        tabs.get(self.shown[p].min(tabs.len().saturating_sub(1))).map(String::as_str)
    }

    /// Shows tab `k` of place `p`.
    pub fn show(&mut self, p: usize, k: usize) {
        if k < self.places[p].len() {
            self.shown[p] = k;
        }
    }

    /// Moves `panel` to the end of place `to`'s tabs and shows it there.
    pub fn put(&mut self, panel: &str, to: usize) {
        let Some((from, k)) = self.find(panel) else { return };
        self.places[from].remove(k);
        // The tab shown there stays shown (one to the left if it was after this one).
        if self.shown[from] > k || self.shown[from] >= self.places[from].len() {
            self.shown[from] = self.shown[from].saturating_sub(1);
        }
        self.places[to].push(panel.to_string());
        self.shown[to] = self.places[to].len() - 1;
    }

    /// The layout with exactly `panels` in it, each once: unknown names are dropped, a
    /// panel it lacks goes where the default layout puts it (else on the right).
    pub fn fitted(mut self, panels: &[String]) -> Dock {
        let mut seen = Vec::new();
        for tabs in &mut self.places {
            tabs.retain(|t| {
                panels.contains(t) && !seen.contains(t) && {
                    seen.push(t.clone());
                    true
                }
            });
        }
        for panel in panels {
            if self.find(panel).is_none() {
                let home = DEFAULT.iter().position(|d| d.contains(&panel.as_str())).unwrap_or(1);
                self.places[home].push(panel.clone());
            }
        }
        for p in 0..3 {
            self.shown[p] = self.shown[p].min(self.places[p].len().saturating_sub(1));
        }
        self
    }

    /// The settings' lines: `dock bottom files output` and `dock-shown left 0`.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (p, place) in PLACES.iter().enumerate() {
            out += &format!("dock {place} {}\n", self.places[p].join(" "));
            out += &format!("dock-shown {place} {}\n", self.shown[p]);
        }
        out
    }

    /// Reads one settings line into the layout; `false` if it isn't a dock line.
    pub fn read_line(&mut self, key: &str, rest: &str) -> bool {
        let mut words = rest.split_whitespace();
        let Some(p) = words.next().and_then(|w| PLACES.iter().position(|x| *x == w)) else { return false };
        match key {
            "dock" => self.places[p] = words.map(str::to_string).collect(),
            "dock-shown" => self.shown[p] = words.next().and_then(|w| w.parse().ok()).unwrap_or(0),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panels(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn panels_move_between_places_as_tabs() {
        let mut d = Dock::default();
        assert_eq!((d.shown_in(0), d.shown_in(2)), (Some("scene"), Some("files")));
        d.put("output", 0);
        assert_eq!((d.places[0].len(), d.shown_in(0), d.shown_in(2)), (2, Some("output"), Some("files")));
        d.show(0, 0);
        assert_eq!(d.shown_in(0), Some("scene"));
        d.put("output", 1);
        assert_eq!((d.shown_in(0), d.shown_in(1)), (Some("scene"), Some("output")), "the shown tab stays shown");
        d.put("scene", 2);
        assert_eq!((d.shown_in(0), d.shown_in(2)), (None, Some("scene")), "an empty place shows nothing");
        d.show(2, 9);
        assert_eq!(d.shown_in(2), Some("scene"), "no such tab: nothing changes");
    }

    #[test]
    fn layouts_read_back_and_odd_ones_are_mended() {
        let mut d = Dock::default();
        d.put("properties", 2);
        let mut back = Dock { places: Default::default(), shown: [0; 3] };
        for line in d.text().lines() {
            let (k, r) = line.split_once(' ').unwrap();
            assert!(back.read_line(k, r));
        }
        assert_eq!(back, d);
        // Unknown and repeated panels go, missing ones come back, a new one (agents) lands right.
        let odd = Dock { places: [panels(&["moon", "output", "output"]), vec![], vec![]], shown: [7, 0, 0] };
        let fitted = odd.fitted(&panels(&["scene", "properties", "output", "files", "agents"]));
        assert_eq!(fitted.places[0], panels(&["output", "scene"]));
        assert_eq!(fitted.places[1], panels(&["properties", "agents"]));
        assert_eq!(fitted.places[2], panels(&["files"]));
        assert_eq!(fitted.shown[0], 1);
        assert!(!back.read_line("dock", "middle scene"), "no such place");
        // A panel named in two places (a hand-edited file) shows in the first only.
        let twice = Dock { places: [panels(&["properties"]), panels(&["properties"]), vec![]], shown: [0; 3] };
        let fitted = twice.fitted(&panels(&["properties", "output"]));
        assert_eq!(fitted.places, [panels(&["properties"]), vec![], panels(&["output"])]);
    }
}
