//! A camera's film properties: exposure, tone curve, white balance, auto
//! exposure and bloom ([`crate::render::Film`]), as [`FilmValue`]s inside
//! [`CameraValue::Film`]. This is the one list of them: a camera block's
//! lines (`exposure 1.5`), `set camera` and `add camera` with their blends,
//! a track's camera keys, `expect camera`, scripts' commands, `check` and
//! `lumel help scene` all read it. Values are written as the files write
//! them (stops, Kelvin, on/off, a curve's name).
//!
//! # How to add a film property
//!
//! A [`Film`] field (`render::film`) and what the tone pass does with it on
//! both renderers, then a variant here, its row in `INFO` (same order as
//! [`FilmValue::ALL`]) and its arms in [`FilmValue::get`] and [`FilmValue::put`].
//!
//! [`CameraValue::Film`]: super::command::CameraValue::Film

use super::command::{Shape, Value};
use crate::render::{Curve, Film};

/// One of a camera's film properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmValue {
    Exposure,
    Tonemap,
    WhiteBalance,
    Tint,
    AutoExposure,
    ExposureMin,
    ExposureMax,
    AdaptUp,
    AdaptDown,
    MeterTarget,
    Bloom,
    BloomRadius,
}

/// What a property takes and means, for `lumel help scene`.
struct Info {
    name: &'static str,
    shape: Shape,
    form: &'static str,
    meaning: &'static str,
    example: &'static str,
}

const fn n(lo: f32, hi: f32) -> Shape {
    Shape::Numbers { count: 1, lo, hi }
}

const INFO: [Info; 12] = [
    Info {
        name: "exposure",
        shape: n(-16.0, 16.0),
        form: "exposure STOPS",
        meaning: "light times 2^STOPS before the tone curve, -16 to 16 (default 0); with auto exposure, on top of it",
        example: "exposure 1.5",
    },
    Info {
        name: "tonemap",
        shape: Shape::Word(&["neutral", "agx", "aces", "none"]),
        form: "tonemap neutral|agx|aces|none",
        meaning: "the curve that fits any brightness on screen: neutral keeps base colors and hues and takes \
                  highlights to white (default), agx keeps hues best in strong colored light, aces is the \
                  first default (bright colors saturate and shift hue), none clips at white",
        example: "tonemap agx",
    },
    Info {
        name: "white-balance",
        shape: n(1667.0, 25000.0),
        form: "white-balance KELVIN",
        meaning: "the color of light that comes out white, 1667 to 25000 (default 6500: no change); lower turns \
                  the picture bluer, higher warmer",
        example: "white-balance 3200",
    },
    Info {
        name: "tint",
        shape: n(-100.0, 100.0),
        form: "tint N",
        meaning: "white balance across green and magenta, -100 to 100 (default 0); higher turns the picture \
                  more magenta",
        example: "tint 10",
    },
    Info {
        name: "auto-exposure",
        shape: Shape::Switch,
        form: "auto-exposure on|off",
        meaning: "the exposure follows what the camera sees, like eyes getting used to the dark (default off); \
                  the first frame and a shot start adapted",
        example: "auto-exposure on",
    },
    Info {
        name: "exposure-min",
        shape: n(-16.0, 16.0),
        form: "exposure-min STOPS",
        meaning: "the darkest auto exposure goes, -16 to 16, at most exposure-max (default -6)",
        example: "exposure-min -2",
    },
    Info {
        name: "exposure-max",
        shape: n(-16.0, 16.0),
        form: "exposure-max STOPS",
        meaning: "the brightest auto exposure goes, -16 to 16, at least exposure-min (default 6)",
        example: "exposure-max 4",
    },
    Info {
        name: "adapt-up",
        shape: n(0.0, 100.0),
        form: "adapt-up SPEED",
        meaning: "how fast auto exposure brightens (going into the dark), 0 to 100; each second closes \
                  1 - e^-SPEED of the gap (default 3)",
        example: "adapt-up 2",
    },
    Info {
        name: "adapt-down",
        shape: n(0.0, 100.0),
        form: "adapt-down SPEED",
        meaning: "how fast auto exposure darkens (coming out into light), 0 to 100, as adapt-up (default 1)",
        example: "adapt-down 4",
    },
    Info {
        name: "meter-target",
        shape: n(0.01, 1.0),
        form: "meter-target N",
        meaning: "the brightness auto exposure brings the middle of the picture to, 0.01 to 1 (default 0.18: mid gray)",
        example: "meter-target 0.25",
    },
    Info {
        name: "bloom",
        shape: n(0.0, 1.0),
        form: "bloom N",
        meaning: "how much bright light glows into its surroundings, 0 to 1 (default 0.04); the glow keeps the \
                  picture's light, so nothing gets brighter overall; 0 turns it off and costs nothing",
        example: "bloom 0.1",
    },
    Info {
        name: "bloom-radius",
        shape: n(0.0, 1.0),
        form: "bloom-radius N",
        meaning: "how far the glow reaches, 0 to 1 (default 0.75): 0 a tight halo of a few pixels, 1 most of \
                  it out to a tenth of the picture",
        example: "bloom-radius 0.9",
    },
];

