//! Using a file from the Files panel (`files_act.rs`): double-clicking a scene opens it
//! (unsaved edits warn first), and a tile dragged out of the panel follows the mouse, then
//! a model lands on the ground under it or a picture goes on the object under it.

use super::files::Kind;
use super::thumbs;
use super::Studio;
use std::path::Path;

/// Pixels a tile moves before it is dragged rather than clicked.
const PICK_UP: f32 = 6.0;
/// Steps after the unsaved-edits warning before a double-click opens anyway (so a burst of
/// clicks never throws the edits away), half a second.
const CONFIRM_AFTER: u64 = 30;
/// Where a dragged model lands when the mouse is above the horizon: this far ahead.
const AHEAD: f32 = 4.0;

impl Studio {
    /// Opens the scene `rel` (from the project folder) in place of this one: unsaved edits warn
    /// once first, and again after any newer edit.
    pub(super) fn open_scene(&mut self, rel: &str) {
        let path = self.files.project.root.join(rel).to_string_lossy().replace('\\', "/");
        let now = (path.clone(), self.doc.version());
        // Warned for this scene and these edits, and not in the same burst of clicks.
        let confirmed = matches!(&self.files.open_warned, Some((p, v, at)) if (p, *v) == (&now.0, now.1)
            && self.files.steps >= at + CONFIRM_AFTER);
        if self.doc.dirty() && !confirmed {
            if !matches!(&self.files.open_warned, Some((p, v, _)) if (p, *v) == (&now.0, now.1)) {
                self.files.open_warned = Some((now.0, now.1, self.files.steps));
            }
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let text = format!("Unsaved edits: Ctrl+S saves them; double-click {name} again to open it without them");
            // Said where the double-click was, and in the output.
            self.set_pub("files_notice", text.clone());
            self.say("warning", text);
            return;
        }
        let ui_file = self.files.ui_file.clone();
        // The view camera kept in the settings belongs to this scene, not the next.
        let prefs = super::prefs::Prefs { camera: None, ..self.prefs.clone() };
        match Studio::open(&path, &ui_file, self.size, prefs) {
            Ok(mut next) => {
                next.state.dpi = self.state.dpi;
                // The new scene's folder is the panel's: its filters and view stay.
                next.files.kinds = std::mem::take(&mut self.files.kinds);
                next.files.list = self.files.list;
                next.publish();
                *self = next;
            }
            Err(e) => self.say("error", e),
        }
    }

    /// A tile dragged (`pane_files/.../tile@K` or `line@K`): once it moves a little it is picked
    /// up, and a chip with its name follows the mouse. Whether the drag was a tile's.
    pub(super) fn drag_file(&mut self, path: &str, dx: f32, dy: f32) -> bool {
        if !(path.starts_with("pane_files/") && (path.contains("/tile@") || path.contains("/line@"))) {
            return false;
        }
        let k = path.rsplit_once('@').and_then(|(_, k)| k.parse::<usize>().ok()).and_then(|k| k.checked_sub(1));
        let Some(&i) = k.and_then(|k| self.files.tiles.get(k)) else { return true };
        if self.files.drag.is_none() && (dx * dx + dy * dy).sqrt() < PICK_UP {
            return true;
        }
        let file = self.files.project.files[i].clone();
        self.files.drag = Some(file.path);
        let scale = self.state.dpi as f32 / 96.0;
        let [x, y] = self.state.pointer.map_or([0.0, 0.0], |p| [p[0] as f32 / scale, p[1] as f32 / scale]);
        self.set_pub("file_drag_on", "1");
        self.set_pub("drag_x", format!("{}", (x + 12.0).round()));
        self.set_pub("drag_y", format!("{}", (y + 12.0).round()));
        self.set_pub("drag_name", file.name);
        true
    }

    /// The property row under the mouse whose line names a picture file: its keyword.
    fn file_row_under_mouse(&self) -> Option<String> {
        let at = self.state.pointer?;
        let laid = self.laid();
        let inside = |i: usize| {
            let [x0, y0, x1, y1] = laid[i].rect;
            laid[i].visible && (x0..x1).contains(&(at[0] as i32)) && (y0..y1).contains(&(at[1] as i32))
        };
        // Inside the list's box too: a row scrolled out of it can't be dropped on.
        if !inside(self.ui.find("pane_properties/plist")?) {
            return None;
        }
        self.props.iter().enumerate().find_map(|(k, row)| {
            let i = self.ui.find(&format!("pane_properties/plist/prow@{}", k + 1))?;
            (inside(i) && super::rows::names_file(&row.keyword)).then(|| row.keyword.clone())
        })
    }

    /// The dragged tile let go: a model over the view lands on the ground under the mouse; a
    /// picture over an object goes on it.
    pub(super) fn drop_file(&mut self) {
        self.set_pub("file_drag_on", "0");
        let Some(rel) = self.files.drag.take() else { return };
        let Some(file) = self.files.project.files.iter().find(|f| f.path == rel).cloned() else { return };
        // A picture let go on a property row that names one (Image, a map) goes in that line.
        if let (Kind::Picture, Some(keyword)) = (file.kind, self.file_row_under_mouse()) {
            if let [object] = &self.selected[..] {
                let object = object.clone();
                self.edit_object(&object, &keyword, &rel, None);
            }
            return;
        }
        let Some(((from, dir), hit)) = super::look::under_mouse(self) else { return };
        if self.playing.is_some() {
            return;
        }
        let full = self.files.project.full(&file);
        match file.kind {
            Kind::Model => {
                let ground = match dir.y < -1e-4 {
                    true => from + dir * (-from.y / dir.y).min(200.0),
                    false => self.camera.position + self.camera.forward() * AHEAD,
                };
                let lift = thumbs::model_bounds(&full).map_or(0.0, |b| -b.min.y);
                let stem =
                    Path::new(&file.name).file_stem().map_or("model".into(), |s| s.to_string_lossy().into_owned());
                let name = self.free_name(&stem, false);
                self.place(&name, &format!("shape model {rel}"), [ground.x, ground.y.max(0.0) + lift, ground.z]);
            }
            Kind::Picture => match hit {
                Some(object) => match self.doc.set(&object, "texture", &rel, None) {
                    Ok(()) => {
                        self.rebuild();
                        self.setting = None;
                        self.selected = vec![object];
                    }
                    Err(e) => self.say("error", e),
                },
                None => self.say("info", format!("Drop {} on an object to put it on", file.name)),
            },
            _ => {}
        }
    }
}
