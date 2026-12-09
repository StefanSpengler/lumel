//! What the Objects tree and the properties panel list, worked out from the
//! open scene file alone (no drawing here): the tree's rows with each
//! object's kind and parent, and the selected object's lines as grouped,
//! plainly named rows of fields.
//!
//! Parents: a scene file has no parent line; an object attached to another
//! when the scene starts (`on start attach CHILD to PARENT`) rides on it,
//! so the tree shows it under that parent. Kinds: a light's type wins over
//! its shape (a ball that is a spot light is a spot light).
//!
//! Property rows use plain words ("Position"); the file word (`at`) is the
//! row's tooltip. A row's fields are the words of its line, so typing in one
//! changes that word and the scene file reads the line again (`doc.rs`).

use lumel::control::command::Command;
use lumel::scene_file::{property_text, SceneFile, SceneFileObject, When};

/// One row of the Objects tree.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    pub name: String,
    /// The icon's word: box, ball, ring, grid, model, point, spot or empty.
    pub kind: &'static str,
    pub depth: usize,
    /// It has children: "open" or "closed"; else "none".
    pub fold: &'static str,
}

/// The kind word of an object (see [`TreeRow::kind`]).
pub fn kind(o: &SceneFileObject) -> &'static str {
    let word = |k: &str| {
        o.properties.iter().find(|p| p.value.keyword() == k).map(|p| {
            let text = property_text(&p.value);
            text[k.len()..].split_whitespace().next().unwrap_or("").to_string()
        })
    };
    match (word("light").as_deref(), word("shape").as_deref()) {
        (Some("spot"), _) => "spot",
        (Some("point"), _) => "point",
        (_, Some("box")) => "box",
        (_, Some("ball")) => "ball",
        (_, Some("ring")) => "ring",
        (_, Some("grid")) => "grid",
        (_, Some("model")) => "model",
        _ => "empty",
    }
}

/// The kind as people say it.
pub fn kind_text(kind: &str) -> &'static str {
    match kind {
        "spot" => "Spot light",
        "point" => "Point light",
        "box" => "Box",
        "ball" => "Ball",
        "ring" => "Ring",
        "grid" => "Grid",
        "model" => "Model",
        _ => "Empty",
    }
}

/// Each object's parent, from the scene's `on start attach` rules.
pub fn parents(file: &SceneFile) -> Vec<(String, String)> {
    file.rules
        .iter()
        .filter_map(|r| match (&r.value.when, &r.value.command) {
            (When::Start, Command::Attach { child, parent }) => Some((child.clone(), parent.clone())),
            _ => None,
        })
        .collect()
}

/// The tree's rows: objects in file order with children under their parent;
/// a filter keeps the rows whose name holds it (any case) and shows them flat;
/// a folded parent hides its children.
pub fn tree(file: &SceneFile, filter: &str, folded: &[String]) -> Vec<TreeRow> {
    use std::collections::{HashMap, HashSet};
    // Each object's parent (one that exists), and each parent's children in file order:
    // worked out once, so thousands of objects list at once.
    let names: HashSet<&str> = file.objects.iter().map(|o| o.name.as_str()).collect();
    let parents: HashMap<String, String> =
        parents(file).into_iter().filter(|(_, p)| names.contains(p.as_str())).collect();
    let mut children: HashMap<&str, Vec<&SceneFileObject>> = HashMap::new();
    for o in &file.objects {
        if let Some(p) = parents.get(&o.name) {
            children.entry(p.as_str()).or_default().push(o);
        }
    }
    let filter = filter.trim().to_lowercase();
    if !filter.is_empty() {
        return file
            .objects
            .iter()
            .filter(|o| o.name.to_lowercase().contains(&filter))
            .map(|o| TreeRow { name: o.name.clone(), kind: kind(o), depth: 0, fold: "none" })
            .collect();
    }
    let mut out = Vec::new();
    type Children<'a> = HashMap<&'a str, Vec<&'a SceneFileObject>>;
    fn add(o: &SceneFileObject, depth: usize, folded: &[String], children: &Children, out: &mut Vec<TreeRow>) {
        let mine = children.get(o.name.as_str()).map_or(&[][..], |c| &c[..]);
        let closed = folded.contains(&o.name);
        let fold = match (mine.is_empty(), closed) {
            (true, _) => "none",
            (false, true) => "closed",
            (false, false) => "open",
        };
        out.push(TreeRow { name: o.name.clone(), kind: kind(o), depth, fold });
        if !closed && depth < 8 {
            for c in mine {
                add(c, depth + 1, folded, children, out);
            }
        }
    }
    for o in file.objects.iter().filter(|o| !parents.contains_key(&o.name)) {
        add(o, 0, folded, &children, &mut out);
    }
    out
}

