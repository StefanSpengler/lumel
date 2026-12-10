//! A camera's film properties: exposure, tone curve, white balance, auto
//! exposure, bloom, the colour grade, dithering and the lens ([`crate::render::Film`]), as [`FilmValue`]s inside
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
use crate::render::blur::Source;
use crate::render::taa::Method;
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
    CdlSlope,
    CdlOffset,
    CdlPower,
    Contrast,
    Lift,
    Gamma,
    Gain,
    ShadowsTint,
    MidtonesTint,
    HighlightsTint,
    ShadowsEnd,
    HighlightsStart,
    SplitShadows,
    SplitHighlights,
    SplitBalance,
    Saturation,
    Dither,
    Vignette,
    VignetteSmoothness,
    VignetteRoundness,
    VignetteCenter,
    NaturalVignette,
    ChromaticAberration,
    Grain,
    GrainResponse,
    GrainSize,
    Distortion,
    DistortionTangential,
    DistortionScale,
    Panini,
    PaniniSqueeze,
    AntiAliasing,
    TaaFeedback,
    TaaSharpen,
    DepthOfField,
    FStop,
    FocusDistance,
    Autofocus,
    AutofocusPoint,
    ApertureBlades,
    BladeRotation,
    MaxBlur,
    DofRings,
    ShutterAngle,
    BlurSamples,
    BlurMaxLength,
    BlurSource,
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

/// Red, green and blue.
const fn n3(lo: f32, hi: f32) -> Shape {
    Shape::Numbers { count: 3, lo, hi }
}

