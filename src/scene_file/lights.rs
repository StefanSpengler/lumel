//! The checks across an object's light lines and across the file's lights
//! (each line's own value is checked by the property table when it is
//! read): light lines with no `light point|spot` line, a cone whose inner
//! part is wider than its edge, a shadowed spot too wide for its shadow
//! picture, shadows on a point light, and more lights or shadowed spots
//! than the renderers draw.

use super::values::{bad, Bad};
use super::{Property, SceneFile, SceneFileObject};
use crate::control::command::{ObjectValue, Value};
use crate::scene::{MAX_SHADOWED_SPOTS, MAX_SHADOW_CONE, MAX_VIEW_LIGHTS};

/// The value of `object`'s light line `prop` and its line, if it has one.
fn line_of(object: &SceneFileObject, prop: ObjectValue) -> Option<(usize, &Value)> {
    object.properties.iter().find_map(|p| match &p.value {
        Property::Light { prop: q, value } if *q == prop => Some((p.line, value)),
        _ => None,
    })
}

/// Every light problem in the file: (line, problem, is it an error).
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    let (mut lights, mut shadowed) = (0, 0);
    for object in &scene_file.objects {
        let kind = line_of(object, ObjectValue::Light).and_then(|(_, v)| match v {
            Value::Name(k) if k != "none" => Some(k.as_str()),
            _ => None,
        });
        let name = &object.name;
        let Some(kind) = kind else {
            let other = object
                .properties
                .iter()
                .find(|p| matches!(p.value, Property::Light { prop, .. } if prop != ObjectValue::Light));
            if let Some(p) = other {
                let what = format!(
                    "'{name}' has a {} line but no light point or light spot line, so it does nothing",
                    p.value.keyword()
                );
                found.push((
                    p.line,
                    bad("unused_light_line", what, "add 'light point' or 'light spot' above it"),
                    false,
                ));
            }
            continue;
        };
        // A light that starts switched off isn't drawn, so it counts towards neither cap.
        let shines = !matches!(line_of(object, ObjectValue::Shine), Some((_, Value::Switch(false))));
        lights += shines as usize;
        if shines && lights == MAX_VIEW_LIGHTS + 1 {
            let what =
                format!("'{name}' is light {lights}: a view draws at most {MAX_VIEW_LIGHTS}, the first in the file");
            let fix = "fine if they are spread out; otherwise remove lights or put the ones that matter first";
            found.push((object.line, bad("too_many_lights", what, fix), false));
        }
        let cone = line_of(object, ObjectValue::Cone);
        if let Some((line, Value::Numbers([inner, outer, ..]))) = cone {
            if inner > outer {
                let what = format!("'{name}' has cone {inner} {outer}: the full-strength part is wider than the edge");
                found.push((line, bad("out_of_range", what, format!("write cone {outer} {inner}")), true));
            }
        }
        let shadows = matches!(line_of(object, ObjectValue::LightShadows), Some((_, Value::Switch(true))));
        let Some((line, _)) = line_of(object, ObjectValue::LightShadows).filter(|_| shadows) else { continue };
        if kind == "point" {
            let what = format!("'{name}' is a point light, which casts no shadows (only spots do)");
            found.push((line, bad("unused_light_line", what, "make it 'light spot', or drop light-shadows"), false));
            continue;
        }
        let outer = match cone {
            Some((_, Value::Numbers([_, outer, ..]))) => *outer,
            _ => 45.0,
        };
        if outer > MAX_SHADOW_CONE {
            let what = format!(
                "'{name}' casts shadows with a cone edge of {outer} degrees, but at most {MAX_SHADOW_CONE} can"
            );
            let fix = format!("narrow its cone to at most {MAX_SHADOW_CONE}, or turn light-shadows off");
            found.push((line, bad("out_of_range", what, fix), true));
        }
        shadowed += shines as usize;
        if shines && shadowed == MAX_SHADOWED_SPOTS + 1 {
            let what =
                format!("'{name}' is shadowed spot {shadowed}, but at most {MAX_SHADOWED_SPOTS} spots cast shadows");
            found.push((
                line,
                bad("too_many_shadowed_spots", what, "turn light-shadows off on the spots that matter least"),
                true,
            ));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::scene_file::parse;

    const LIGHTS: &str = "lumel scene 1\n\nobject lamp\n  at 2 3 0\n  light point\n  shine off\n  \
        light-color 1 0.8 0.6\n  brightness 40\n  range 8\n\nobject torch\n  shape box\n  light spot\n  \
        aim 0 -1 0.2\n  cone 25 35\n  light-shadows on\n";

    fn kinds(text: &str) -> Vec<(&'static str, bool)> {
        parse(text).1.iter().map(|p| (p.kind, p.error)).collect()
    }

    #[test]
    fn light_lines_read_and_save_back_the_same() {
        let (file, problems) = parse(LIGHTS);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(file.to_text(), LIGHTS);
        // Written anywhere in the object, they are saved last, in the fixed order.
        let messy = "lumel scene 1\n\nobject torch\n  cone 25 35\n  light spot\n  shape box\n";
        assert_eq!(
            parse(messy).0.to_text(),
            "lumel scene 1\n\nobject torch\n  shape box\n  light spot\n  cone 25 35\n"
        );
    }

    #[test]
    fn every_light_problem_names_its_line_and_kind() {
        let one = |lines: &str| kinds(&format!("lumel scene 1\nobject a\n  at 0 1 0\n{lines}"));
        assert_eq!(one("  brightness 4\n"), [("unused_light_line", false)], "no light line");
        assert_eq!(one("  light spot\n  cone 40 30\n"), [("out_of_range", true)], "inner past outer");
        assert_eq!(one("  light spot\n  range -2\n"), [("out_of_range", true)], "negative range");
        assert_eq!(
            one("  light spot\n  cone 30 90\n  light-shadows on\n"),
            [("out_of_range", true)],
            "too wide to shadow"
        );
        assert_eq!(one("  light spot\n  cone 30 89\n  light-shadows on\n"), [], "89 is fine");
        assert_eq!(one("  light point\n  light-shadows on\n"), [("unused_light_line", false)], "points cast none");
        assert_eq!(one("  light torch\n"), [("does_nothing", false), ("syntax", true)], "the line is dropped");
        let spots: String = (0..9).map(|i| format!("object s{i}\n  light spot\n  light-shadows on\n")).collect();
        assert_eq!(kinds(&format!("lumel scene 1\n{spots}")), [("too_many_shadowed_spots", true)]);
        // A spot that starts switched off doesn't take a shadow tile, so nine are fine then.
        let one_off = spots.replacen("light-shadows on\n", "light-shadows on\n  shine off\n", 1);
        assert_eq!(kinds(&format!("lumel scene 1\n{one_off}")), []);
        let many: String = (0..257).map(|i| format!("object l{i}\n  light point\n")).collect();
        assert_eq!(kinds(&format!("lumel scene 1\n{many}")), [("too_many_lights", false)]);
    }
}
