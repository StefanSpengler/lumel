//! Hands the studio's state to its UI as named values, the same values a
//! game's script sets with `set_value`: the `.ui` files show them with
//! `{NAME}` labels, `repeat` lists and live lines. The lists are made
//! again only when what they show changed.
//!
//! The values (all text):
//! - top bar: `scene_dir`, `scene_name`, `unsaved` (1 or 0), `mode` (edit or
//!   play), `playing`, `paused`, `takeover` (1: the game has the whole
//!   window), `play_in` (view or window), `frame_ms`, `play_time`
//! - Scene tree (`scene_rows.rs`): list `rows` (labels of the rows in sight,
//!   from the `rows_first` the UI's window sets) with `rows_icon` and
//!   `rows_mark` (icon files), `rows_indent` (pixels), `rows_sel` (1 or 0),
//!   `rows_fold` (open, closed, none), `rows_mono` (1: a file word),
//!   `rows_value` (a part's value) with `rows_valued` (1: it has one), `rows_meta` (quiet words at the end),
//!   `rows_swatch` (a colour), `rows_ends` (which of mark, swatch, meta or
//!   none ends the row); `tree_total` (every row); `count` ("19", or "3 of
//!   19" while finding)
//! - properties: list `p` (labels) with `p_kind` (head, fields, toggle,
//!   fixed), `p_tip` (the file word), `p_unit`, `p_on`, `p_f2` and `p_f3` (the
//!   row has a 2nd, 3rd field: 1 or 0), `p_ax1`..`p_ax3` (captions),
//!   `p_rgb` (a colour row's colour, else empty) with `p_sw` (1: it has one), `p_hint` (an empty
//!   field's hint: None on picture lines), `p_indent` (the label's step in), and per row K the fields'
//!   texts `v1_K`, `v2_K`, `v3_K`; `sel_name`, `sel_kind`, `sel_kind_text`,
//!   `sel_count`, `nothing` (1: none selected), `one` (an object or a setting row), `many` (1: several)
//! - output: list `out` with `out_kind`, newest first; `out_count` ("2 errors"), `out_errors` (1 or 0)
//! - view: `view_mode`; the marks over it (`marks.rs`)
//! - menus: `menu_x`, `menu_y`, under the last button clicked
//! - layout: `left_w`, `right_w`, `out_h`, `bottom_folded` (1: the panels under the view show only their tabs)
//! - Files panel: `files_act.rs`

use super::rows::{self, RowKind};
use super::scene_rows;
use super::Studio;
use lumel::script::Value;

/// The least width (UI pixels) the view keeps before the side panels give way.
const VIEW_LEAST: f32 = 680.0;

/// The tree rows handed over at once (the `.ui`'s pool: rows in sight in the
/// tallest window) and the most property rows (the `.ui` repeats this many).
pub const TREE_ROWS: usize = 48;
pub const PROP_ROWS: usize = 60;
/// The most items a list value holds (the game's value store refuses more).
const STORE_LIST: usize = 500;

/// What the lists were last made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    lists: Option<(u64, Vec<String>, Option<String>)>,
    /// What the whole tree was last worked out from: the file's version, the find text, the folds,
    /// the object whose parts show.
    tree: Option<(u64, String, Vec<String>, Option<String>)>,
    output: usize,
    props: usize,
    /// Each list as last handed over, so an unchanged one isn't handed over again.
    named: Vec<(String, Vec<String>)>,
    /// The store refused a value once (said in the output).
    refused: bool,
}

impl Studio {
    pub(super) fn set_pub(&mut self, name: &str, text: impl Into<String>) {
        let text = text.into();
        let same = matches!(self.store.value(name), Some(Value::Str(s)) if **s == *text);
        if !same {
            let done = self.store.set_value(name, Value::text(&text));
            self.refused(done);
        }
    }

    /// Hands over a list (at most what a list value holds; the `.ui` shows fewer).
    pub(super) fn set_list(&mut self, name: &str, items: impl IntoIterator<Item = String>) {
        let texts: Vec<String> = items.into_iter().take(STORE_LIST).collect();
        match self.published.named.iter_mut().find(|(n, _)| n == name) {
            Some((_, last)) if *last == texts => return,
            Some((_, last)) => *last = texts.clone(),
            None => self.published.named.push((name.to_string(), texts.clone())),
        }
        let items: Vec<Value> = texts.iter().map(|t| Value::text(t)).collect();
        let done = self.store.set_value(name, Value::list(items));
        self.refused(done);
    }

