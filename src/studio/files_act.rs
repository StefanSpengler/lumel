//! The Files panel (`scenes/studio/files.ui`): the open scene's folder as a
//! folder tree beside a grid (or list) of tiles with real previews, a search
//! box and kind filters. A folder shows the files right in it; searching or
//! filtering by kind looks through its subfolders too. Double-click a scene to open it (unsaved edits warn
//! first); drag a model into the view to add it on the ground there, or a
//! picture onto an object to put it on (each one undo step).
//!
//! The values: folder rows `dirs` (in sight, from the `dirs_first` the UI's
//! window sets) with `dirs_indent`, `dirs_fold` (open, closed, none),
//! `dirs_sel`, `dirs_count`, and `dirs_total`; tiles `files` (names) with
//! `files_pic` (a preview PNG), `files_has_pic` (1 or 0), `files_icon` (the
//! kind's icon), `files_meta` (size, or a picture's pixels), `files_sel`;
//! `files_count`, `files_more` (said when the grid can't hold them all) with
//! `files_more_on`; `files_view` (grid or list); `files_chips` (the kinds
//! filtered to), `kinds_all` with `kinds_on` for the Kind menu; `file_drag_on`,
//! `drag_x`, `drag_y`, `drag_name` for the tile under the mouse while dragging.

use super::files::{size_text, Kind, Project};
use super::thumbs::{self, Thumbs};
use super::Studio;
use lumel::script::Value;
use std::path::Path;

/// The tiles the grid and list hold (the `.ui` repeats this many).
pub const TILES: usize = 120;
/// Folder rows handed over at once (the folder tree's pool).
const FOLDER_ROWS: usize = 32;
/// Previews made per step, so a big folder fills in without a stall.
const THUMBS_PER_STEP: usize = 2;
/// Steps between reading the folder again while the panel shows (2 s).
const RESCAN: u64 = 120;
/// Pixels a tile moves before it is dragged rather than clicked.
const PICK_UP: f32 = 6.0;
/// Steps after the unsaved-edits warning before a double-click opens anyway (so a burst of
/// clicks never throws the edits away), half a second.
const CONFIRM_AFTER: u64 = 30;
/// Where a dragged model lands when the mouse is above the horizon: this far ahead.
const AHEAD: f32 = 4.0;

pub struct FilesPane {
    pub project: Project,
    thumbs: Thumbs,
    /// The chosen folder ("" is the scene's own folder).
    pub folder: String,
    pub kinds: Vec<Kind>,
    pub search: String,
    pub list: bool,
    pub folded: Vec<String>,
    /// The chosen file, from the project folder.
    pub sel: Option<String>,
    /// The file being dragged.
    pub drag: Option<String>,
    /// The scene a double-click asked to open, the edit count and the step when it warned.
    open_warned: Option<(String, u64, u64)>,
    /// The studio's UI file (opening a scene builds the studio again from it).
    pub ui_file: String,
    /// The folder rows and tiles shown now (indices into the project's lists).
    rows: Vec<usize>,
    tiles: Vec<usize>,
    steps: u64,
    dirty: bool,
}

impl FilesPane {
    pub fn new(root: &Path, ui_file: &str) -> FilesPane {
        FilesPane {
            project: Project::scan(root),
            thumbs: Thumbs::new(std::env::temp_dir().join("lumel-thumbs")),
            folder: String::new(),
            kinds: Vec::new(),
            search: String::new(),
            list: false,
            folded: Vec::new(),
            sel: None,
            drag: None,
            open_warned: None,
            ui_file: ui_file.to_string(),
            rows: Vec::new(),
            tiles: Vec::new(),
            steps: 0,
            dirty: true,
        }
    }
}

impl FilesPane {
    /// Reads the folder again; when anything changed, the shown rows and tiles (places in the old
    /// lists) are dropped until the next publish, and previews are made again from the cache.
    pub fn rescan(&mut self) {
        let again = Project::scan(&self.project.root);
        if again != self.project {
            self.project = again;
            (self.rows, self.tiles) = (Vec::new(), Vec::new());
            self.thumbs.forget();
            self.dirty = true;
        }
    }
}