/// What a property row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A group's heading.
    Head,
    /// Up to three fields, typed into and dragged.
    Fields,
    /// On or off.
    Toggle,
    /// Shown, not changed here (lines an object may have several of).
    Fixed,
}

/// One row of the properties panel.
#[derive(Clone, Debug, PartialEq)]
pub struct PropRow {
    pub kind: RowKind,
    pub label: String,
    /// The file word (the tooltip; empty on headings).
    pub keyword: String,
    /// Each field's caption (X, Y, Z...) and text; one field holds the whole line's words.
    pub fields: Vec<(&'static str, String)>,
    /// After the number: m, cd, degrees.
    pub unit: &'static str,
    /// Metres (or units) one pixel of a drag on a caption moves the number.
    pub step: f32,
}

/// The known lines: keyword, label, group, captions, unit, drag step, shown
/// when the object lacks the line (with this text), or `None`: only when it has it.
type Known = (&'static str, &'static str, usize, &'static [&'static str], &'static str, f32, Option<&'static str>);

const GROUPS: [&str; 5] = ["Place", "Shape", "Finish", "Light", "Physics"];
const XYZ: &[&str] = &["X", "Y", "Z"];
const RGB: &[&str] = &["R", "G", "B"];

const KNOWN: [Known; 32] = [
    ("at", "Position", 0, XYZ, "m", 0.01, Some("0 0 0")),
    ("turn", "Rotation", 0, XYZ, "°", 0.5, Some("0 0 0")),
    ("size", "Size", 0, XYZ, "m", 0.01, Some("1 1 1")),
    ("shape", "Shape", 1, &[], "", 0.0, None),
    ("color", "Colour", 1, RGB, "", 0.005, None),
    ("checker", "Checker", 1, &[], "", 0.0, None),
    ("texture", "Image", 1, &[], "", 0.0, None),
    ("shiny", "Shine", 1, &["Amount", "Power"], "", 0.01, None),
    ("reflect", "Reflection", 1, &[""], "", 0.005, None),
    ("opacity", "Opacity", 1, &[""], "", 0.005, None),
    ("shadow", "Casts shadow", 1, &[], "", 0.0, Some("on")),
    // The finish: numbers at their defaults, and the maps (empty: none; type or drop a picture).
    // A strength sits right under what it scales, and shows only with it.
    ("metallic", "Metallic", 2, &[""], "", 0.01, Some("0")),
    ("roughness", "Roughness", 2, &[""], "", 0.01, Some("0.5")),
    ("reflectance", "Reflectance", 2, &[""], "", 0.01, Some("0.5")),
    ("emissive", "Emissive", 2, RGB, "", 0.005, Some("0 0 0")),
    ("emissive-brightness", "Brightness", 2, &[""], "", 0.1, Some("1")),
    ("normal-map", "Normal map", 2, &[], "", 0.0, Some("")),
    ("normal-scale", "Normal scale", 2, &[""], "", 0.01, Some("1")),
    ("occlusion-map", "Occlusion map", 2, &[], "", 0.0, Some("")),
    ("occlusion-strength", "Strength", 2, &[""], "", 0.01, Some("1")),
    ("metal-rough-map", "Metal/rough", 2, &[], "", 0.0, Some("")),
    ("emissive-map", "Emissive map", 2, &[], "", 0.0, Some("")),
    ("light", "Type", 3, &[], "", 0.0, None),
    ("shine", "Shining", 3, &[], "", 0.0, Some("on")),
    ("light-color", "Colour", 3, RGB, "", 0.005, Some("1 1 1")),
    ("brightness", "Brightness", 3, &[""], "cd", 0.1, None),
    ("range", "Range", 3, &[""], "m", 0.02, None),
    ("aim", "Aim", 3, XYZ, "", 0.01, None),
    ("cone", "Cone", 3, &["In", "Out"], "°", 0.2, None),
    ("light-shadows", "Shadows", 3, &[], "", 0.0, Some("off")),
    ("solid", "Solid", 4, &[], "", 0.0, None),
    ("mass", "Mass", 4, &[""], "kg", 0.1, None),
];

