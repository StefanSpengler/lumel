//! Particle lines in scene files: their `lumel help scene` table (from the
//! property list, so the two never disagree) and the checks across an
//! object's particle lines (each line's own value is checked by the
//! property table when it is read): particle lines with no `particles`
//! line, a life or speed written high before low, and more particles than
//! a frame should draw.

use super::values::{bad, Bad};
use super::{Property, SceneFile, SceneFileObject};
use crate::control::command::{ObjectValue, Value};
use crate::control::object_value::PARTICLE_PROPERTIES;
use crate::help::{line, Section};

/// Past this many particles at once in a whole scene, `check` warns.
pub const MANY_PARTICLES: f32 = 200_000.0;

/// An example of each particle line, in `PARTICLE_PROPERTIES` order.
const EXAMPLES: [&str; 23] = [
    "particles on",
    "particle-rate 40",
    "particle-burst 30",
    "particle-life 1 2.5",
    "particle-speed 0.5 1.5",
    "particle-direction 0 1 0",
    "particle-spread 25",
    "particle-gravity 0 -9.81 0",
    "particle-drag 1.5",
    "particle-size 0.2 0.6 0.9 1.2",
    "particle-color 1 0.6 0.2",
    "particle-color-end 0.3 0.3 0.3",
    "particle-brightness 8",
    "particle-lit 1",
    "particle-opacity 0 0.6 0.4 0",
    "particle-blend 1",
    "particle-area 2 0 2",
    "particle-area-shape ball",
    "particle-space local",
    "particle-max 2000",
    "particle-seed 7",
    "particle-stretch 0.04",
    "particle-soft 0.5",
];

/// The particle lines of `lumel help scene`.
pub fn help() -> Section {
    let lines: Vec<crate::help::Line> = PARTICLE_PROPERTIES
        .iter()
        .zip(EXAMPLES)
        .map(|(p, example)| line(p.name(), p.form(), p.meaning(), example))
        .collect();
    let title = "Particle lines (inside object NAME, after its light lines; each the object property of the same \
                 name: set, add, tracks and scripts change them; a burst from a rule: set object NAME particles \
                 burst, from a script: obj.particles = \"burst\")";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// The value of `object`'s particle line `prop` and its line, if it has one.
fn line_of(object: &SceneFileObject, prop: ObjectValue) -> Option<(usize, &Value)> {
    object.properties.iter().find_map(|p| match &p.value {
        Property::Particle { prop: q, value } if *q == prop => Some((p.line, value)),
        _ => None,
    })
}

/// Every particle problem in the file: (line, problem, is it an error).
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    let mut most = 0.0;
    for object in &scene_file.objects {
        let name = &object.name;
        let kind = line_of(object, ObjectValue::Particles).map(|(_, v)| v);
        if kind.map_or(true, |k| k == &Value::Name("none".into())) {
            let other = object
                .properties
                .iter()
                .find(|p| matches!(p.value, Property::Particle { prop, .. } if prop != ObjectValue::Particles));
            if let Some(p) = other {
                let what =
                    format!("'{name}' has a {} line but no particles line, so it does nothing", p.value.keyword());
                found.push((p.line, bad("unused_particle_line", what, "add 'particles on' (or off) above it"), false));
            }
            continue;
        }
        for prop in [ObjectValue::ParticleLife, ObjectValue::ParticleSpeed] {
            if let Some((line, Value::Numbers([lo, hi, ..]))) = line_of(object, prop) {
                if lo > hi {
                    let what = format!("'{name}' has {} {lo} {hi}: the first is the smallest", prop.name());
                    found.push((line, bad("out_of_range", what, format!("write {} {hi} {lo}", prop.name())), true));
                }
            }
        }
        let max = match line_of(object, ObjectValue::ParticleMax) {
            Some((_, Value::Numbers([n, ..]))) => *n,
            _ => crate::particles::Emitter::default().max as f32,
        };
        most += max;
        if most > MANY_PARTICLES && most - max <= MANY_PARTICLES {
            let what = format!(
                "'{name}' brings the scene's particle-max total to {most}: past {MANY_PARTICLES} a frame may \
                 slow down (each is drawn every frame)"
            );
            found.push((object.line, bad("many_particles", what, "lower particle-max where it matters least"), false));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::scene_file::parse;

    const FIRE: &str = "lumel scene 1\n\nobject fire\n  shape box\n  particles on\n  particle-rate 40\n  \
                        particle-life 1 2\n  particle-size 0.2 0.5 0.5 0\n  particle-color 1 0.6 0.2\n  \
                        particle-blend 1\n  particle-space local\n";

    fn kinds(text: &str) -> Vec<(&'static str, bool)> {
        parse(text).1.iter().map(|p| (p.kind, p.error)).collect()
    }

    #[test]
    fn particle_lines_read_and_save_back_the_same() {
        let (file, problems) = parse(FIRE);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(file.to_text(), FIRE);
        // Written anywhere in the object, they are saved last, in the fixed order.
        let messy = "lumel scene 1\n\nobject f\n  particle-rate 5\n  light point\n  particles off\n  shape box\n";
        assert_eq!(
            parse(messy).0.to_text(),
            "lumel scene 1\n\nobject f\n  shape box\n  light point\n  particles off\n  particle-rate 5\n"
        );
    }

    #[test]
    fn every_particle_problem_names_its_line_and_kind() {
        let one = |lines: &str| kinds(&format!("lumel scene 1\nobject a\n  at 0 1 0\n{lines}"));
        assert_eq!(one("  particle-rate 4\n"), [("unused_particle_line", false)], "no particles line");
        assert_eq!(one("  particles none\n  particle-rate 4\n"), [("unused_particle_line", false)]);
        assert_eq!(one("  particles on\n  particle-life 3 1\n"), [("out_of_range", true)], "high before low");
        assert_eq!(one("  particles on\n  particle-life -1 1\n"), [("out_of_range", true)], "no negative life");
        assert_eq!(one("  particles on\n  particle-max 0\n"), [("out_of_range", true)], "a max above 0");
        assert_eq!(one("  particles on\n  particle-rate nan\n"), [("syntax", true)], "numbers only");
        let dropped = [("does_nothing", false), ("syntax", true)];
        assert_eq!(one("  particles fire\n"), dropped, "on, off, burst or none; the line is dropped");
        assert_eq!(one("  particles burst\n  particle-burst 20\n"), []);
        let many: String = (0..3).map(|i| format!("object p{i}\n  particles on\n  particle-max 90000\n")).collect();
        assert_eq!(kinds(&format!("lumel scene 1\n{many}")), [("many_particles", false)]);
    }
}
