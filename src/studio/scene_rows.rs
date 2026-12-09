//! The Scene panel's tree, worked out from the open scene file alone: the
//! file one to one, in its own words. The scene, then its settings
//! (Environment, Player, its script, its `on` and `timer` lines), its Tracks,
//! then its Objects (attached children under their parent, `rows.rs`). The
//! one selected object opens into its parts: each of its lines but the place
//! ones (`at`, `turn`, `size`, which the handles and Properties show), named
//! by their file word (`shape box`, `color`, `on touched`).
//!
//! Every row has a key that names what it stands for: `scene`, `env`,
//! `player`, `script`, `rule K`, `tracks`, `track NAME`, `objects`, `object
//! NAME`, `part NAME K` (the object's Kth line). Groups fold by their key in
//! the studio's folded list (object rows fold by their name).

use super::rows;
use lumel::scene_file::{property_text, SceneFile, TrackLine};
use std::collections::HashSet;

/// One row of the Scene tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneRow {
    pub key: String,
    /// The object's name on object rows, else what the row shows.
    pub name: String,
    pub label: String,
    /// The label is a file word or a file name (shown in mono).
    pub mono: bool,
    /// The icon's file name in `scenes/studio/icons/` without `.svg` (`blank`: none, its room kept).
    pub icon: &'static str,
    pub depth: usize,
    /// open, closed or none.
    pub fold: &'static str,
    /// Quiet words at the row's end ("sun off, fog 0", "moves sweeper", a count).
    pub meta: String,
    /// A part's value after its word (`box` in `shape box`).
    pub value: String,
    /// A colour line's colour ("R G B", 0 to 1), else empty.
    pub swatch: String,
    /// An icon at the row's end saying what drives the object (script, track, rule, mover), else empty.
    pub mark: &'static str,
}

/// The lines Properties and the handles own: never parts.
const PLACE: [&str; 3] = ["at", "turn", "size"];

/// The tree for `file` (shown as `name`), with `folded` keys closed, `open` the object
/// whose parts show, and `filter` keeping the rows whose label holds it, flat.
/// What starts a group's key in the folded list (no object's name can start with it).
pub const GROUP: &str = "\u{1}";

pub fn tree(file: &SceneFile, name: &str, filter: &str, folded: &[String], open: Option<&str>) -> Vec<SceneRow> {
    if !filter.trim().is_empty() {
        // Finding looks through everything, folded or not, and lists objects and settings only.
        let all = tree(file, name, "", &[], None);
        return keep(all, filter);
    }
    // Groups fold by their key after GROUP, objects by their name: an object called "objects" is its own.
    let shut = |key: &str| folded.iter().any(|f| f == key);
    let group_shut = |key: &str| shut(&format!("{GROUP}{key}"));
    let mut out = Vec::new();
    let mut push = |row: SceneRow| out.push(row);
    let fold = |key: &str| if group_shut(key) { "closed" } else { "open" };
    let row = |key: String, label: String, icon, depth| SceneRow {
        name: label.clone(),
        key,
        label,
        icon,
        depth,
        ..SceneRow::default()
    };
    push(SceneRow { mono: true, fold: fold("scene"), ..row("scene".into(), name.into(), "layers", 0) });
    let settings = !group_shut("scene");
    if settings {
        push(SceneRow { meta: environment(file), ..row("env".into(), "Environment".into(), "environment", 1) });
        let player = file.player.as_ref().map_or("fly", |p| p.value.name());
        push(SceneRow { meta: player.to_ascii_lowercase(), ..row("player".into(), "Player".into(), "player", 1) });
        if let Some(script) = &file.script {
            let base = script.value.rsplit(['/', '\\']).next().unwrap_or(&script.value).to_string();
            push(SceneRow { mono: true, meta: "scene script".into(), ..row("script".into(), base, "code", 1) });
        }
        for (k, rule) in file.rules.iter().enumerate() {
            let text = rule.value.to_string();
            let (event, rest) = text.split_once(' ').unwrap_or((&text, ""));
            push(SceneRow { meta: rest.into(), ..row(format!("rule {k}"), format!("on {event}"), "bolt", 1) });
        }
        if !file.tracks.is_empty() {
            let count = file.tracks.len().to_string();
            push(SceneRow { fold: fold("tracks"), meta: count, ..row("tracks".into(), "Tracks".into(), "blank", 1) });
            for t in file.tracks.iter().filter(|_| !group_shut("tracks")) {
                push(SceneRow {
                    meta: moves(&t.lines),
                    ..row(format!("track {}", t.name), t.name.clone(), "track", 2)
                });
            }
        }
        let count = file.objects.len().to_string();
        push(SceneRow { fold: fold("objects"), meta: count, ..row("objects".into(), "Objects".into(), "blank", 1) });
    }
    if !settings || group_shut("objects") {
        return keep(out, filter);
    }
    let marks = Marks::of(file);
    let objects = rows::tree(file, "", folded);
    for o in objects {
        let Some(object) = file.objects.iter().find(|x| x.name == o.name) else { continue };
        let opened = open == Some(o.name.as_str()) && !shut(&o.name);
        let fold = if opened || o.fold == "open" { "open" } else { "closed" };
        let mark = marks.mark(object);
        out.push(SceneRow {
            key: format!("object {}", o.name),
            name: o.name.clone(),
            label: o.name.clone(),
            icon: icon_of(o.kind),
            depth: o.depth + 2,
            fold,
            mark,
            ..SceneRow::default()
        });
        if opened {
            out.extend(parts(object, o.depth + 3));
        }
    }
    keep(out, filter)
}

