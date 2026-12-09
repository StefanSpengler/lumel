//! How and where a scene's cameras draw: the lens lines (`projection`,
//! `ortho-size`, `near`, `far`), the screen lines (`viewport`, `show`,
//! `order`) and layers (objects' `layer`, cameras' `hide`). This file owns
//! the scene's layer names and their bits, the checks across these lines,
//! and their defaults in a [`super::Rig`] ([`CameraView`]).

use super::camera::{CameraProp, SceneFileCamera};
use super::values::{bad, Bad};
use super::{Property, SceneFile};
use crate::camera::{Projection, Viewport};
use crate::control::command::Value;
use crate::control::object_value::takes_layers;
use crate::control::rig_value::RigValue;
use crate::scene::{Layers, ALL_LAYERS, DEFAULT_LAYER, MAX_LAYERS};

/// The camera lines this file owns: every mode uses them.
pub const KEYWORDS: [&str; 8] = ["projection", "ortho-size", "near", "far", "viewport", "show", "order", "hide"];

/// Perspective, as every camera always was.
const PROJECTION: Projection = Projection::Perspective;
/// Ten metres tall: a room or a small plaza from above.
const ORTHO_SIZE: f32 = 10.0;
/// The engine's camera has always drawn from 0.1 m (`camera::Camera::new`).
const NEAR: f32 = 0.1;
/// ... to 500 m.
const FAR: f32 = 500.0;

/// One camera's drawing settings, every default decided.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraView {
    pub projection: Projection,
    /// Orthographic only: the world height it shows.
    pub ortho_size: f32,
    pub near: f32,
    pub far: f32,
    /// The whole window unless it says otherwise.
    pub viewport: Viewport,
    /// Drawn every frame even when not live.
    pub show: bool,
    /// Higher draws on top; 0 unless it says.
    pub order: i32,
    /// The layer names it hides, as written, and their bits.
    pub hide: Vec<String>,
    pub hide_bits: Layers,
}

impl SceneFile {
    /// Every layer name its objects use, each once (any case; the first
    /// spelling): the `layer` lines' in file order, then names only the
    /// contact lines (`collides-with`, `touched-by`) use. Name `i` is bit
    /// `i`; `default` is no name here (it is [`DEFAULT_LAYER`]). At most [`MAX_LAYERS`].
    pub fn layer_names(&self) -> Vec<String> {
        let mut names = self.every_layer_name();
        names.truncate(MAX_LAYERS);
        names
    }

    /// [`SceneFile::layer_names`] without the limit (a scene with its pieces
    /// placed may have more than the check of the file as written saw).
    pub fn every_layer_name(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let lines = || self.objects.iter().flat_map(|o| &o.properties).map(|p| &p.value);
        let layers = lines().filter_map(|p| if let Property::Layer(l) = p { Some(l.clone()) } else { None });
        let masks = lines().filter_map(mask_names);
        for n in layers.chain(masks).flatten() {
            let special = ["default", "all", "none"].iter().any(|s| s.eq_ignore_ascii_case(&n));
            if !special && !names.iter().any(|k| k.eq_ignore_ascii_case(&n)) {
                names.push(n);
            }
        }
        names
    }
}

/// The contact lines of `lumel help scene`: each the object property of the same name.
/// Made once (their text lives as long as the program, so making it on every call would leak it each time).
pub fn contact_help() -> crate::help::Section {
    static MADE: std::sync::OnceLock<crate::help::Section> = std::sync::OnceLock::new();
    *MADE.get_or_init(make_contact_help)
}

