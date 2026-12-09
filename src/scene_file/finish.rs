//! Finish lines in scene files (how a surface reflects and glows:
//! `metallic`, `roughness`, ..., and the maps that vary them across it):
//! their `lumel help scene` table (from the property list, so the two never
//! disagree) and the checks across an object's lines: the old `shiny` and
//! `reflect` lines (still read, mapped as `scene::legacy_shiny` and
//! `legacy_reflect` say) with the lines that replace them, and a strength
//! line without the map it scales.

use super::values::{bad, Bad};
use super::{MapKind, Property, SceneFile, SceneFileObject};
use crate::control::command::{ObjectValue, Value};
use crate::control::object_value::MATERIAL_PROPERTIES;
use crate::help::{line, Section};

/// An example of each finish line, in `MATERIAL_PROPERTIES` order, then each map line's.
const EXAMPLES: [&str; 12] = [
    "metallic 1",
    "roughness 0.35",
    "reflectance 0.35",
    "emissive 1 0.55 0.2",
    "emissive-brightness 12",
    "normal-scale 0.8",
    "occlusion-strength 1",
    "cutout 0.5",
    "normal-map bricks-normal.png",
    "occlusion-map bricks-ao.png",
    "metal-rough-map panel-mr.png",
    "emissive-map sign-glow.png",
];

/// What each map line means, in `MapKind::ALL` order.
const MAP_MEANINGS: [&str; 4] = [
    "a tangent-space normal map (OpenGL style, green up) bending the surface's light, placed like texture \
     (by UVs, or projected onto its sides) with its tile; strength: normal-scale",
    "an occlusion map: its red channel darkens the sky's light in creases (1 none, 0 all); strength: \
     occlusion-strength",
    "glTF's metal/rough map: blue times metallic, green times roughness, per pixel",
    "an image times emissive (and emissive-brightness): which parts glow, in what color",
];

/// The finish lines of `lumel help scene`, made once (their text lives as
/// long as the program, so making it on every call would leak it each time).
pub fn help() -> Section {
    static MADE: std::sync::OnceLock<Section> = std::sync::OnceLock::new();
    *MADE.get_or_init(make_help)
}

