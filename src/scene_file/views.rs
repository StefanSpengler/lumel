//! How and where a scene's cameras draw: the lens lines (`projection`,
//! `ortho-size`, `near`, `far`), the screen lines (`viewport`, `show`,
//! `order`) and layers (objects' `layer`, cameras' `hide`). This file owns
//! the scene's layer names and their bits, the checks across these lines,
//! and their defaults in a [`super::Rig`] ([`CameraView`]).

use super::camera::{CameraProp, SceneFileCamera};
use super::values::{bad, Bad};
use super::{Property, SceneFile};
use crate::camera::{Projection, Viewport};
use crate::scene::{Layers, MAX_LAYERS};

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
    /// spelling), in file order: name `i` is bit `i`. At most [`MAX_LAYERS`].
    pub fn layer_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for p in self.objects.iter().flat_map(|o| &o.properties) {
            if let Property::Layer(list) = &p.value {
                for n in list {
                    if names.len() < MAX_LAYERS && !names.iter().any(|k| k.eq_ignore_ascii_case(n)) {
                        names.push(n.clone());
                    }
                }
            }
        }
        names
    }
}

/// The bits of `wanted` among `names` (from [`SceneFile::layer_names`]); unknown names add nothing.
pub fn layer_bits(names: &[String], wanted: &[String]) -> Layers {
    let bit = |w: &String| names.iter().position(|n| n.eq_ignore_ascii_case(w)).map_or(0, |i| 1 << i);
    wanted.iter().fold(0, |bits, w| bits | bit(w))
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
    let mut seen: Vec<&str> = Vec::new();
    for p in scene_file.objects.iter().flat_map(|o| &o.properties) {
        let Property::Layer(list) = &p.value else { continue };
        for n in list {
            if !seen.iter().any(|k| k.eq_ignore_ascii_case(n)) {
                seen.push(n);
                if seen.len() == MAX_LAYERS + 1 {
                    let what = format!("'{n}' is a {}th layer name, but a scene can have {MAX_LAYERS}", seen.len());
                    found.push((p.line, bad("too_many_layers", what, "reuse a layer name"), true));
                }
            }
        }
    }
    let names = scene_file.layer_names();
    for c in &scene_file.cameras {
        let line = |k: &str| c.properties.iter().find(|p| p.value.keyword() == k);
        let v = view(c, &names);
        if let Some(hide) = line("hide") {
            for n in v.hide.iter().filter(|n| layer_bits(&names, std::slice::from_ref(n)) == 0) {
                let what = format!("camera '{}' hides layer '{n}', but no object has that layer", c.name);
                let fix = "write a name from an object's layer line, or add it to one";
                found.push((hide.line, bad("unknown_layer", what, fix), false));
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