/// The rows a find text keeps: those whose label holds it (any case), flat.
fn keep(rows: Vec<SceneRow>, filter: &str) -> Vec<SceneRow> {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() {
        return rows;
    }
    let hit = |r: &SceneRow| r.key != "scene" && r.label.to_lowercase().contains(&filter);
    rows.into_iter().filter(hit).map(|r| SceneRow { depth: 0, fold: "none", ..r }).collect()
}

/// An object's parts: its lines but the place ones, at `depth`.
fn parts(o: &lumel::scene_file::SceneFileObject, depth: usize) -> Vec<SceneRow> {
    let mut out = Vec::new();
    for (k, p) in o.properties.iter().enumerate() {
        let keyword = p.value.keyword();
        if PLACE.contains(&keyword) {
            continue;
        }
        let text = property_text(&p.value);
        let rest = text[keyword.len()..].trim().to_string();
        let (label, value) = match keyword {
            "on" => (format!("on {}", rest.split_whitespace().next().unwrap_or("")), String::new()),
            "color" | "light-color" => (keyword.to_string(), String::new()),
            _ => (keyword.to_string(), rest.clone()),
        };
        let swatch = match keyword {
            "color" | "light-color" if colour(&rest) => rest.clone(),
            _ => String::new(),
        };
        out.push(SceneRow {
            key: format!("part {} {k}", o.name),
            name: o.name.clone(),
            label,
            mono: true,
            icon: part_icon(keyword, &rest),
            depth,
            fold: "none",
            value,
            swatch,
            ..SceneRow::default()
        });
    }
    out
}

/// Three numbers from 0 to 1.
fn colour(words: &str) -> bool {
    let n: Vec<f32> = words.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    n.len() == 3 && words.split_whitespace().count() == 3 && n.iter().all(|v| (0.0..=1.0).contains(v))
}

/// The Environment row's summary: the sun and the fog, as the file says them.
fn environment(file: &SceneFile) -> String {
    let line =
        |name: &str| file.scene_lines.iter().find(|l| l.value.0.name() == name).map(|l| l.value.0.text(&l.value.1));
    let sun = line("sun").map_or("sun on".to_string(), |t| format!("sun {t}"));
    let fog = line("fog-density").map(|t| format!("fog {t}"));
    [Some(sun), fog].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// What a track moves, in words.
fn moves(lines: &[lumel::scene_file::Placed<TrackLine>]) -> String {
    lines
        .iter()
        .find_map(|l| match &l.value {
            TrackLine::Moves(o) => Some(format!("moves {o}")),
            TrackLine::Camera(c) => Some(format!("camera {c}")),
            TrackLine::Scene => Some("the scene".into()),
            _ => None,
        })
        .unwrap_or_default()
}

/// What drives each object, for the mark at its row's end.
struct Marks {
    tracked: HashSet<String>,
}

impl Marks {
    fn of(file: &SceneFile) -> Marks {
        let moved = file.tracks.iter().flat_map(|t| t.lines.iter()).filter_map(|l| match &l.value {
            TrackLine::Moves(o) => Some(o.clone()),
            _ => None,
        });
        Marks { tracked: moved.collect() }
    }

    /// One mark, the strongest: a script, a track, an `on` line, a mover.
    fn mark(&self, o: &lumel::scene_file::SceneFileObject) -> &'static str {
        let has = |k: &str| o.properties.iter().any(|p| p.value.keyword() == k);
        match () {
            _ if has("script") => "code",
            _ if self.tracked.contains(&o.name) => "track",
            _ if has("on") => "bolt",
            _ if has("mover") => "mover",
            _ => "",
        }
    }
}