/// Lines naming a picture file (a picture from the Files panel dropped on their row sets them).
pub fn names_file(keyword: &str) -> bool {
    keyword == "texture" || lumel::scene_file::MapKind::from_keyword(keyword).is_some()
}

/// The roughness and reflectance `o`'s old `shiny` and `reflect` lines give it, mapped as the
/// scene loader maps them; each `None` when no old line sets it (a finish line still wins).
pub fn legacy_finish(o: &SceneFileObject) -> (Option<f32>, Option<f32>) {
    use lumel::scene::{legacy_reflect, legacy_shiny, DEFAULT_FINISH};
    use lumel::scene_file::Property;
    let shiny = o.get(|p| match *p {
        Property::Shiny { strength, power } => Some(legacy_shiny(strength, power)),
        _ => None,
    });
    let reflect = o.get(|p| if let Property::Reflect(r) = *p { Some(r) } else { None });
    let base = shiny.map_or(DEFAULT_FINISH.reflectance, |s| s.1);
    let reflectance = reflect.map(|r| base.max(legacy_reflect(r))).or(shiny.map(|s| s.1));
    (shiny.map(|s| s.0), reflectance)
}

/// A number as a row shows it: two decimals at most.
pub fn short(v: f32) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

/// Lines read as on/off toggles.
const TOGGLES: [&str; 3] = ["shadow", "shine", "light-shadows"];

