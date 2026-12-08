//! The checks on physics lines across an object (warnings: a line that can
//! do nothing). One line's values are read in `values`.

use super::values::{bad, Bad};
use super::SceneFile;

/// Physics lines that do nothing: a body without a shape, a mass on
/// something that is not a body, bounce or friction on something no body
/// can touch. Each (line, problem, is an error).
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for object in &scene_file.objects {
        let name = &object.name;
        let line_of = |k: &str| object.properties.iter().find(|p| p.value.keyword() == k).map(|p| p.line);
        let body = object.has("body");
        if let (Some(line), false) = (line_of("body"), object.has("shape")) {
            let what = format!("'{name}' is a body but has no shape, so there is nothing to move");
            found.push((line, bad("does_nothing", what, "give it a shape (shape box)"), false));
        }
        if let (Some(line), false) = (line_of("mass"), body) {
            let what = format!("'{name}' has a mass line but is not a body, so nothing weighs it");
            found.push((line, bad("does_nothing", what, "add a body line, or drop the mass line"), false));
        }
        for keyword in ["bounce", "friction"] {
            if let (Some(line), false, None) = (line_of(keyword), body, object.copies_collide_as()) {
                let what = format!("'{name}' is not solid, so no body touches it and its {keyword} does nothing");
                found.push((
                    line,
                    bad("does_nothing", what, format!("drop the {keyword} line, or make it solid")),
                    false,
                ));
            }
        }
    }
    found
}
