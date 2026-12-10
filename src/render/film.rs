//! How a camera's picture turns light into colors ([`Film`]): exposure in
//! stops, the tone curve, white balance (Kelvin and tint), opt-in auto
//! exposure, bloom and the colour grade (`grade`). The tone map pass (`tone`) reads it; scene files set it on a
//! camera (`control::film_value` is the one list of its lines).
//!
//! Exposure and white balance fold into one 3x3 matrix, worked out once a
//! frame on the CPU ([`Film::matrix`]) and used by both renderers. White
//! balance: the color of light that should come out white. Its Kelvin gives a
//! point on the Planckian locus (Kim et al.'s cubic spline, 1667 K to 25000
//! K), `tint` moves it across the locus (positive: greener light, so a more
//! magenta picture), then a von Kries adaptation with the Bradford matrix
//! takes that white to the white of 6500 K. At 6500 K and tint 0 the matrix is
//! the identity, and with exposure 0 it is left out, so the default changes
//! no pixel.
//!
//! Pre-exposure ([`Film::pre_stops`]): the renderers store light already
//! times whole stops of the exposure, so light far past the largest half
//! float (65504; real sunlight is about 100,000 lux) still fits when the
//! film brings it down; the matrix then does only the rest
//! ([`Film::matrix_after`]).

/// The curve that squeezes any brightness into 0..1 (`curves` has the
/// formulas and their sources). Its number is the card's `tone_curve`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Curve {
    /// Khronos PBR Neutral: base colors 0.08 to 0.8 under white light stay as
    /// they are, highlights go towards white without a hue shift.
    #[default]
    Neutral,
    /// AgX (Blender's, as Filament ports it): keeps hues best; bright colors go to white smoothly.
    Agx,
    /// Krzysztof Narkowicz's ACES fit, the first default: rolls highlights
    /// off softly; bright colors saturate and shift hue.
    Aces,
    /// Clamp only: what is above 1 is white.
    None,
}

impl Curve {
    pub const ALL: [Curve; 4] = [Curve::Neutral, Curve::Agx, Curve::Aces, Curve::None];

    pub fn name(self) -> &'static str {
        ["neutral", "agx", "aces", "none"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Curve> {
        Curve::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(name))
    }
}

/// Auto exposure's settings (`tone::Meter` does the measuring).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auto {
    pub on: bool,
    /// Stops it may go down and up to.
    pub min: f32,
    pub max: f32,
    /// Stops per second when brightening (going into the dark) and darkening.
    pub up: f32,
    pub down: f32,
    /// What the metered light becomes (0.18: mid gray).
    pub target: f32,
}

impl Default for Auto {
    fn default() -> Self {
        Auto { on: false, min: -6.0, max: 6.0, up: 3.0, down: 1.0, target: 0.18 }
    }
}

use super::grade::Grade;
use super::lens::Lens;

/// A camera's exposure, tone curve, white balance, bloom and colour grade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Film {
    /// Stops: light times 2^exposure before the curve (with auto exposure, on top of it).
    pub exposure: f32,
    pub curve: Curve,
    /// Kelvin of the light that comes out white.
    pub white_balance: f32,
    /// Across the locus, -100 to 100 (1 = 1/3000 in CIE 1960 uv).
    pub tint: f32,
    pub auto: Auto,
    /// How much of the glow (`bloom`) is mixed into the light, 0 to 1; 0 skips it.
    pub bloom: f32,
    /// How far the glow reaches, 0 to 1: the share each level hands to the wider one below it.
    pub bloom_radius: f32,
    /// The colour grade between the matrix and the curve (`grade`); the default is none.
    pub grade: Grade,
    /// Levels (of 255) of triangle noise added before rounding to 8 bits, 0 to 4; 0 (the default) is none.
    /// Off by default: FXAA reads the 8-bit picture after it and would smooth some of the noise.
    pub dither: f32,
    /// Vignetting, chromatic aberration, grain, distortion and Panini (`lens`); the default is none.
    pub lens: Lens,
    /// How edges are smoothed (`taa`): FXAA (the default), temporal or none.
    pub antialiasing: super::taa::Method,
    /// Temporal: the history's share once it has settled, 0 to 0.98.
    pub taa_feedback: f32,
    /// Temporal: how much the resolved picture is sharpened, 0 to 1.
    pub taa_sharpen: f32,
    /// Depth of field (`dof`); off by default.
    pub dof: super::dof::Dof,
    /// Motion blur (`blur`); off by default (`shutter` 0).
    pub blur: super::blur::Blur,
}

/// White balance that changes nothing.
pub const NEUTRAL_KELVIN: f32 = 6500.0;