/// The selected object's rows: each group that has rows, under its heading,
/// then its other lines (rules, tags, movers...) under "Behaviour", shown as
/// written (a rule labelled by its event).
pub fn props(o: &SceneFileObject) -> Vec<PropRow> {
    let kind = kind(o);
    let has = |k: &str| o.properties.iter().any(|p| p.value.keyword() == k);
    let text = |k: &str| {
        o.properties.iter().find(|p| p.value.keyword() == k).map(|p| {
            let t = property_text(&p.value);
            t[k.len()..].trim().to_string()
        })
    };
    let is_light = matches!(kind, "spot" | "point");
    let legacy = legacy_finish(o);
    let mut out = Vec::new();
    for (g, group) in GROUPS.iter().enumerate() {
        let mut rows = Vec::new();
        for &(keyword, label, in_group, captions, unit, step, default) in &KNOWN {
            let wanted = match keyword {
                _ if in_group != g => false,
                _ if has(keyword) => true,
                "aim" | "cone" => kind == "spot",
                // A strength shows with what it scales.
                "emissive-brightness" => has("emissive"),
                "normal-scale" => has("normal-map"),
                "occlusion-strength" => has("occlusion-map"),
                _ if g == 2 => has("shape") && default.is_some(),
                _ if g == 3 => is_light && default.is_some(),
                "shadow" => has("shape"),
                _ => default.is_some(),
            };
            if !wanted {
                continue;
            }
            // Without its own line, a finish number shows what the old lines make it.
            let old = match keyword {
                "roughness" => legacy.0,
                "reflectance" => legacy.1,
                _ => None,
            };
            let value = text(keyword).or(old.map(short)).or(default.map(str::to_string)).unwrap_or_default();
            let row = if TOGGLES.contains(&keyword) {
                PropRow {
                    kind: RowKind::Toggle,
                    label: label.into(),
                    keyword: keyword.into(),
                    fields: vec![("", value)],
                    unit,
                    step,
                }
            } else {
                let words: Vec<&str> = value.split_whitespace().collect();
                let fields = if !captions.is_empty() && words.len() == captions.len() {
                    captions.iter().zip(&words).map(|(c, w)| (*c, w.to_string())).collect()
                } else {
                    // One field holds the line (a size of one number, a shape with its options).
                    vec![("", value.clone())]
                };
                PropRow { kind: RowKind::Fields, label: label.into(), keyword: keyword.into(), fields, unit, step }
            };
            rows.push(row);
        }
        if !rows.is_empty() {
            out.push(head(group));
            out.extend(rows);
        }
    }
    let known = |k: &str| KNOWN.iter().any(|(w, ..)| *w == k);
    let others: Vec<String> =
        o.properties.iter().filter(|p| !known(p.value.keyword())).map(|p| property_text(&p.value)).collect();
    if !others.is_empty() {
        out.push(head("Behaviour"));
        for line in others {
            let (keyword, rest) = line.split_once(' ').unwrap_or((&line, ""));
            // A rule reads by its event: "On touched" then what it does.
            let (label, rest) = match (keyword, rest.split_once(' ')) {
                ("on", Some((event, action))) => (sentence(&format!("on {event}")), action),
                _ => (sentence(keyword), rest),
            };
            out.push(PropRow {
                kind: RowKind::Fixed,
                label,
                keyword: keyword.into(),
                fields: vec![("", rest.to_string())],
                unit: "",
                step: 0.0,
            });
        }
    }
    out
}

/// The row in place of `left` lines the panel leaves out.
pub fn more(left: usize) -> PropRow {
    let text = format!("{left} more lines in the file");
    PropRow {
        kind: RowKind::Fixed,
        label: "More".into(),
        keyword: String::new(),
        fields: vec![("", text)],
        unit: "",
        step: 0.0,
    }
}

fn head(name: &str) -> PropRow {
    PropRow { kind: RowKind::Head, label: name.into(), keyword: String::new(), fields: Vec::new(), unit: "", step: 0.0 }
}