const INFO: [Info; 59] = [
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
        meaning: "how much bright light glows into its surroundings, 0 to 1 (default 0: off, costs nothing; \
                  0.04 is a subtle glow); the glow keeps the picture's light, so nothing gets brighter overall",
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
    // The colour grade (`render::grade`): all at their defaults, no grade and no work.
    Info {
        name: "cdl-slope",
        shape: n3(0.0, 4.0),
        form: "cdl-slope R G B",
        meaning: "ASC CDL slope: light times this per channel, first step of the grade, 0 to 4 (default 1 1 1)",
        example: "cdl-slope 1.05 1 0.95",
    },
    Info {
        name: "cdl-offset",
        shape: n3(-1.0, 1.0),
        form: "cdl-offset R G B",
        meaning: "ASC CDL offset: added per channel after the slope, -1 to 1 (default 0 0 0)",
        example: "cdl-offset 0 0 0.005",
    },
    Info {
        name: "cdl-power",
        shape: n3(0.1, 4.0),
        form: "cdl-power R G B",
        meaning: "ASC CDL power: per channel after the offset, 0.1 to 4 (default 1 1 1)",
        example: "cdl-power 1 1 1.1",
    },
    Info {
        name: "contrast",
        shape: n(0.0, 2.0),
        form: "contrast N",
        meaning: "spreads light away from mid gray (0.18) in stops, 0 to 2 (default 1: none; 0 flat gray)",
        example: "contrast 1.2",
    },
    Info {
        name: "lift",
        shape: n3(-1.0, 1.0),
        form: "lift R G B",
        meaning: "raises (or lowers) the blacks per channel, leaving white where it is, -1 to 1 (default 0 0 0)",
        example: "lift 0 0 0.02",
    },
    Info {
        name: "gamma",
        shape: n3(0.1, 4.0),
        form: "gamma R G B",
        meaning: "bends the middle per channel, above 1 brighter, 0.1 to 4 (default 1 1 1)",
        example: "gamma 1 1 1.1",
    },
    Info {
        name: "gain",
        shape: n3(0.0, 4.0),
        form: "gain R G B",
        meaning: "light times this per channel after the lift, 0 to 4 (default 1 1 1)",
        example: "gain 1.1 1 0.9",
    },
    Info {
        name: "shadows-tint",
        shape: n3(0.0, 2.0),
        form: "shadows-tint R G B",
        meaning: "times this per channel in the shadows (fading out by shadows-end), 0 to 2 (default 1 1 1)",
        example: "shadows-tint 0.95 1 1.1",
    },
    Info {
        name: "midtones-tint",
        shape: n3(0.0, 2.0),
        form: "midtones-tint R G B",
        meaning: "times this per channel between the shadows and the highlights, 0 to 2 (default 1 1 1)",
        example: "midtones-tint 1.02 1 0.98",
    },
    Info {
        name: "highlights-tint",
        shape: n3(0.0, 2.0),
        form: "highlights-tint R G B",
        meaning: "times this per channel in the highlights (from highlights-start to 1), 0 to 2 (default 1 1 1)",
        example: "highlights-tint 1.1 1 0.9",
    },
    Info {
        name: "shadows-end",
        shape: n(0.0, 1.0),
        form: "shadows-end N",
        meaning: "the luminance where shadows-tint has faded out, 0 to 1 (default 0.3)",
        example: "shadows-end 0.2",
    },
    Info {
        name: "highlights-start",
        shape: n(0.0, 1.0),
        form: "highlights-start N",
        meaning: "the luminance where highlights-tint starts fading in (fully in at 1), 0 to 1 (default 0.55)",
        example: "highlights-start 0.6",
    },
    Info {
        name: "split-shadows",
        shape: n3(0.0, 1.0),
        form: "split-shadows R G B",
        meaning: "split toning: a colour soft-lit into the shadows, 0 to 1 (default 0.5 0.5 0.5: none)",
        example: "split-shadows 0.4 0.5 0.6",
    },
    Info {
        name: "split-highlights",
        shape: n3(0.0, 1.0),
        form: "split-highlights R G B",
        meaning: "split toning: a colour soft-lit into the highlights, 0 to 1 (default 0.5 0.5 0.5: none)",
        example: "split-highlights 0.6 0.5 0.4",
    },
    Info {
        name: "split-balance",
        shape: n(-100.0, 100.0),
        form: "split-balance N",
        meaning: "where split toning's shadows end and highlights begin, -100 to 100 (default 0; above 0 more \
                  shadows)",
        example: "split-balance 20",
    },
    Info {
        name: "saturation",
        shape: n(0.0, 2.0),
        form: "saturation N",
        meaning: "colour away from (above 1) or towards gray, last step of the grade, 0 to 2 (default 1)",
        example: "saturation 1.15",
    },
    Info {
        name: "dither",
        shape: n(0.0, 4.0),
        form: "dither LEVELS",
        meaning: "noise in a fixed pattern added before rounding to 8 bits, so smooth skies and dark fog don't \
                  band, 0 to 4 levels of 255 (default 0: off; 1.5 is a good amount); black and white stay exact",
        example: "dither 1.5",
    },
    // The lens (`render::lens`): all at their defaults, none of it and no work.
    Info {
        name: "vignette",
        shape: n(0.0, 1.0),
        form: "vignette N",
        meaning: "darkens towards the corners, 0 to 1 (default 0: none; 1 black corners)",
        example: "vignette 0.25",
    },
    Info {
        name: "vignette-smoothness",
        shape: n(0.01, 1.0),
        form: "vignette-smoothness N",
        meaning: "how far in from the corners the vignette starts, 0.01 to 1 (default 0.4; 1 from the middle)",
        example: "vignette-smoothness 0.6",
    },
    Info {
        name: "vignette-roundness",
        shape: n(0.0, 1.0),
        form: "vignette-roundness N",
        meaning: "the vignette's shape, 0 to 1 (default 1: a circle; 0 follows the picture's sides)",
        example: "vignette-roundness 0.5",
    },
    Info {
        name: "vignette-center",
        shape: Shape::Numbers { count: 2, lo: 0.0, hi: 1.0 },
        form: "vignette-center X Y",
        meaning: "where the vignette is centred, 0 to 1 across and down the picture (default 0.5 0.5)",
        example: "vignette-center 0.5 0.45",
    },
    Info {
        name: "natural-vignette",
        shape: Shape::Switch,
        form: "natural-vignette on|off",
        meaning: "a real lens's falloff, cos^4 of the angle off its axis from the field of view (default off)",
        example: "natural-vignette on",
    },
    Info {
        name: "chromatic-aberration",
        shape: n(0.0, 1.0),
        form: "chromatic-aberration N",
        meaning: "red and blue part towards the edges, 0 to 1 (default 0: none; 1 about 9 pixels at the \
                  corners of a 1080p picture)",
        example: "chromatic-aberration 0.3",
    },
    Info {
        name: "grain",
        shape: n(0.0, 1.0),
        form: "grain N",
        meaning: "film grain, new each world step and the same every run, 0 to 1 (default 0: none)",
        example: "grain 0.15",
    },
    Info {
        name: "grain-response",
        shape: n(0.0, 1.0),
        form: "grain-response N",
        meaning: "how much less grain bright parts get, 0 to 1 (default 0.8; 0 the same everywhere)",
        example: "grain-response 0.5",
    },
    Info {
        name: "grain-size",
        shape: n(1.0, 3.0),
        form: "grain-size PIXELS",
        meaning: "the size of a grain, 1 to 3 pixels (default 1)",
        example: "grain-size 1.5",
    },
    Info {
        name: "distortion",
        shape: Shape::Numbers { count: 2, lo: -0.5, hi: 0.5 },
        form: "distortion K1 K2",
        meaning: "radial lens distortion (Brown-Conrady), -0.5 to 0.5 each (default 0 0): below 0 barrel, \
                  above 0 pincushion; K2 bends the far edges more",
        example: "distortion -0.1 0",
    },
    Info {
        name: "distortion-tangential",
        shape: Shape::Numbers { count: 2, lo: -0.1, hi: 0.1 },
        form: "distortion-tangential P1 P2",
        meaning: "a lens set slightly off square to the picture, -0.1 to 0.1 each (default 0 0)",
        example: "distortion-tangential 0.01 0",
    },
    Info {
        name: "distortion-scale",
        shape: n(0.5, 2.0),
        form: "distortion-scale N",
        meaning: "zooms the distorted picture, 0.5 to 2 (default 1; above 1 hides barrel's black corners)",
        example: "distortion-scale 1.1",
    },
    Info {
        name: "panini",
        shape: n(0.0, 1.0),
        form: "panini N",
        meaning: "Panini projection for wide views: things near the sides keep their shape, 0 to 1 (default \
                  0: none; 1 full); vertical lines stay straight",
        example: "panini 0.6",
    },
    Info {
        name: "panini-squeeze",
        shape: n(-1.0, 1.0),
        form: "panini-squeeze N",
        meaning: "straightens horizontal lines at the top and bottom, -1 to 1 (default 0: lines through the \
                  middle stay straight; below 0 shows black corners)",
        example: "panini-squeeze 0.3",
    },
    // Anti-aliasing (`render::taa`); the window's `antialias off` turns every kind off.
    Info {
        name: "anti-aliasing",
        shape: Shape::Word(&["fxaa", "taa", "none"]),
        form: "anti-aliasing fxaa|taa|none",
        meaning: "how edges are smoothed: fxaa one frame at a time (default), taa temporal (jittered frames \
                  blended over time: steadier thin lines, leaves and highlights), none",
        example: "anti-aliasing taa",
    },
    Info {
        name: "taa-feedback",
        shape: n(0.0, 0.98),
        form: "taa-feedback N",
        meaning: "temporal: the history's share of each new frame once settled, 0 to 0.98 (default 0.9); higher \
                  is smoother and slower to follow change",
        example: "taa-feedback 0.94",
    },
    Info {
        name: "taa-sharpen",
        shape: n(0.0, 1.0),
        form: "taa-sharpen N",
        meaning: "temporal: sharpens the blended picture, 0 to 1 (default 0.2; 0 none)",
        example: "taa-sharpen 0.4",
    },
    // Depth of field (`render::dof`): off by default, and then no work.
    Info {
        name: "depth-of-field",
        shape: Shape::Switch,
        form: "depth-of-field on|off",
        meaning: "blurs what is out of focus as a real lens would, from the fov, the sensor, f-stop and focus \
                  (default off); drawn by --d3d12 and --cpu, not by Direct3D 11, which warns once",
        example: "depth-of-field on",
    },
    Info {
        name: "f-stop",
        shape: n(0.7, 64.0),
        form: "f-stop N",
        meaning: "the aperture as a lens's f-number, 0.7 to 64 (default 2.8); lower blurs more",
        example: "f-stop 1.8",
    },
    Info {
        name: "focus-distance",
        shape: n(0.05, 100000.0),
        form: "focus-distance METRES",
        meaning: "how far from the camera things are sharp, 0.05 to 100000 metres (default 10)",
        example: "focus-distance 4.5",
    },
    Info {
        name: "autofocus",
        shape: Shape::Switch,
        form: "autofocus on|off",
        meaning: "focus on whatever is under autofocus-point instead of focus-distance, every frame (default off)",
        example: "autofocus on",
    },
    Info {
        name: "autofocus-point",
        shape: Shape::Numbers { count: 2, lo: 0.0, hi: 1.0 },
        form: "autofocus-point X Y",
        meaning: "where autofocus looks, 0 to 1 across and down the picture (default 0.5 0.5: the middle)",
        example: "autofocus-point 0.5 0.6",
    },
    Info {
        name: "aperture-blades",
        shape: n(0.0, 16.0),
        form: "aperture-blades N",
        meaning: "the aperture's blades, which shape out-of-focus highlights, 3 to 16 (default 0: round)",
        example: "aperture-blades 6",
    },
    Info {
        name: "blade-rotation",
        shape: n(-180.0, 180.0),
        form: "blade-rotation DEGREES",
        meaning: "turns the aperture's shape, -180 to 180 degrees (default 0)",
        example: "blade-rotation 15",
    },
    Info {
        name: "max-blur",
        shape: n(0.0, 0.05),
        form: "max-blur N",
        meaning: "the largest blur radius, as a share of the picture's height, 0 to 0.05 (default 0.015)",
        example: "max-blur 0.02",
    },
    Info {
        name: "dof-rings",
        shape: n(1.0, 5.0),
        form: "dof-rings N",
        meaning: "rings of samples in the blur, 1 to 5 (default 3): more is smoother bokeh and slower",
        example: "dof-rings 4",
    },
    // Motion blur (`render::blur`): off by default (a shutter of 0), and then no work.
    Info {
        name: "shutter-angle",
        shape: n(0.0, 360.0),
        form: "shutter-angle DEGREES",
        meaning: "how long the shutter stays open, as an angle of one frame: moving things smear along their path, \
                  0 to 360 (default 0: off, and no work); 180 is half a frame; drawn by --d3d12 and --cpu, not by \
                  Direct3D 11 or Vulkan, which warn once",
        example: "shutter-angle 180",
    },
    Info {
        name: "blur-samples",
        shape: n(3.0, 33.0),
        form: "blur-samples N",
        meaning: "samples along each smear, 3 to 33, made odd (default 13): more is smoother and slower",
        example: "blur-samples 17",
    },
    Info {
        name: "blur-max-length",
        shape: n(0.0, 0.12),
        form: "blur-max-length N",
        meaning: "the longest smear, as a share of the picture's height, 0 to 0.12 (default 0.06); \
                  longer ones are cut short",
        example: "blur-max-length 0.04",
    },
    Info {
        name: "blur-source",
        shape: Shape::Word(&["both", "camera", "objects"]),
        form: "blur-source both|camera|objects",
        meaning: "whose movement smears: the camera's and the objects' (the default), only what the camera's \
                  movement does to a still world, or only what moves in the world",
        example: "blur-source camera",
    },
];