fn make_contact_help() -> crate::help::Section {
    let examples =
        ["collides-with default", "touched-by default", "touch-reach 0.5", "max-speed 50", "push-out-speed 1"];
    let lines: Vec<crate::help::Line> = super::COLLIDE_LINES
        .iter()
        .zip(examples)
        .map(|(p, example)| crate::help::line(p.name(), p.form(), p.meaning(), example))
        .collect();
    let title = "Contact lines (inside object NAME; each the object property of the same name: set, add, tracks \
                 and scripts change them; the layers it is in are its layer lines, the property layers)";
    crate::help::Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// Whether the walking player (in `default`, colliding with all) collides
/// with `object` built with layers `layers`: its `collides-with` line, if
/// any, has `default` (or `all`). `names` are the scene's layer names.
pub fn meets_player(object: &super::SceneFileObject, layers: Layers, names: &[String]) -> bool {
    let mask = object.properties.iter().find_map(|p| match &p.value {
        Property::Collide { prop: crate::control::command::ObjectValue::CollidesWith, value: Value::Name(words) } => {
            Some(mask_bits(names, &words.split_whitespace().map(String::from).collect::<Vec<_>>()))
        }
        _ => None,
    });
    layers != 0 && mask.unwrap_or(ALL_LAYERS) & DEFAULT_LAYER != 0
}

/// The layer names a contact line (`collides-with`, `touched-by`) names, as written.
fn mask_names(p: &Property) -> Option<Vec<String>> {
    match p {
        Property::Collide { prop, value: Value::Name(words) } if takes_layers(*prop) => {
            Some(words.split_whitespace().map(String::from).collect())
        }
        _ => None,
    }
}

/// The bits of `wanted` among `names` (from [`SceneFile::layer_names`]);
/// `default` is [`DEFAULT_LAYER`]; unknown names add nothing.
pub fn layer_bits(names: &[String], wanted: &[String]) -> Layers {
    let bit = |w: &String| match names.iter().position(|n| n.eq_ignore_ascii_case(w)) {
        Some(i) => 1 << i,
        None if w.eq_ignore_ascii_case("default") => DEFAULT_LAYER,
        None => 0,
    };
    wanted.iter().fold(0, |bits, w| bits | bit(w))
}

/// A mask's bits from its words: `all` is every layer, `none` (or nothing) no layer, else as [`layer_bits`].
pub fn mask_bits(names: &[String], wanted: &[String]) -> Layers {
    if wanted.iter().any(|w| w.eq_ignore_ascii_case("all")) {
        return ALL_LAYERS;
    }
    layer_bits(names, wanted)
}

/// The names of the layers in `bits`, in bit order (`default` last), as `names` spells them.
pub fn layer_names_of(names: &[String], bits: Layers) -> Vec<String> {
    let named = names.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, n)| n.clone());
    named.chain((bits & DEFAULT_LAYER != 0).then(|| "default".to_string())).collect()
}

/// A layer word no object can be in: not a name the scene uses, `default`, or (for a mask) `all`/`none`.
pub fn unknown_layer(names: &[String], word: &str, mask: bool) -> bool {
    let special: &[&str] = if mask { &["default", "all", "none"] } else { &["default"] };
    !special.iter().any(|s| s.eq_ignore_ascii_case(word)) && !names.iter().any(|n| n.eq_ignore_ascii_case(word))
}

/// Camera `c`'s drawing settings; `names` are the scene's layer names.
pub fn view(c: &SceneFileCamera, names: &[String]) -> CameraView {
    let mut v = CameraView {
        projection: PROJECTION,
        ortho_size: ORTHO_SIZE,
        near: NEAR,
        far: FAR,
        viewport: Viewport::FULL,
        show: false,
        order: 0,
        hide: Vec::new(),
        hide_bits: 0,
    };
    for p in &c.properties {
        match &p.value {
            CameraProp::Projection(k) => v.projection = *k,
            CameraProp::OrthoSize(s) => v.ortho_size = *s,
            CameraProp::Near(n) => v.near = *n,
            CameraProp::Far(f) => v.far = *f,
            CameraProp::Viewport(a) => v.viewport = *a,
            CameraProp::Show(on) => v.show = *on,
            CameraProp::Order(o) => v.order = *o,
            CameraProp::Hide(list) => v.hide = list.clone(),
            _ => {}
        }
    }
    v.hide_bits = layer_bits(names, &v.hide);
    v
}