    /// A value the store refused: said once in the output, never a crash (the
    /// lists and rows above are bounded, so this is a bug if it shows).
    fn refused(&mut self, done: Result<(), String>) {
        if let Err(e) = done {
            if !self.published.refused {
                self.published.refused = true;
                self.say("error", format!("the studio's panels can't show everything: {e}"));
            }
        }
    }

    /// Hands every value to the UI (lists only when they changed), and the marks over the view.
    pub fn publish(&mut self) {
        self.publish_values();
        super::panes::publish(self);
        super::marks::publish(self);
    }

    /// Every value but the marks over the view (those need a layout).
    pub fn publish_values(&mut self) {
        self.publish_tree();
        self.publish_files();
        // (Comparing the selection, not cloning it, when nothing changed: Ctrl+A on thousands.)
        let same = self
            .published
            .lists
            .as_ref()
            .is_some_and(|(v, s, k)| *v == self.doc.version() && *s == self.selected && *k == self.setting);
        if !same {
            self.publish_props();
            self.published.lists = Some((self.doc.version(), self.selected.clone(), self.setting.clone()));
        }
        if self.published.output != self.output.len() {
            // Newest first, so the last line is always in sight.
            let lines: Vec<String> = self.output.iter().rev().map(|l| l.text.clone()).collect();
            let kinds: Vec<String> = self.output.iter().rev().map(|l| l.kind.to_string()).collect();
            self.set_list("out", lines);
            self.set_list("out_kind", kinds);
            self.published.output = self.output.len();
        }
        let errors = self.output.iter().filter(|l| l.kind == "error").count();
        self.set_pub("out_count", if errors == 1 { "1 error".to_string() } else { format!("{errors} errors") });
        self.set_pub("out_errors", if errors > 0 { "1" } else { "0" });
        let path = std::path::Path::new(&self.doc.path);
        let dir = path.parent().and_then(|d| d.file_name()).map_or(String::new(), |d| d.to_string_lossy().into_owned());
        let name = path.file_name().map_or(self.doc.path.clone(), |n| n.to_string_lossy().into_owned());
        self.set_pub("scene_dir", dir);
        self.set_pub("scene_name", name);
        self.set_pub("unsaved", if self.doc.dirty() { "1" } else { "0" });
        let (playing, paused) = match &self.playing {
            Some(p) => (true, p.paused),
            None => (false, false),
        };
        let takeover = playing && self.prefs.play_in == super::prefs::PlayIn::Window;
        self.set_pub("mode", if playing { "play" } else { "edit" });
        self.set_pub("playing", if playing { "1" } else { "0" });
        self.set_pub("paused", if paused { "1" } else { "0" });
        self.set_pub("takeover", if takeover { "1" } else { "0" });
        self.set_pub("play_in", self.prefs.play_in.name());
        // Shown only once something measured a frame (a run file's steps draw nothing).
        let ms = if self.frame_ms > 0.0 { format!("{:.1} ms", self.frame_ms) } else { String::new() };
        self.set_pub("frame_ms", ms);
        self.set_pub("frame_on", if self.frame_ms > 0.0 { "1" } else { "0" });
        let seconds = self.playing.as_ref().map_or(0.0, |p| p.steps as f32 / lumel::control::STEPS_PER_SECOND as f32);
        self.set_pub("play_time", format!("{seconds:.2} s"));
        self.set_pub("view_mode", view_name(self.settings.view));
        let (left, right) = self.side_widths();
        self.set_pub("left_w", format!("{left}"));
        self.set_pub("right_w", format!("{right}"));
        // Folded, the panels under the view keep only their tab strip.
        let out_h = if self.prefs.bottom_folded { super::panes::HEAD } else { self.prefs.output_height };
        self.set_pub("out_h", format!("{out_h}"));
        self.set_pub("bottom_folded", if self.prefs.bottom_folded { "1" } else { "0" });
    }