/// An object kind's icon (`rows::kind`).
fn icon_of(kind: &str) -> &'static str {
    match kind {
        "box" => "box",
        "ball" => "ball",
        "point" => "point",
        "spot" => "spot",
        "model" => "model",
        "ring" => "ring",
        "grid" => "grid",
        _ => "empty",
    }
}

/// A part's icon by its file word.
fn part_icon(keyword: &str, rest: &str) -> &'static str {
    match keyword {
        "shape" => icon_of(rest.split_whitespace().next().unwrap_or("")),
        "color" | "light-color" => "drop",
        "solid" | "mass" => "solid",
        "on" => "bolt",
        "light" | "brightness" | "range" | "aim" | "cone" | "shine" | "light-shadows" => "point",
        "texture" | "checker" | "tile" => "picture",
        "mover" => "mover",
        "script" => "code",
        _ => "part",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lights() -> SceneFile {
        lumel::scene_file::read("scenes/lights.scene").unwrap().0
    }

    #[test]
    fn the_tree_reads_like_the_file() {
        let file = lights();
        let rows = tree(&file, "lights.scene", "", &[], None);
        let labels: Vec<&str> = rows.iter().take(9).map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "lights.scene",
                "Environment",
                "Player",
                "lights.script",
                "on start",
                "Tracks",
                "sweep",
                "flicker",
                "Objects"
            ]
        );
        assert_eq!((rows[1].meta.as_str(), rows[2].meta.as_str()), ("sun off, fog 0", "walk"));
        assert_eq!((rows[4].meta.as_str(), rows[6].meta.as_str()), ("attach cart lamp to cart", "moves sweeper"));
        assert_eq!(rows[8].meta, "18");
        let mark = |n: &str| rows.iter().find(|r| r.key == format!("object {n}")).unwrap().mark;
        assert_eq!((mark("cart"), mark("sweeper"), mark("plate"), mark("table")), ("mover", "track", "bolt", ""));
        assert_eq!(rows.iter().filter(|r| r.key.starts_with("object ")).count(), 18);
        assert!(rows.iter().all(|r| !r.key.starts_with("part ")), "no object is open");
    }

    #[test]
    fn the_open_object_lists_its_parts_and_groups_fold() {
        let file = lights();
        let rows = tree(&file, "lights.scene", "", &[], Some("plate"));
        let at = rows.iter().position(|r| r.key == "object plate").unwrap();
        assert_eq!(rows[at].fold, "open");
        let parts: Vec<(&str, &str)> = rows[at + 1..]
            .iter()
            .take_while(|r| r.key.starts_with("part plate"))
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(parts, [("shape", "box"), ("color", ""), ("solid", "off"), ("on touched", ""), ("on left", "")]);
        assert_eq!(rows[at + 2].swatch, "0.2 0.25 0.3");
        assert_eq!(rows[at + 3].icon, "solid");
        let shut = tree(
            &file,
            "lights.scene",
            "",
            &[format!("{GROUP}tracks"), format!("{GROUP}objects"), "objects".into()],
            None,
        );
        assert_eq!(shut.len(), 7, "the tracks and objects folded away");
        let named = tree(&file, "lights.scene", "", &["objects".into()], None);
        assert!(named.len() > 7, "an object called objects is not the Objects group");
        let found = tree(&file, "lights.scene", "WALL", &[], None);
        assert_eq!(found.len(), 6);
        assert!(found.iter().all(|r| r.depth == 0));
    }
}
