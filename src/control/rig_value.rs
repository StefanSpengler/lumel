//! A camera's building blocks for how it moves, frames, shakes and sees,
//! as [`RigValue`]s inside [`CameraValue::Rig`]. This is the one list of
//! them: a camera block's lines (`smooth-turn 0.2`), `set camera` and `add
//! camera` with their blends, a track's camera keys, `expect camera`,
//! scripts' `get_camera` and `set_camera`, `check` (with "did you mean")
//! and `lumel help scene` all read it. Each is a plain property every game
//! can combine; none is one game's feature. Values are written as the files
//! write them (seconds, metres, degrees, fractions of the screen).
//!
//! # How to add a camera building block
//!
//! A field in [`Tuning`] (`scene_file/tuning.rs`, its default with its
//! reason), what the camera step does with it (`game/cameras.rs` or a file
//! beside it), then a variant here, its row in `INFO` (same order as
//! [`RigValue::ALL`]) and its arms in [`RigValue::get`] and [`RigValue::put`].
//! The default must change nothing: every scene, replay and picture stays
//! the same bits.
//!
//! [`CameraValue::Rig`]: super::command::CameraValue::Rig
//! [`Tuning`]: crate::scene_file::Tuning

use super::command::{CameraValue, Shape, Value, Wrong};
use crate::scene_file::{CameraMode, Rig};

/// One of a camera's building blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigValue {
    SmoothTurn,
    LagMax,
    SmoothLead,
}

/// What a property takes and means, for `lumel help scene` and `check`.
struct Info {
    name: &'static str,
    shape: Shape,
    form: &'static str,
    meaning: &'static str,
    example: &'static str,
    /// Words people try for it (only for "did you mean").
    also: &'static [&'static str],
}

const fn n(count: usize, lo: f32, hi: f32) -> Shape {
    Shape::Numbers { count, lo, hi }
}

const INFO: [Info; 3] = [
    Info {
        name: "smooth-turn",
        shape: n(1, 0.0, 10.0),
        form: "smooth-turn SECONDS",
        meaning: "half-life of the view turning after where it should face (rotation lag), 0 to 10 (default 0: \
                  turns at once)",
        example: "smooth-turn 0.15",
        also: &["rotation-lag", "turn-lag", "rotation-smoothing"],
    },
    Info {
        name: "lag-max",
        shape: n(1, 0.0, 1000.0),
        form: "lag-max METRES",
        meaning: "the farthest smoothing lets the camera trail its target, 0 to 1000 (default 0: no limit)",
        example: "lag-max 1.5",
        also: &["max-lag", "lag-distance"],
    },
    Info {
        name: "smooth-lead",
        shape: n(1, 0.0, 1.0),
        form: "smooth-lead 0..1",
        meaning: "how much smoothing aims ahead by the target's speed, 0 to 1 (default 0); 1 removes the steady \
                  trail of a target moving at an even speed, keeping the ease when it starts and stops",
        example: "smooth-lead 1",
        also: &["lead", "goal-velocity", "predict"],
    },
];

impl RigValue {
    pub const ALL: [RigValue; 3] = [RigValue::SmoothTurn, RigValue::LagMax, RigValue::SmoothLead];

    fn info(self) -> &'static Info {
        &INFO[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<RigValue> {
        RigValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    pub const fn shape(self) -> Shape {
        INFO[self as usize].shape
    }

    /// How its line is written.
    pub fn form(self) -> &'static str {
        self.info().form
    }

    /// How its line is written, what it means and an example, for `lumel help scene`.
    pub fn help(self) -> (&'static str, &'static str, &'static str) {
        let i = self.info();
        (i.form, i.meaning, i.example)
    }

    /// Other words people use for it.
    pub fn also(self) -> &'static [&'static str] {
        self.info().also
    }

    /// Its place in [`RigValue::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether a camera of `mode` uses its line (`check` warns about the rest).
    pub fn used_by(self, mode: CameraMode) -> bool {
        let _ = mode;
        true
    }

    /// Reads its camera line's words (a scene file's line).
    pub fn read_line(self, words: &[&str]) -> Result<Value, Wrong> {
        CameraValue::Rig(self).read(words)
    }

    /// Its camera line's words after the keyword, as a saved scene writes them.
    pub fn text(self, value: &Value) -> String {
        CameraValue::Rig(self).text(value)
    }

    /// Its value on `rig`, in file units.
    pub fn get(self, rig: &Rig) -> Value {
        let t = &rig.tune;
        let num = |v: f32| Value::numbers(&[v]);
        use RigValue::*;
        match self {
            SmoothTurn => num(t.smooth_turn),
            LagMax => num(t.lag_max),
            SmoothLead => num(t.lead),
        }
    }

    /// Puts `value` (already checked against its range) on `rig`; values of
    /// the wrong kind change nothing.
    pub fn put(self, rig: &mut Rig, value: &Value) {
        let t = &mut rig.tune;
        use RigValue::*;
        if let Value::Numbers(v) = value {
            match self {
                SmoothTurn => t.smooth_turn = v[0],
                LagMax => t.lag_max = v[0],
                SmoothLead => t.lead = v[0],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::command::CameraValue;

    #[test]
    fn every_property_reads_back_what_it_puts_and_defaults_change_nothing() {
        let setup = crate::scene_file::parse("lumel scene 1\ncamera c\n  mode orbit\n").0.camera_setup().unwrap();
        let plain = setup.rigs[0].clone();
        for (i, p) in RigValue::ALL.into_iter().enumerate() {
            assert_eq!(p.index(), i, "ALL and INFO in the same order");
            assert_eq!(RigValue::from_name(&p.name().to_uppercase()), Some(p));
            assert!(p.form().starts_with(p.name()), "{}", p.form());
            assert_eq!(CameraValue::from_name(p.name()), Some(CameraValue::Rig(p)), "a camera property");
            let mut rig = plain.clone();
            let value = match p.shape() {
                Shape::Numbers { count, lo, hi } => {
                    Value::numbers(&(0..count).map(|k| lo + (hi - lo) * (0.25 + 0.1 * k as f32)).collect::<Vec<_>>())
                }
                Shape::Word(words) => Value::Name(words[1].into()),
                Shape::Switch => Value::Switch(true),
                Shape::Name { .. } => Value::Name("thing".into()),
            };
            p.put(&mut rig, &value);
            assert_eq!(p.get(&rig), value, "{}", p.name());
            assert_ne!(rig, plain, "{} changes the rig", p.name());
            // The default reads back as itself and puts back to the same rig.
            let mut again = plain.clone();
            p.put(&mut again, &p.get(&plain));
            assert_eq!(again, plain, "{}", p.name());
        }
    }
}