    /// The side panels' widths now: as set, or narrower (down to their least) so the view keeps
    /// [`VIEW_LEAST`] UI pixels in a small window.
    pub fn side_widths(&self) -> (f32, f32) {
        let (left, right) = (self.prefs.objects_width, self.prefs.props_width);
        let scale = self.state.dpi as f32 / 96.0;
        let room = self.size.0 as f32 / scale - 32.0 - VIEW_LEAST;
        if left + right <= room {
            return (left, right);
        }
        let (lo_l, lo_r) = (super::prefs::OBJECTS[1], super::prefs::PROPS[1]);
        let f = ((room - lo_l - lo_r) / (left + right - lo_l - lo_r)).clamp(0.0, 1.0);
        ((lo_l + (left - lo_l) * f).round(), (lo_r + (right - lo_r) * f).round())
    }

    /// The tree: every row worked out again only when the file, the find text or
    /// the folds change; the rows in sight (the `.ui`'s window sets `rows_first`) each step.
    fn publish_tree(&mut self) {
        let open = match &self.selected[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
        let key = (self.doc.version(), self.filter.clone(), self.folded.clone(), open.clone());
        if self.published.tree.as_ref() != Some(&key) {
            let name = std::path::Path::new(&self.doc.path).file_name().map(|n| n.to_string_lossy().into_owned());
            let name = name.unwrap_or_default();
            self.tree = scene_rows::tree(&self.doc.file, &name, &self.filter, &self.folded, open.as_deref());
            self.published.tree = Some(key);
            let total = self.doc.file.objects.len();
            let objects = self.tree.iter().filter(|r| r.key.starts_with("object ")).count();
            let count = match self.filter.trim().is_empty() {
                true => format!("{total}"),
                false => format!("{objects} of {total}"),
            };
            self.set_pub("count", count);
            self.set_pub("tree_total", format!("{}", self.tree.len()));
        }
        let first = match self.store.value("rows_first") {
            Some(Value::Num(n)) => *n as usize,
            _ => 0,
        };
        self.tree_first = first.min(self.tree.len());
        let end = (self.tree_first + TREE_ROWS).min(self.tree.len());
        let rows = self.tree[self.tree_first..end].to_vec();
        self.set_list("rows", rows.iter().map(|r| r.label.clone()));
        self.set_list("rows_icon", rows.iter().map(|r| format!("icons/{}.svg", r.icon)));
        self.set_list("rows_indent", rows.iter().map(|r| format!("{}", 8 + 16 * r.depth)));
        let sel = |r: &scene_rows::SceneRow| match r.key.strip_prefix("object ") {
            Some(name) => self.selected.iter().any(|s| s == name),
            None => self.setting.as_deref() == Some(r.key.as_str()),
        };
        let flags: Vec<String> = rows.iter().map(|r| if sel(r) { "1" } else { "0" }.to_string()).collect();
        self.set_list("rows_sel", flags);
        self.set_list("rows_fold", rows.iter().map(|r| r.fold.to_string()));
        self.set_list("rows_mono", rows.iter().map(|r| if r.mono { "1" } else { "0" }.to_string()));
        self.set_list("rows_value", rows.iter().map(|r| r.value.clone()));
        self.set_list("rows_valued", rows.iter().map(|r| if r.value.is_empty() { "0" } else { "1" }.to_string()));
        self.set_list("rows_meta", rows.iter().map(|r| r.meta.clone()));
        self.set_list("rows_swatch", rows.iter().map(|r| r.swatch.clone()));
        self.set_list("rows_mark", rows.iter().map(|r| format!("icons/mark-{}.svg", r.mark)));
        let end = |r: &scene_rows::SceneRow| match () {
            _ if !r.mark.is_empty() => "mark",
            _ if !r.swatch.is_empty() => "swatch",
            _ if !r.meta.is_empty() => "meta",
            _ => "none",
        };
        self.set_list("rows_ends", rows.iter().map(|r| end(r).to_string()));
    }

    fn publish_props(&mut self) {
        let object = match &self.selected[..] {
            [one] => self.doc.file.objects.iter().find(|o| &o.name == one).cloned(),
            _ => None,
        };
        let object = object.as_ref();
        // A setting row of the Scene tree (Environment, a track...) shows the scene's own lines.
        let setting = match (object, &self.setting) {
            (None, Some(key)) if self.selected.is_empty() => super::scene_props::rows(&self.doc.file, key),
            _ => None,
        };
        self.props = match (&setting, object) {
            (Some((_, _, rows)), _) => rows.clone(),
            (None, o) => o.map(rows::props).unwrap_or_default(),
        };
        if self.props.len() > PROP_ROWS {
            // The panel's last row says how many lines it leaves out.
            let left = self.props.len() - (PROP_ROWS - 1);
            self.props.truncate(PROP_ROWS - 1);
            self.props.push(rows::more(left));
        }
        let kind = object.map_or("", rows::kind);
        let (name, kind_text) = match (&setting, object) {
            (Some((title, kind, _)), _) => (title.clone(), *kind),
            (None, Some(o)) => (o.name.clone(), rows::kind_text(kind)),
            (None, None) => (String::new(), ""),
        };
        let one = object.is_some() || setting.is_some();
        self.set_pub("sel_name", name);
        self.set_pub("sel_kind", kind);
        self.set_pub("sel_kind_text", kind_text);
        self.set_pub("sel_count", format!("{}", self.selected.len()));
        self.set_pub("nothing", if self.selected.is_empty() && !one { "1" } else { "0" });
        self.set_pub("many", if self.selected.len() > 1 { "1" } else { "0" });
        self.set_pub("one", if one { "1" } else { "0" });
        let props = self.props.clone();
        let word = |k: RowKind| match k {
            RowKind::Head => "head",
            RowKind::Fields => "fields",
            RowKind::Toggle => "toggle",
            RowKind::Fixed => "fixed",
        };
        self.set_list("p", props.iter().map(|r| r.label.clone()));
        self.set_list("p_kind", props.iter().map(|r| word(r.kind).to_string()));
        self.set_list("p_tip", props.iter().map(|r| r.keyword.clone()));
        self.set_list("p_unit", props.iter().map(|r| r.unit.to_string()));
        self.set_list("p_on", props.iter().map(|r| r.fields.first().map_or(String::new(), |f| f.1.clone())));
        self.set_list("p_f2", props.iter().map(|r| if r.fields.len() > 1 { "1" } else { "0" }.to_string()));
        self.set_list("p_f3", props.iter().map(|r| if r.fields.len() > 2 { "1" } else { "0" }.to_string()));
        for i in 0..3 {
            let captions = props.iter().map(|r| r.fields.get(i).map_or("", |f| f.0).to_string());
            self.set_list(&format!("p_ax{}", i + 1), captions);
        }
        let rgb = |r: &rows::PropRow| {
            let colour = matches!(r.keyword.as_str(), "color" | "light-color" | "emissive") && r.fields.len() == 3;
            let ok = colour && r.fields.iter().all(|f| f.1.parse::<f32>().is_ok_and(|v| (0.0..=1.0).contains(&v)));
            if ok {
                r.fields.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join(" ")
            } else {
                String::new()
            }
        };
        self.set_list("p_sw", props.iter().map(|r| if rgb(r).is_empty() { "0" } else { "1" }.to_string()));
        self.set_list("p_rgb", props.iter().map(rgb));
        // A picture line's empty field says so; a strength under its map sits in a step.
        let hint = |r: &rows::PropRow| if rows::names_file(&r.keyword) { "None" } else { "" };
        self.set_list("p_hint", props.iter().map(|r| hint(r).to_string()));
        let indent = |r: &rows::PropRow| if r.keyword == "occlusion-strength" { "12" } else { "0" };
        self.set_list("p_indent", props.iter().map(|r| indent(r).to_string()));
        let most = props.len().max(self.published.props);
        for k in 0..most {
            for i in 0..3 {
                let text = props.get(k).and_then(|r| r.fields.get(i)).map_or(String::new(), |f| f.1.clone());
                self.set_pub(&format!("v{}_{}", i + 1, k + 1), text);
            }
        }
        self.published.props = props.len();
    }
}

/// What the view-mode menu calls a view.
pub fn view_name(view: lumel::render::View) -> &'static str {
    use lumel::render::View;
    match view {
        View::Lit => "Lit",
        View::Shadow => "Shadow",
        View::Objects => "Objects",
        View::Depth => "Depth",
        View::Normals => "Normals",
        _ => "Lit",
    }
}