impl Default for Film {
    fn default() -> Self {
        Film {
            exposure: 0.0,
            curve: Curve::Neutral,
            white_balance: NEUTRAL_KELVIN,
            tint: 0.0,
            auto: Auto::default(),
            bloom: 0.0,
            bloom_radius: 0.75,
            grade: Grade::default(),
            dither: 0.0,
            lens: Lens::default(),
            antialiasing: Default::default(),
            taa_feedback: 0.9,
            taa_sharpen: 0.2,
            dof: Default::default(),
            blur: Default::default(),
        }
    }
}

/// A 3x3 matrix, row by row (output channel = row . input).
pub type Matrix = [[f32; 3]; 3];

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl Film {
    /// White balance times 2^exposure, applied to linear light before the
    /// curve; `None` when it is the identity (the pass then skips it).
    pub fn matrix(&self) -> Option<Matrix> {
        self.matrix_after(0)
    }

    /// The pre-exposure: the whole stops the light is multiplied by before
    /// it is stored as halves, so light far brighter than 65504 (the
    /// largest half) still fits once the film will bring it down. The
    /// exposure, and with auto exposure the middle of its range, rounded.
    /// Whole stops change no bit: a power of two moves only a float's
    /// exponent, so the stored light, the meter's bins (four a stop) and the
    /// pixels are those of no pre-exposure, only without the overflow.
    /// From the film alone, never from earlier frames, so a frame needs no
    /// history and both renderers agree with nothing read back.
    pub fn pre_stops(&self) -> i32 {
        let auto = if self.auto.on { (self.auto.min + self.auto.max) * 0.5 } else { 0.0 };
        // `as` turns NaN into 0; the clamp keeps 2^stops a normal float.
        (self.exposure + auto).round().clamp(-64.0, 64.0) as i32
    }

    /// 2^[`Film::pre_stops`], exactly.
    pub fn pre_scale(&self) -> f32 {
        f32::from_bits(((127 + self.pre_stops()) as u32) << 23)
    }

    /// [`Film::matrix`] for light already `pre` stops up: times 2^-pre
    /// (exact, so the result is [`Film::matrix`]'s on the pre-exposed light).
    pub fn matrix_after(&self, pre: i32) -> Option<Matrix> {
        let scale = (2f64).powf(self.exposure as f64) * (2f64).powi(-pre);
        let balanced = self.white_balance != NEUTRAL_KELVIN || self.tint != 0.0;
        if !balanced && scale == 1.0 {
            return None;
        }
        let m = if balanced { white_balance(self.white_balance as f64, self.tint as f64) } else { identity64() };
        Some(m.map(|row| row.map(|v| (v * scale) as f32)))
    }
}

type M64 = [[f64; 3]; 3];

fn identity64() -> M64 {
    IDENTITY.map(|r| r.map(f64::from))
}

fn mul(a: &M64, b: &M64) -> M64 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn apply(m: &M64, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
}

/// Linear sRGB (D65) to CIE XYZ, and back.
const RGB_TO_XYZ: M64 =
    [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]];
const XYZ_TO_RGB: M64 =
    [[3.2404542, -1.5371385, -0.4985314], [-0.9692660, 1.8760108, 0.0415560], [0.0556434, -0.2040259, 1.0572252]];
/// Bradford's cone response matrix and its inverse.
const BRADFORD: M64 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
const BRADFORD_INV: M64 =
    [[0.9869929, -0.1470543, 0.1599627], [0.4323053, 0.5183603, 0.0492912], [-0.0085287, 0.0400428, 0.9684867]];

/// The point on the Planckian locus for `kelvin` (1667 to 25000), CIE 1931 xy (Kim et al.).
fn locus(kelvin: f64) -> (f64, f64) {
    let t = kelvin.clamp(1667.0, 25000.0);
    let (t1, t2, t3) = (1e3 / t, 1e6 / (t * t), 1e9 / (t * t * t));
    let x = if t <= 4000.0 {
        -0.2661239 * t3 - 0.2343589 * t2 + 0.8776956 * t1 + 0.179910
    } else {
        -3.0258469 * t3 + 2.1070379 * t2 + 0.2226347 * t1 + 0.240390
    };
    let y = if t <= 2222.0 {
        -1.1063814 * x * x * x - 1.34811020 * x * x + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x * x * x - 1.37418593 * x * x + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x * x * x - 5.87338670 * x * x + 3.75112997 * x - 0.37001483
    };
    (x, y)
}

fn xy_to_uv((x, y): (f64, f64)) -> (f64, f64) {
    let d = -2.0 * x + 12.0 * y + 3.0;
    (4.0 * x / d, 6.0 * y / d)
}

fn uv_to_xy((u, v): (f64, f64)) -> (f64, f64) {
    let d = 2.0 * u - 8.0 * v + 4.0;
    (3.0 * u / d, 2.0 * v / d)
}