impl FilmValue {
    pub const ALL: [FilmValue; 59] = [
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
        FilmValue::CdlSlope,
        FilmValue::CdlOffset,
        FilmValue::CdlPower,
        FilmValue::Contrast,
        FilmValue::Lift,
        FilmValue::Gamma,
        FilmValue::Gain,
        FilmValue::ShadowsTint,
        FilmValue::MidtonesTint,
        FilmValue::HighlightsTint,
        FilmValue::ShadowsEnd,
        FilmValue::HighlightsStart,
        FilmValue::SplitShadows,
        FilmValue::SplitHighlights,
        FilmValue::SplitBalance,
        FilmValue::Saturation,
        FilmValue::Dither,
        FilmValue::Vignette,
        FilmValue::VignetteSmoothness,
        FilmValue::VignetteRoundness,
        FilmValue::VignetteCenter,
        FilmValue::NaturalVignette,
        FilmValue::ChromaticAberration,
        FilmValue::Grain,
        FilmValue::GrainResponse,
        FilmValue::GrainSize,
        FilmValue::Distortion,
        FilmValue::DistortionTangential,
        FilmValue::DistortionScale,
        FilmValue::Panini,
        FilmValue::PaniniSqueeze,
        FilmValue::AntiAliasing,
        FilmValue::TaaFeedback,
        FilmValue::TaaSharpen,
        FilmValue::DepthOfField,
        FilmValue::FStop,
        FilmValue::FocusDistance,
        FilmValue::Autofocus,
        FilmValue::AutofocusPoint,
        FilmValue::ApertureBlades,
        FilmValue::BladeRotation,
        FilmValue::MaxBlur,
        FilmValue::DofRings,
        FilmValue::ShutterAngle,
        FilmValue::BlurSamples,
        FilmValue::BlurMaxLength,
        FilmValue::BlurSource,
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
        let g = &film.grade;
        let num = |v: f32| Value::numbers(&[v]);
        let rgb = |v: [f32; 3]| Value::numbers(&v);
        use FilmValue::*;
        match self {
            CdlSlope => rgb(g.slope),
            CdlOffset => rgb(g.offset),
            CdlPower => rgb(g.power),
            Contrast => num(g.contrast),
            Lift => rgb(g.lift),
            Gamma => rgb(g.gamma),
            Gain => rgb(g.gain),
            ShadowsTint => rgb(g.shadows),
            MidtonesTint => rgb(g.midtones),
            HighlightsTint => rgb(g.highlights),
            ShadowsEnd => num(g.shadows_end),
            HighlightsStart => num(g.highlights_start),
            SplitShadows => rgb(g.split_shadows),
            SplitHighlights => rgb(g.split_highlights),
            SplitBalance => num(g.split_balance),
            Saturation => num(g.saturation),
            Dither => num(film.dither),
            Vignette => num(film.lens.vignette),
            VignetteSmoothness => num(film.lens.vignette_smoothness),
            VignetteRoundness => num(film.lens.vignette_roundness),
            VignetteCenter => Value::numbers(&film.lens.vignette_center),
            NaturalVignette => Value::Switch(film.lens.natural_vignette),
            ChromaticAberration => num(film.lens.chromatic_aberration),
            Grain => num(film.lens.grain),
            GrainResponse => num(film.lens.grain_response),
            GrainSize => num(film.lens.grain_size),
            Distortion => Value::numbers(&film.lens.distortion),
            DistortionTangential => Value::numbers(&film.lens.distortion_tangential),
            DistortionScale => num(film.lens.distortion_scale),
            Panini => num(film.lens.panini),
            PaniniSqueeze => num(film.lens.panini_squeeze),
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
            AntiAliasing => Value::Name(film.antialiasing.name().into()),
            TaaFeedback => num(film.taa_feedback),
            TaaSharpen => num(film.taa_sharpen),
            DepthOfField => Value::Switch(film.dof.on),
            FStop => num(film.dof.f_stop),
            FocusDistance => num(film.dof.focus_distance),
            Autofocus => Value::Switch(film.dof.autofocus),
            AutofocusPoint => Value::numbers(&film.dof.autofocus_point),
            ApertureBlades => num(film.dof.blades),
            BladeRotation => num(film.dof.blade_rotation),
            MaxBlur => num(film.dof.max_blur),
            DofRings => num(film.dof.rings),
            ShutterAngle => num(film.blur.shutter),
            BlurSamples => num(film.blur.samples),
            BlurMaxLength => num(film.blur.max_length),
            BlurSource => Value::Name(film.blur.source.name().into()),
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
            (AntiAliasing, Value::Name(name)) => {
                film.antialiasing = Method::from_name(name).unwrap_or(film.antialiasing)
            }
            (BlurSource, Value::Name(name)) => film.blur.source = Source::from_name(name).unwrap_or(film.blur.source),
            (AutoExposure, Value::Switch(on)) => a.on = *on,
            (NaturalVignette, Value::Switch(on)) => film.lens.natural_vignette = *on,
            (DepthOfField, Value::Switch(on)) => film.dof.on = *on,
            (Autofocus, Value::Switch(on)) => film.dof.autofocus = *on,
            (_, Value::Numbers(n)) => {
                let (v, two, rgb) = (n[0], [n[0], n[1]], [n[0], n[1], n[2]]);
                let g = &mut film.grade;
                let l = &mut film.lens;
                match self {
                    Vignette => l.vignette = v,
                    VignetteSmoothness => l.vignette_smoothness = v,
                    VignetteRoundness => l.vignette_roundness = v,
                    VignetteCenter => l.vignette_center = two,
                    ChromaticAberration => l.chromatic_aberration = v,
                    Grain => l.grain = v,
                    GrainResponse => l.grain_response = v,
                    GrainSize => l.grain_size = v,
                    Distortion => l.distortion = two,
                    DistortionTangential => l.distortion_tangential = two,
                    DistortionScale => l.distortion_scale = v,
                    Panini => l.panini = v,
                    PaniniSqueeze => l.panini_squeeze = v,
                    CdlSlope => g.slope = rgb,
                    CdlOffset => g.offset = rgb,
                    CdlPower => g.power = rgb,
                    Contrast => g.contrast = v,
                    Lift => g.lift = rgb,
                    Gamma => g.gamma = rgb,
                    Gain => g.gain = rgb,
                    ShadowsTint => g.shadows = rgb,
                    MidtonesTint => g.midtones = rgb,
                    HighlightsTint => g.highlights = rgb,
                    ShadowsEnd => g.shadows_end = v,
                    HighlightsStart => g.highlights_start = v,
                    SplitShadows => g.split_shadows = rgb,
                    SplitHighlights => g.split_highlights = rgb,
                    SplitBalance => g.split_balance = v,
                    Saturation => g.saturation = v,
                    Dither => film.dither = v,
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
                    TaaFeedback => film.taa_feedback = v,
                    TaaSharpen => film.taa_sharpen = v,
                    FStop => film.dof.f_stop = v,
                    FocusDistance => film.dof.focus_distance = v,
                    AutofocusPoint => film.dof.autofocus_point = two,
                    ApertureBlades => film.dof.blades = v,
                    BladeRotation => film.dof.blade_rotation = v,
                    MaxBlur => film.dof.max_blur = v,
                    DofRings => film.dof.rings = v,
                    ShutterAngle => film.blur.shutter = v,
                    BlurSamples => film.blur.samples = v,
                    BlurMaxLength => film.blur.max_length = v,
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
            Value::numbers(&[0.0]),
            Value::numbers(&[0.75]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[0.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[1.0; 3]),
            Value::numbers(&[0.3]),
            Value::numbers(&[0.55]),
            Value::numbers(&[0.5; 3]),
            Value::numbers(&[0.5; 3]),
            Value::numbers(&[0.0]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.4]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.5, 0.5]),
            Value::Switch(false),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.8]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.0, 0.0]),
            Value::numbers(&[0.0, 0.0]),
            Value::numbers(&[1.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.0]),
            Value::Name("fxaa".into()),
            Value::numbers(&[0.9]),
            Value::numbers(&[0.2]),
            Value::Switch(false),
            Value::numbers(&[2.8]),
            Value::numbers(&[10.0]),
            Value::Switch(false),
            Value::numbers(&[0.5, 0.5]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[0.015]),
            Value::numbers(&[3.0]),
            Value::numbers(&[0.0]),
            Value::numbers(&[13.0]),
            Value::numbers(&[0.06]),
            Value::Name("both".into()),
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