fn make_help() -> Section {
    let props =
        MATERIAL_PROPERTIES.iter().zip(EXAMPLES).map(|(p, example)| line(p.name(), p.form(), p.meaning(), example));
    let maps = MapKind::ALL.iter().zip(MAP_MEANINGS).zip(&EXAMPLES[MATERIAL_PROPERTIES.len()..]).map(
        |((kind, meaning), example)| {
            let form: &'static str = Box::leak(format!("{} FILE.png", kind.keyword()).into_boxed_str());
            line(kind.keyword(), form, meaning, example)
        },
    );
    let lines: Vec<crate::help::Line> = props.chain(maps).collect();
    let title =
        "Finish lines (inside object NAME, after its color and texture lines: glTF's metal/roughness model; each \
                 number line is the object property of the same name, so set, add, tracks and scripts change it; \
                 the old shiny and reflect lines still read, and check names the lines that replace them)";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// A number as a suggested line writes it: two decimals at most.
fn short(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    format!("{r}")
}

fn has_map(object: &SceneFileObject, kind: MapKind) -> bool {
    object.properties.iter().any(|p| matches!(&p.value, Property::Map { kind: k, .. } if *k == kind))
}

fn look_line(object: &SceneFileObject, prop: ObjectValue) -> Option<(usize, &Value)> {
    object.properties.iter().find_map(|p| match &p.value {
        Property::Look { prop: q, value } if *q == prop => Some((p.line, value)),
        _ => None,
    })
}

/// Every finish problem in the file: (line, problem, is it an error); all warnings.
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for object in &scene_file.objects {
        let name = &object.name;
        let mut reflectance = crate::scene::DEFAULT_FINISH.reflectance;
        for p in &object.properties {
            match p.value {
                Property::Shiny { strength, power } => {
                    let (roughness, refl) = crate::scene::legacy_shiny(strength, power);
                    reflectance = refl;
                    let what = format!(
                        "'{name}' uses the old shiny line: it reads as roughness {} and reflectance {}",
                        short(roughness),
                        short(refl)
                    );
                    let fix = match short(refl) {
                        r if r == short(crate::scene::DEFAULT_FINISH.reflectance) => {
                            format!("write 'roughness {}' instead", short(roughness))
                        }
                        r => format!("write 'roughness {}' and 'reflectance {r}' instead", short(roughness)),
                    };
                    found.push((p.line, bad("old_finish_line", what, fix), false));
                }
                Property::Reflect(amount) => {
                    let refl = reflectance.max(crate::scene::legacy_reflect(amount));
                    let mut what =
                        format!("'{name}' uses the old reflect line: it reads as reflectance {}", short(refl));
                    let fix = if amount > 0.16 {
                        what.push_str(&format!(
                            ": a non-metal reflects at most 16% head-on (more at grazing angles), not {}%",
                            (amount * 100.0).round()
                        ));
                        "write 'reflectance 1', or for a mirror 'metallic 1' with a light color and a low roughness"
                            .into()
                    } else if short(refl) == short(reflectance) {
                        format!("drop it: reflectance is {} without it", short(refl))
                    } else {
                        format!("write 'reflectance {}' instead", short(refl))
                    };
                    found.push((p.line, bad("old_finish_line", what, fix), false));
                }
                _ => {}
            }
        }
        for (prop, kind) in
            [(ObjectValue::NormalScale, MapKind::Normal), (ObjectValue::OcclusionStrength, MapKind::Occlusion)]
        {
            if let Some((at, _)) = look_line(object, prop).filter(|_| !has_map(object, kind)) {
                let what =
                    format!("'{name}' has a {} line but no {} line, so it does nothing", prop.name(), kind.keyword());
                found.push((
                    at,
                    bad("unused_finish_line", what, format!("add a {} line or drop it", kind.keyword())),
                    false,
                ));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::scene_file::parse;

    fn kinds(text: &str) -> Vec<(&'static str, bool)> {
        parse(text).1.iter().map(|p| (p.kind, p.error)).collect()
    }

    const SIGN: &str = "lumel scene 1\n\nobject sign\n  shape box\n  color 0.1 0.1 0.1\n  metallic 0.25\n  \
                        roughness 0.35\n  reflectance 0.6\n  emissive 1 0.55 0.2\n  emissive-brightness 12\n  \
                        normal-scale 0.8\n  occlusion-strength 0.5\n  normal-map n.png\n  occlusion-map ao.png\n  \
                        metal-rough-map mr.png\n  emissive-map e.png\n";

    #[test]
    fn finish_lines_read_and_save_back_the_same() {
        let (file, problems) = parse(SIGN);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(file.to_text(), SIGN);
        // Written anywhere in the object, they are saved after its color and texture lines, in the fixed order.
        let messy = "lumel scene 1\n\nobject s\n  normal-map n.png\n  roughness 0.2\n  shape box\n  metallic 1\n";
        assert_eq!(
            parse(messy).0.to_text(),
            "lumel scene 1\n\nobject s\n  shape box\n  metallic 1\n  roughness 0.2\n  normal-map n.png\n"
        );
    }

    #[test]
    fn the_old_lines_still_read_and_check_names_their_replacements() {
        let (_, problems) = parse("lumel scene 1\nobject a\n  shape box\n  shiny 1 8\n  reflect 0.5\n");
        let kinds: Vec<_> = problems.iter().map(|p| (p.kind, p.error)).collect();
        assert_eq!(kinds, [("old_finish_line", false), ("old_finish_line", false)]);
        assert!(problems[0].fix.contains("'roughness 0.67' instead"), "reflectance stays 0.5: {}", problems[0].fix);
        assert!(problems[1].fix.contains("metallic 1"), "a strong mirror is a metal: {}", problems[1].fix);
        let (_, strong) = parse("lumel scene 1\nobject a\n  shape box\n  shiny 4 8\n");
        assert!(strong[0].fix.contains("'roughness 0.67' and 'reflectance 1'"), "{}", strong[0].fix);
        let (_, low) = parse("lumel scene 1\nobject a\n  shape box\n  reflect 0.09\n");
        assert!(low[0].fix.contains("'reflectance 0.75'"), "sqrt(0.09 / 0.16): {}", low[0].fix);
    }

    #[test]
    fn every_finish_problem_names_its_line_and_kind() {
        let one = |lines: &str| kinds(&format!("lumel scene 1\nobject a\n  shape box\n{lines}"));
        assert_eq!(one("  normal-scale 2\n"), [("unused_finish_line", false)], "no normal map to scale");
        assert_eq!(one("  occlusion-strength 0.5\n"), [("unused_finish_line", false)]);
        assert_eq!(one("  normal-map n.png\n  normal-scale 2\n"), []);
        assert_eq!(one("  roughness 2\n"), [("out_of_range", true)]);
        assert_eq!(one("  emissive 1 1\n"), [("syntax", true)]);
        assert_eq!(one("  normal-map n.jpg\n"), [("syntax", true)], "PNG only");
        assert_eq!(one("  metallic 1\n  roughness 0.3\n  emissive-brightness 50000\n"), []);
    }
}