/// A file word as a label: `light-color` reads "Light color".
fn sentence(word: &str) -> String {
    let mut s = word.replace('-', " ");
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lights() -> SceneFile {
        lumel::scene_file::read("scenes/lights.scene").unwrap().0
    }

    #[test]
    fn the_tree_puts_attached_objects_under_their_parent() {
        let file = lights();
        let rows = tree(&file, "", &[]);
        assert_eq!(rows.len(), file.objects.len());
        assert_eq!((rows[0].name.as_str(), rows[0].fold, rows[0].kind), ("cart", "open", "box"));
        assert_eq!((rows[1].name.as_str(), rows[1].depth, rows[1].kind), ("cart lamp", 1, "point"));
        assert_eq!(rows.iter().find(|r| r.name == "sweeper").unwrap().kind, "spot", "a light wins over its ball");
        let rows = tree(&file, "", &["cart".to_string()]);
        assert_eq!((rows[0].fold, rows[1].name.as_str()), ("closed", "sweeper"));
        let found: Vec<String> = tree(&file, "WALL", &[]).into_iter().map(|r| r.name).collect();
        assert_eq!(found.len(), 6, "{found:?}");
    }

    #[test]
    fn a_spot_light_lists_place_shape_light_and_behaviour() {
        let file = lights();
        let sweeper = file.objects.iter().find(|o| o.name == "sweeper").unwrap();
        let rows = props(sweeper);
        let heads: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Head).map(|r| r.label.as_str()).collect();
        assert_eq!(heads, ["Place", "Shape", "Finish", "Light"], "a ball that shines has a surface");
        let cone = rows.iter().find(|r| r.keyword == "cone").unwrap();
        assert_eq!(cone.fields, vec![("In", "16".to_string()), ("Out", "24".to_string())]);
        let size = rows.iter().find(|r| r.keyword == "size").unwrap();
        assert_eq!(size.fields, vec![("", "0.15".to_string())], "one number: one field");
        let shine = rows.iter().find(|r| r.keyword == "shine").unwrap();
        assert_eq!((shine.kind, shine.fields[0].1.as_str()), (RowKind::Toggle, "on"), "the default shows");
        let plate = file.objects.iter().find(|o| o.name == "plate").unwrap();
        let rows = props(plate);
        let fixed: Vec<&PropRow> = rows.iter().filter(|r| r.kind == RowKind::Fixed).collect();
        assert_eq!(fixed.len(), 2, "two on lines");
        assert_eq!(fixed[0].label, "On touched");
        assert_eq!(fixed[0].fields[0].1, "set object ceiling lamp shine on");
    }

    #[test]
    fn finish_lines_are_rows_to_edit_not_behaviour() {
        let text = "lumel scene 1\nobject s\n  shape box\n  metallic 1\n  roughness 0.2\n  emissive 1 0.5 0\n  \
                    emissive-brightness 4\n  normal-map n.png\n  normal-scale 0.8\n";
        let file = lumel::scene_file::parse(text).0;
        let rows = props(&file.objects[0]);
        assert!(rows.iter().all(|r| r.kind != RowKind::Fixed), "nothing under Behaviour: {rows:?}");
        let row = |k: &str| rows.iter().find(|r| r.keyword == k).unwrap_or_else(|| panic!("no {k} row"));
        assert_eq!(row("metallic").fields, vec![("", "1".to_string())]);
        assert_eq!(row("emissive").fields, vec![("R", "1".into()), ("G", "0.5".into()), ("B", "0".into())]);
        assert_eq!(row("normal-scale").fields, vec![("", "0.8".to_string())]);
        assert_eq!(row("normal-map").fields, vec![("", "n.png".to_string())]);
        assert_eq!(row("occlusion-map").fields, vec![("", String::new())], "a map it lacks: empty, to fill");
        assert_eq!(row("reflectance").fields, vec![("", "0.5".to_string())], "the default shows");
        assert!(rows.iter().all(|r| r.keyword != "occlusion-strength"), "no strength without its map");
        let heads: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Head).map(|r| r.label.as_str()).collect();
        assert_eq!(heads, ["Place", "Shape", "Finish"]);
        assert!(names_file("emissive-map") && names_file("texture") && !names_file("emissive"));
    }

    #[test]
    fn finish_rows_show_what_the_old_shiny_and_reflect_lines_make_them() {
        let row = |text: &str, k: &str| {
            let file = lumel::scene_file::parse(&format!("lumel scene 1\nobject s\n  shape box\n{text}")).0;
            let rows = props(&file.objects[0]);
            rows.iter().find(|r| r.keyword == k).map(|r| r.fields[0].1.clone()).unwrap()
        };
        let (roughness, _) = lumel::scene::legacy_shiny(1.0, 8.0);
        assert_eq!(row("  shiny 1 8\n", "roughness"), short(roughness), "as the scene draws it");
        assert_eq!(row("  reflect 0.5\n", "reflectance"), "1", "reflect 0.5 draws at reflectance 1");
        assert_eq!(row("  reflect 0.5\n", "roughness"), "0.5", "reflect leaves roughness alone");
        assert_eq!(row("  shiny 1 8\n  roughness 0.2\n", "roughness"), "0.2", "its own line wins");
    }
}