/// The white of `kelvin` moved `tint` / 3000 across the locus (towards green
/// for positive), as XYZ with Y = 1.
fn white(kelvin: f64, tint: f64) -> [f64; 3] {
    let (u, v) = xy_to_uv(locus(kelvin));
    let (u0, v0) = xy_to_uv(locus(kelvin - 1.0));
    let (u1, v1) = xy_to_uv(locus(kelvin + 1.0));
    let (du, dv) = (u1 - u0, v1 - v0);
    let len = (du * du + dv * dv).sqrt();
    // Across the locus, the side with more v (green).
    let (mut nu, mut nv) = (-dv / len, du / len);
    if nv < 0.0 {
        (nu, nv) = (-nu, -nv);
    }
    let shift = tint / 3000.0;
    let (x, y) = uv_to_xy((u + nu * shift, v + nv * shift));
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Linear sRGB under light of (`kelvin`, `tint`) to linear sRGB with that light white.
fn white_balance(kelvin: f64, tint: f64) -> M64 {
    let from = apply(&BRADFORD, white(kelvin, tint));
    let to = apply(&BRADFORD, white(NEUTRAL_KELVIN as f64, 0.0));
    let scale = [[to[0] / from[0], 0.0, 0.0], [0.0, to[1] / from[1], 0.0], [0.0, 0.0, to[2] / from[2]]];
    mul(&XYZ_TO_RGB, &mul(&BRADFORD_INV, &mul(&scale, &mul(&BRADFORD, &RGB_TO_XYZ))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(m: &Matrix, c: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2])
    }

    #[test]
    fn the_default_changes_nothing() {
        assert_eq!(Film::default().matrix(), None);
        let near = |m: &M64| (0..3).all(|i| (0..3).all(|j| (m[i][j] - identity64()[i][j]).abs() < 1e-6));
        assert!(near(&white_balance(6500.0, 0.0)), "6500 K is white");
    }

    #[test]
    fn exposure_is_stops() {
        let m = Film { exposure: 1.0, ..Film::default() }.matrix().unwrap();
        assert_eq!(rgb(&m, [0.25, 0.5, 1.0]), [0.5, 1.0, 2.0]);
        let m = Film { exposure: -2.0, ..Film::default() }.matrix().unwrap();
        assert_eq!(rgb(&m, [1.0, 1.0, 1.0]), [0.25, 0.25, 0.25]);
    }

    #[test]
    fn the_locus_matches_known_points() {
        // Kim et al.'s spline against the Planckian locus (CIE 15 tables).
        for (k, x, y) in [(2856.0, 0.4476, 0.4074), (5000.0, 0.3451, 0.3516), (6500.0, 0.3135, 0.3236)] {
            let (lx, ly) = locus(k);
            assert!((lx - x).abs() < 2e-3 && (ly - y).abs() < 2e-3, "{k} K: {lx} {ly}");
        }
    }

    #[test]
    fn warm_light_comes_out_white_and_the_picture_turns_blue() {
        // Light of 3000 K, seen with white balance 3000: white.
        let light = apply(&XYZ_TO_RGB, white(3000.0, 0.0)).map(|v| v as f32);
        let m = Film { white_balance: 3000.0, ..Film::default() }.matrix().unwrap();
        let out = rgb(&m, light);
        let white = apply(&XYZ_TO_RGB, white(6500.0, 0.0)).map(|v| v as f32);
        for i in 0..3 {
            assert!((out[i] / out[1] - white[i] / white[1]).abs() < 1e-3, "{out:?} vs {white:?}");
        }
        // A gray seen with a low Kelvin turns blue; with a high one, warm.
        let gray = rgb(&m, [0.5, 0.5, 0.5]);
        assert!(gray[2] > gray[1] && gray[1] > gray[0], "{gray:?}");
        let warm = rgb(&Film { white_balance: 12000.0, ..Film::default() }.matrix().unwrap(), [0.5, 0.5, 0.5]);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "{warm:?}");
    }

    #[test]
    fn tint_moves_between_green_and_magenta() {
        let gray = |tint: f32| rgb(&Film { tint, ..Film::default() }.matrix().unwrap(), [0.5, 0.5, 0.5]);
        let (magenta, green) = (gray(50.0), gray(-50.0));
        assert!(magenta[1] < magenta[0] && magenta[1] < magenta[2], "positive tint: less green {magenta:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "negative tint: more green {green:?}");
    }

    #[test]
    fn curves_have_names() {
        for c in Curve::ALL {
            assert_eq!(Curve::from_name(c.name()), Some(c));
        }
        assert_eq!(Curve::from_name("ACES"), Some(Curve::Aces));
        assert_eq!(Curve::from_name("filmic"), None);
    }
}