impl FilmValue {
    pub const ALL: [FilmValue; 12] = [
        FilmValue::Exposure,
        FilmValue::Tonemap,
        FilmValue::WhiteBalance,
        FilmValue::Tint,
        FilmValue::AutoExposure,
        FilmValue::ExposureMin,
        FilmValue::ExposureMax,
        FilmValue::AdaptUp,
        FilmValue::AdaptDown,
        FilmValue::MeterTarget,
        FilmValue::Bloom,
        FilmValue::BloomRadius,
    ];

    fn info(self) -> &'static Info {
        &INFO[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<FilmValue> {
        FilmValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    pub fn shape(self) -> Shape {
        self.info().shape
    }

    /// How its line is written, what it means and an example, for `lumel help scene`.
    pub fn help(self) -> (&'static str, &'static str, &'static str) {
        let i = self.info();
        (i.form, i.meaning, i.example)
    }

    /// Its place in [`FilmValue::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// Its value in `film`, in file units.
    pub fn get(self, film: &Film) -> Value {
        let a = &film.auto;
        let num = |v: f32| Value::numbers(&[v]);
        use FilmValue::*;
        match self {
            Exposure => num(film.exposure),
            Tonemap => Value::Name(film.curve.name().into()),
            WhiteBalance => num(film.white_balance),
            Tint => num(film.tint),
            AutoExposure => Value::Switch(a.on),
            ExposureMin => num(a.min),
            ExposureMax => num(a.max),
            AdaptUp => num(a.up),
            AdaptDown => num(a.down),
            MeterTarget => num(a.target),
            Bloom => num(film.bloom),
            BloomRadius => num(film.bloom_radius),
        }
    }

    /// Puts `value` into `film`. A minimum above the maximum (or the other
    /// way round) stays out, as a camera's near and far do; values of the
    /// wrong kind change nothing.
    pub fn put(self, film: &mut Film, value: &Value) {
        let a = &mut film.auto;
        use FilmValue::*;
        match (self, value) {
            (Tonemap, Value::Name(name)) => film.curve = Curve::from_name(name).unwrap_or(film.curve),
            (AutoExposure, Value::Switch(on)) => a.on = *on,
            (_, Value::Numbers(v)) => {
                let v = v[0];
                match self {
                    Exposure => film.exposure = v,
                    WhiteBalance => film.white_balance = v,
                    Tint => film.tint = v,
                    ExposureMin if v <= a.max => a.min = v,
                    ExposureMax if v >= a.min => a.max = v,
                    AdaptUp => a.up = v,
                    AdaptDown => a.down = v,
                    MeterTarget => a.target = v,
                    Bloom => film.bloom = v,
                    BloomRadius => film.bloom_radius = v,
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::command::CameraValue;

    #[test]
    fn every_property_reads_back_what_it_puts() {
        for p in FilmValue::ALL {
            assert_eq!(FilmValue::from_name(p.name()), Some(p));
            let mut film = Film::default();
            let value = match p.shape() {
                Shape::Numbers { lo, hi, .. } => Value::numbers(&[lo + (hi - lo) * 0.25]),
                Shape::Word(words) => Value::Name(words[1].into()),
                Shape::Switch => Value::Switch(true),
                Shape::Name { .. } => unreachable!("no film property takes a name"),
            };
            if p == FilmValue::ExposureMax {
                film.auto.min = -16.0;
            }
            p.put(&mut film, &value);
            assert_eq!(p.get(&film), value, "{}", p.name());
            assert_ne!(film, Film::default(), "{} changes the film", p.name());
            assert_eq!(CameraValue::from_name(p.name()), Some(CameraValue::Film(p)), "a camera property");
        }
    }

    #[test]
    fn the_defaults_are_the_films() {
        let film = Film::default();
        let got: Vec<Value> = FilmValue::ALL.iter().map(|p| p.get(&film)).collect();
        let want = [
            Value::numbers(&[0.0]),
            Value::Name("neutral".into()),
            Value::numbers(&[6500.0]),
            Value::numbers(&[0.0]),
            Value::Switch(false),
            Value::numbers(&[-6.0]),
            Value::numbers(&[6.0]),
            Value::numbers(&[3.0]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.18]),
            Value::numbers(&[0.04]),
            Value::numbers(&[0.75]),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn min_and_max_never_cross() {
        let mut film = Film::default();
        FilmValue::ExposureMin.put(&mut film, &Value::numbers(&[8.0]));
        assert_eq!(film.auto.min, -6.0, "above the max: stays out");
        FilmValue::ExposureMax.put(&mut film, &Value::numbers(&[-7.0]));
        assert_eq!(film.auto.max, 6.0, "below the min: stays out");
        FilmValue::Tonemap.put(&mut film, &Value::Name("NONE".into()));
        assert_eq!(film.curve, Curve::None);
    }
}