impl Studio {
    /// Each step: the folder read again now and then while the panel shows, and a few previews made.
    pub(super) fn files_step(&mut self) {
        let shown = matches!(self.store.value("files_on"), Some(Value::Str(s)) if &**s == "1");
        let f = &mut self.files;
        f.steps += 1;
        if shown && f.steps % RESCAN == 0 {
            f.rescan();
        }
        if shown {
            let todo: Vec<(std::path::PathBuf, Kind)> = f
                .tiles
                .iter()
                .map(|&i| &f.project.files[i])
                .filter(|x| matches!(x.kind, Kind::Picture | Kind::Model))
                .map(|x| (f.project.full(x), x.kind))
                .filter(|(p, _)| f.thumbs.get(p).is_none())
                .take(THUMBS_PER_STEP)
                .collect();
            for (path, kind) in todo {
                f.thumbs.make(&path, kind);
                f.dirty = true;
            }
        }
    }

    /// The panel's values (the lists only when something changed).
    pub(super) fn publish_files(&mut self) {
        // The unsaved-edits notice goes once the edits are saved or the panel is used for something else.
        let warned = self.files.open_warned.as_ref().is_some_and(|w| w.1 == self.doc.version() && self.doc.dirty());
        if !warned {
            self.files.open_warned = None;
            self.set_pub("files_notice", "");
        }
        self.set_pub("files_notice_on", if warned { "1" } else { "0" });
        if self.files.drag.is_none() {
            self.set_pub("file_drag_on", "0");
        }
        let first = match self.store.value("dirs_first") {
            Some(Value::Num(n)) => *n as usize,
            _ => 0,
        };
        let f = &self.files;
        let tree = f.project.tree(&f.folded);
        let first = first.min(tree.len());
        let rows: Vec<usize> = tree[first..(first + FOLDER_ROWS).min(tree.len())].to_vec();
        if !f.dirty && rows == f.rows {
            return;
        }
        let p = &f.project;
        let dirs: Vec<String> = rows.iter().map(|&i| p.folders[i].name.clone()).collect();
        let indent = rows.iter().map(|&i| format!("{}", 8 + 16 * p.folders[i].depth)).collect::<Vec<_>>();
        let fold = |i: usize| {
            let d = &p.folders[i];
            match (p.has_folders(&d.path), f.folded.contains(&d.path)) {
                (false, _) => "none",
                (true, true) => "closed",
                (true, false) => "open",
            }
        };
        let folds: Vec<String> = rows.iter().map(|&i| fold(i).to_string()).collect();
        let dsel: Vec<String> = rows.iter().map(|&i| flag(p.folders[i].path == f.folder)).collect();
        let counts: Vec<String> = rows
            .iter()
            .map(|&i| if p.folders[i].depth == 0 { String::new() } else { format!("{}", p.folders[i].files) })
            .collect();
        let all = p.shown(&f.folder, &f.kinds, &f.search);
        let tiles: Vec<usize> = all.iter().copied().take(TILES).collect();
        let thumb = |i: usize| f.thumbs.get(&p.full(&p.files[i])).cloned().flatten();
        let names: Vec<String> = tiles.iter().map(|&i| p.files[i].name.clone()).collect();
        let pics: Vec<String> = tiles.iter().map(|&i| thumb(i).map_or("icons/blank.svg".into(), |t| t.png)).collect();
        let has: Vec<String> = tiles.iter().map(|&i| flag(thumb(i).is_some())).collect();
        let icons: Vec<String> = tiles.iter().map(|&i| format!("icons/{}.svg", p.files[i].kind.icon())).collect();
        let meta = |i: usize| match thumb(i).and_then(|t| t.pixels) {
            Some((w, h)) => format!("{w} × {h}"),
            None => size_text(p.files[i].bytes),
        };
        let metas: Vec<String> = tiles.iter().map(|&i| meta(i)).collect();
        let sels: Vec<String> =
            tiles.iter().map(|&i| flag(f.sel.as_deref() == Some(p.files[i].path.as_str()))).collect();
        let filtering = !f.kinds.is_empty() || !f.search.trim().is_empty() || !f.folder.is_empty();
        let count = match filtering {
            true => format!("{} of {}", all.len(), p.files.len()),
            false => format!("{}", p.files.len()),
        };
        let more = match all.len() > TILES {
            true => format!("Showing {TILES} of {}. Search or pick a folder to narrow them", all.len()),
            false => String::new(),
        };
        let chips: Vec<String> = f.kinds.iter().map(|k| k.plural().to_string()).collect();
        let kinds_on: Vec<String> = Kind::ALL.iter().map(|k| flag(f.kinds.contains(k))).collect();
        let total = format!("{}", tree.len());
        let view = if f.list { "list" } else { "grid" };
        self.files.rows = rows;
        self.files.tiles = tiles;
        self.files.dirty = false;
        self.set_list("dirs", dirs);
        self.set_list("dirs_indent", indent);
        self.set_list("dirs_fold", folds);
        self.set_list("dirs_sel", dsel);
        self.set_list("dirs_count", counts);
        self.set_pub("dirs_total", total);
        self.set_list("files", names);
        self.set_list("files_pic", pics);
        self.set_list("files_has_pic", has);
        self.set_list("files_icon", icons);
        self.set_list("files_meta", metas);
        self.set_list("files_sel", sels);
        self.set_pub("files_count", count);
        self.set_pub("files_more_on", flag(!more.is_empty()));
        self.set_pub("files_more", more);
        self.set_pub("files_view", view);
        self.set_list("files_chips", chips);
        self.set_list("kinds_all", Kind::ALL.iter().map(|k| k.plural().to_string()));
        self.set_list("kinds_on", kinds_on);
    }