/// The checks across these lines: too many layer names, a camera hiding a
/// layer no object has, near not below far, ortho-size on a perspective
/// camera. (line, problem, error).
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let lines = || scene_file.objects.iter().flat_map(|o| &o.properties);
    let layer_lines = lines().filter_map(|p| match &p.value {
        Property::Layer(list) => Some((p.line, list.clone(), false)),
        _ => None,
    });
    let mask_lines = lines().filter_map(|p| mask_names(&p.value).map(|list| (p.line, list, true)));
    // The names objects are in (a mask naming another one meets nothing).
    // Placed pieces bring their own layer lines: with them, masks aren't checked here.
    let pieces = lines().any(|p| matches!(p.value, Property::Use(_) | Property::Override { .. }));
    let mut inside: Vec<String> = Vec::new();
    for (line, list, mask) in layer_lines.chain(mask_lines) {
        for n in list {
            if !mask {
                inside.push(n.clone());
            } else if !pieces && unknown_layer(&inside, &n, true) {
                let what = format!("'{n}' is a layer no object is in, so this mask never meets it");
                let fix = "write a name from an object's layer line, default, all or none";
                found.push((line, bad("unknown_layer", what, fix), false));
            }
            let special = ["default", "all", "none"].iter().any(|s| s.eq_ignore_ascii_case(&n));
            if !special && !seen.iter().any(|k| k.eq_ignore_ascii_case(&n)) {
                seen.push(n.clone());
                if seen.len() == MAX_LAYERS + 1 {
                    let what = format!("'{n}' is a {}th layer name, but a scene can have {MAX_LAYERS}", seen.len());
                    found.push((line, bad("too_many_layers", what, "reuse a layer name"), true));
                }
            }
        }
    }
    let names = scene_file.layer_names();
    for c in &scene_file.cameras {
        let line = |k: &str| c.properties.iter().find(|p| p.value.keyword() == k);
        let v = view(c, &names);
        if let Some(hide) = line("hide") {
            for n in v.hide.iter().filter(|n| unknown_layer(&inside, n, false)) {
                let what = format!("camera '{}' hides layer '{n}', but no object has that layer", c.name);
                let fix = "write a name from an object's layer line, or add it to one";
                found.push((hide.line, bad("unknown_layer", what, fix), false));
            }
        }
        for p in &c.properties {
            if let CameraProp::Rig(RigValue::CollidesWith, Value::Name(words)) = &p.value {
                let unknown = words.split_whitespace().filter(|n| !pieces && unknown_layer(&inside, n, true));
                found.extend(unknown.map(|n| (p.line, unknown_mask_layer(&c.name, n, &inside), false)));
            }
        }
        if v.near >= v.far {
            let at = line("far").or(line("near")).map_or(c.line, |p| p.line);
            let what = format!("camera '{}' draws from {} m to {} m: near must be below far", c.name, v.near, v.far);
            found.push((at, bad("out_of_range", what, "make near smaller than far"), true));
        }
        if let Some(size) = line("ortho-size").filter(|_| v.projection != Projection::Orthographic) {
            let what = format!("camera '{}' is not orthographic, so it doesn't use its ortho-size line", c.name);
            found.push((size.line, bad("unused_camera_line", what, "add 'projection orthographic' or drop it"), false));
        }
    }
    found
}

/// The names objects' `layer` lines put them in (not names only a mask uses).
pub(super) fn names_inside(scene_file: &SceneFile) -> Vec<String> {
    let lines = scene_file.objects.iter().flat_map(|o| &o.properties);
    lines.filter_map(|p| if let Property::Layer(l) = &p.value { Some(l.clone()) } else { None }).flatten().collect()
}

/// Camera `camera`'s `collides-with` names `word`, which no object is in
/// (`inside`: the names they are in), with the nearest name it may mean.
pub(super) fn unknown_mask_layer(camera: &str, word: &str, inside: &[String]) -> Bad {
    let what = format!("camera '{camera}' collides with layer '{word}', but no object is in it, so it never meets it");
    let known = inside.iter().map(String::as_str).chain(["default", "all", "none"]);
    let near = crate::script::did_you_mean(word, known);
    bad("unknown_layer", what, format!("write a name from an object's layer line, default, all or none{near}"))
}
