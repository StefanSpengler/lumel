//! What a click on the Scene tree does (`scene_rows.rs` says what its rows
//! are): an object row selects (Ctrl toggles, Shift adds the run), a part row
//! selects its object and puts the keys in that line's field in Properties, a
//! setting row (Environment, a track...) shows its lines in Properties, and a
//! chevron folds a group or an object. The + in the panel's head adds an
//! object in front of the view as one undo step.

use super::Studio;

/// How far in front of the view a new object goes, in metres.
const AHEAD: f32 = 4.0;

impl Studio {
    /// A click on tree row `k`.
    pub(super) fn pick_row(&mut self, k: usize, ctrl: bool, shift: bool) {
        let Some(row) = self.tree.get(k).cloned() else { return };
        let (kind, _) = row.key.split_once(' ').unwrap_or((&row.key, ""));
        match kind {
            "object" => {
                self.setting = None;
                self.select(&row.name, ctrl, shift);
            }
            "part" => {
                self.setting = None;
                if self.selected != [row.name.clone()] {
                    self.selected = vec![row.name.clone()];
                }
                let line: Option<usize> = row.key.rsplit(' ').next().and_then(|n| n.parse().ok());
                self.focus_part(&row.name, line);
            }
            "scene" | "objects" => self.fold_row(k),
            _ => {
                self.selected.clear();
                self.setting = Some(row.key.clone());
            }
        }
    }

    /// A click on row `k`'s chevron: groups fold and open; an object folds, or opens (selected).
    pub(super) fn fold_row(&mut self, k: usize) {
        let Some(row) = self.tree.get(k).cloned() else { return };
        let key = match row.key.split_once(' ') {
            Some(("object", name)) => name.to_string(),
            _ => format!("{}{}", super::scene_rows::GROUP, row.key),
        };
        match self.folded.iter().position(|f| *f == key) {
            Some(i) => _ = self.folded.remove(i),
            None if row.fold == "closed" && row.key.starts_with("object ") => {
                self.setting = None;
                self.selected = vec![row.name.clone()];
            }
            None => self.folded.push(key),
        }
    }

    /// Selects object `name`: alone, toggled in (ctrl), or the run of objects from the last pick (shift).
    pub fn select(&mut self, name: &str, ctrl: bool, shift: bool) {
        let objects: Vec<&str> =
            self.tree.iter().filter(|r| r.key.starts_with("object ")).map(|r| r.name.as_str()).collect();
        let last = self.selected.last().and_then(|l| objects.iter().position(|r| r == l));
        let here = objects.iter().position(|r| *r == name);
        match (ctrl, shift, last, here) {
            (_, true, Some(a), Some(b)) => {
                let had: std::collections::HashSet<String> = self.selected.iter().cloned().collect();
                let run = objects[a.min(b)..=a.max(b)].iter().filter(|r| !had.contains(**r));
                let names: Vec<String> = run.map(|r| r.to_string()).collect();
                self.selected.extend(names);
            }
            (true, _, _, _) => match self.selected.iter().position(|s| s == name) {
                Some(i) => _ = self.selected.remove(i),
                None => self.selected.push(name.to_string()),
            },
            _ => self.selected = vec![name.to_string()],
        }
    }

    /// The keys go to the field in Properties of object `name`'s line number `line`.
    fn focus_part(&mut self, name: &str, line: Option<usize>) {
        let Some(o) = self.doc.file.objects.iter().find(|o| o.name == name) else { return };
        let Some(keyword) = line.and_then(|k| o.properties.get(k)).map(|p| p.value.keyword().to_string()) else {
            return;
        };
        // Properties lists this object once the step publishes it: work its rows out now.
        self.publish_values();
        let Some(k) = self.props.iter().position(|r| r.keyword == keyword) else { return };
        let field = format!("pane_properties/plist/prow@{}/fields/f1/v1", k + 1);
        if let Some(f) = self.ui.find(&field) {
            self.state.focus_on(&self.ui, f);
        }
    }

    /// Adds `object N` (a 1 m box) on the ground in front of the view, selected, as one undo step.
    pub(super) fn add_object(&mut self) {
        let c = &self.camera;
        let ahead = c.position + c.forward() * AHEAD;
        let name = self.free_name("object", true);
        self.place(&name, "shape box", [ahead.x, 0.5, ahead.z]);
    }

    /// `base`, or `base 2`, `base 3`... (`numbered`: `base 1` first), whichever no object has.
    pub(super) fn free_name(&self, base: &str, numbered: bool) -> String {
        let taken = |n: &str| self.doc.file.objects.iter().any(|o| o.name == n);
        if !numbered && !taken(base) {
            return base.to_string();
        }
        let from = if numbered { 1 } else { 2 };
        (from..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or_default()
    }

    /// Adds object `name` with line `shape` at `at`, selected, as one undo step.
    pub(super) fn place(&mut self, name: &str, shape: &str, at: [f32; 3]) {
        if self.playing.is_some() {
            return;
        }
        let num = |v: f32| {
            let t = format!("{:.2}", v + 0.0);
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let lines = [shape.to_string(), format!("at {} {} {}", num(at[0]), num(at[1]), num(at[2]))];
        let name = name.to_string();
        match self.doc.add_object(&name, &lines) {
            Ok(()) => {
                self.rebuild();
                self.setting = None;
                self.selected = vec![name];
            }
            Err(e) => self.say("error", e),
        }
    }
}