    /// A Files panel button: `folder K`, `folder_fold K`, `file K`, `file_open K`, `kind K`,
    /// `unkind K`, `files_view grid|list`, `bottom_fold`. Whether it was one.
    pub(super) fn files_button(&mut self, name: &str, arg: &str) -> bool {
        let k = arg.parse::<usize>().ok().and_then(|k| k.checked_sub(1));
        let f = &mut self.files;
        let row = k.and_then(|k| f.rows.get(k)).map(|&i| f.project.folders[i].path.clone());
        let tile = k.and_then(|k| f.tiles.get(k)).map(|&i| f.project.files[i].clone());
        match name {
            "folder" => f.folder = row.unwrap_or_default(),
            "folder_fold" => {
                let Some(path) = row else { return true };
                match f.folded.iter().position(|x| *x == path) {
                    Some(i) => _ = f.folded.remove(i),
                    None => f.folded.push(path),
                }
            }
            "file" => f.sel = tile.map(|t| t.path),
            "file_open" => {
                if let Some(t) = tile.filter(|t| t.kind == Kind::Scene) {
                    f.sel = Some(t.path.clone());
                    self.open_scene(&t.path);
                }
                return true;
            }
            "kind" => {
                let Some(&kind) = k.and_then(|k| Kind::ALL.get(k)) else { return true };
                match f.kinds.iter().position(|x| *x == kind) {
                    Some(i) => _ = f.kinds.remove(i),
                    None => f.kinds.push(kind),
                }
                f.kinds.sort();
            }
            "unkind" => {
                if let Some(k) = k.filter(|&k| k < f.kinds.len()) {
                    f.kinds.remove(k);
                }
            }
            "files_view" => f.list = arg == "list",
            "bottom_fold" => self.prefs.bottom_folded = !self.prefs.bottom_folded,
            _ => return false,
        }
        self.files.dirty = true;
        true
    }

    /// The search box's text (typed there, or in the top find box).
    pub(super) fn files_search(&mut self, text: &str) {
        self.set_pub("files_search", text);
        self.files.search = text.to_string();
        self.files.dirty = true;
    }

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

    /// The dragged tile let go: a model over the view lands on the ground under the mouse; a
    /// picture over an object goes on it.
    pub(super) fn drop_file(&mut self) {
        self.set_pub("file_drag_on", "0");
        let Some(rel) = self.files.drag.take() else { return };
        let Some(file) = self.files.project.files.iter().find(|f| f.path == rel).cloned() else { return };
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

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_loses_files_drops_the_old_tiles() {
        let dir = std::env::temp_dir().join(format!("lumel_files_rescan_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for n in ["a.png", "b.png", "sub/c.png"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut f = FilesPane::new(&dir, "x.ui");
        f.tiles = (0..f.project.files.len()).collect();
        std::fs::remove_file(dir.join("b.png")).unwrap();
        f.rescan();
        assert_eq!(f.project.files.len(), 2);
        assert!(f.tiles.iter().all(|&i| i < f.project.files.len()), "no tile points past the new list");
        std::fs::remove_dir_all(&dir).ok();
    }
}
