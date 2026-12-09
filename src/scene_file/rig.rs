//! A scene's cameras with every default filled in ([`Rig`], [`CameraSetup`]):
//! what the running game needs to move them, with no file details left.
//! The defaults live here, one line each with its reason.

use super::camera::{Blend, BlendCurve, CameraMode, CameraProp, Mouse, SceneFileCamera};
use super::views::{view, CameraView, KEYWORDS as VIEW_KEYWORDS};
use super::{SceneFile, Tuning};
use crate::camera::{Camera, Projection, Viewport};
use crate::control::command::FilmValue;
use crate::math::Vec3;
use crate::render::Film;
use crate::scene::Layers;

/// Behind the player: far enough to see the whole body and some floor ahead.
const ORBIT_DISTANCE: f32 = 4.0;
/// High enough above a top-down camera's target to see a room around it.
const TOP_DOWN_DISTANCE: f32 = 12.0;
/// The pivot at eye height, so a centred orbit looks over the head.
const HEIGHT: f32 = 1.6;
/// An orbit can't look straight up or down (the camera would roll over the pivot).
const ORBIT_PITCH: [f32; 2] = [-DEGREE * 70.0, DEGREE * 70.0];
/// Looking down at a slant, so walls still show which way they face.
const TOP_DOWN_PITCH: f32 = -DEGREE * 60.0;
/// The first-person camera's own limit (`camera::Camera::rotate`).
const FIRST_PERSON_PITCH: [f32; 2] = [-1.5, 1.5];
/// The engine's camera has always seen 60 degrees up and down (about 91 across at 16:9).
const FOV: f32 = DEGREE * 60.0;
/// One degree in radians.
const DEGREE: f32 = std::f32::consts::PI / 180.0;
/// A sphere that also covers the near plane's corners (0.1 m away, 60 degrees: 0.12 m).
const COLLIDE: f32 = 0.2;
/// Research's sample rig: in at once, out over half a second.
const EASE_OUT: f32 = 0.5;
/// Long enough that a post passing behind the player doesn't make the camera pump.
const HOLD: f32 = 0.2;
/// Closer than this to the body's surface, the body is hidden (it would fill the picture).
const FADE_NEAR: f32 = 0.4;

/// What a camera looks at, for a fixed camera.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Point(Vec3),
    /// An object's centre, by name.
    Object(String),
    /// No look line: where its target faces (a camera riding on an object).
    Ahead,
}

/// One camera with every value decided. Angles in radians, times in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    pub name: String,
    pub mode: CameraMode,
    /// The object it follows; `None` follows the player.
    pub target: Option<String>,
    pub at: Vec3,
    pub look: Look,
    pub distance: f32,
    /// The offset from the target (`offset RIGHT UP BACK`, or the old
    /// `shoulder` and `height` lines): metres up from its feet (orbit) or
    /// centre (a fixed camera riding on it), to the right, and back along the ground.
    pub height: f32,
    pub shoulder: f32,
    pub back: f32,
    /// Radians the view turns from where it faces: yaw, pitch, roll.
    pub rotate: Vec3,
    /// The offset and rotation turn with the target object's heading.
    pub turn_with: bool,
    /// A fixed camera with a target and no `at` line: it stands at the target plus the
    /// offset instead of at `at` (looking ahead unless it has a look line).
    pub rides: bool,
    /// The pitch it sets on going live, if any.
    pub pitch: Option<f32>,
    /// Lowest and highest pitch the player can turn to while it is live.
    pub pitch_limits: [f32; 2],
    /// Vertical field of view; wider pictures see more to the sides (Hor+).
    pub fov: f32,
    /// Half-lives of following its target to its right, up and back (turned
    /// with the view's yaw); 0 follows exactly.
    pub smooth: Vec3,
    /// Radius of the sphere swept for walls; 0 never pulls in.
    pub collide: f32,
    pub ease_out: f32,
    pub hold: f32,
    pub fade_near: f32,
    pub priority: i32,
    /// How and where it draws (defaults and reasons in `views`).
    pub projection: Projection,
    /// Orthographic only: the world height it shows.
    pub ortho_size: f32,
    pub near: f32,
    pub far: f32,
    pub viewport: Viewport,
    /// Drawn every frame in its viewport, live or not.
    pub show: bool,
    /// Higher draws on top (ties: the live camera, then file order).
    pub order: i32,
    /// The layer names it hides, as written, and their bits.
    pub hide: Vec<String>,
    pub hide_bits: Layers,
    /// Exposure, tone curve, white balance, auto exposure (defaults: `Film::default`).
    pub film: Film,
    /// How it moves, frames, shakes and sees (defaults and reasons in `tuning`).
    pub tune: Tuning,
}

impl Rig {
    /// `camera` with this rig's lens (projection, ortho-size, near, far, fov-fit, lens-shift) and film.
    pub fn lens(&self, mut camera: Camera) -> Camera {
        (camera.projection, camera.ortho_size, camera.near, camera.far, camera.film) =
            (self.projection, self.ortho_size, self.near, self.far, self.film);
        (camera.fit_width, camera.shift) = (self.tune.fit_width, self.tune.lens_shift);
        // Depth of field measures its blur on the sensor side the fov spans (`render::dof`).
        camera.film.dof.sensor = if self.tune.fit_width { self.tune.sensor[0] } else { self.tune.sensor[1] };
        camera
    }
}

/// Every camera of a scene, the blend rules and the mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraSetup {
    pub rigs: Vec<Rig>,
    /// Blend lines, the default (no names) included, in file order.
    pub blends: Vec<Blend>,
    pub mouse: Mouse,
    /// Its layer names (bit `i` is name `i`).
    pub layers: Vec<String>,
    /// Some camera has a lens, screen or hide line, or some object a layer:
    /// `inspect` then also reports those (scenes without them print what they did).
    pub views: bool,
    /// The tracks, in file order.
    pub tracks: Vec<super::TrackRig>,
    /// The scene uses the camera building blocks (offset, rotate, turn-with,
    /// tracks, commands, bindings): `inspect` then shows their values.
    pub blocks: bool,
    /// The paths cameras ride, in file order (`path.rs`).
    pub paths: Vec<super::Path>,
}

impl CameraSetup {
    /// Seconds to go from camera `from` to camera `to`: the most specific
    /// rule (both names, then one, then the default; the first in the file
    /// of equals), else 0.5.
    pub fn blend_seconds(&self, from: &str, to: &str) -> f32 {
        self.blend_rule(from, to).0
    }

    /// Seconds and curve to go from camera `from` to camera `to` (the rule of [`CameraSetup::blend_seconds`];
    /// with no rule, 0.5 s smooth).
    pub fn blend_rule(&self, from: &str, to: &str) -> (f32, BlendCurve) {
        let is = |rule: &Option<String>, name: &str| rule.as_deref().map(|r| r.eq_ignore_ascii_case(name));
        let score = |b: &Blend| match (is(&b.from, from), is(&b.to, to)) {
            (Some(false), _) | (_, Some(false)) => None,
            (Some(true), Some(true)) => Some(3),
            (Some(true), None) => Some(2),
            (None, Some(true)) => Some(1),
            (None, None) => Some(0),
        };
        let mut best: Option<(i32, f32, BlendCurve)> = None;
        for b in &self.blends {
            if let Some(s) = score(b).filter(|&s| !matches!(best, Some((kept, ..)) if s <= kept)) {
                best = Some((s, b.seconds, b.curve));
            }
        }
        best.map_or((0.5, BlendCurve::Smooth), |(_, seconds, curve)| (seconds, curve))
    }

    /// The camera called `name` (any case), by index.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.rigs.iter().position(|r| r.name.eq_ignore_ascii_case(name))
    }

    /// The track called `name` (any case), by index.
    pub fn find_track(&self, name: &str) -> Option<usize> {
        self.tracks.iter().position(|t| t.name.eq_ignore_ascii_case(name))
    }
}

impl SceneFile {
    /// The scene's cameras, or `None` if it has no camera lines (then the
    /// player's own first-person camera is the view, as always).
    pub fn camera_setup(&self) -> Option<CameraSetup> {
        if self.cameras.is_empty() {
            return None;
        }
        let names = self.layer_names();
        let rigs = self.cameras.iter().map(|c| rig(c, view(c, &names))).collect();
        let blends = self.blends.iter().map(|b| b.value.clone()).collect();
        let mouse = self.mouse.as_ref().map_or_else(Mouse::default, |m| m.value);
        let views = !names.is_empty()
            || self.cameras.iter().flat_map(|c| &c.properties).any(|p| VIEW_KEYWORDS.contains(&p.value.keyword()));
        let tracks = self.tracks.iter().map(|t| t.rig()).collect();
        let new_lines = |c: &SceneFileCamera| {
            c.properties.iter().any(|p| {
                matches!(
                    p.value,
                    CameraProp::Offset(_) | CameraProp::Rotate(_) | CameraProp::TurnWith(_) | CameraProp::Rig(..)
                )
            })
        };
        let commands =
            self.objects.iter().flat_map(|o| &o.properties).any(|p| matches!(p.value, super::Property::Do(_)));
        let blocks =
            self.cameras.iter().any(new_lines) || !self.tracks.is_empty() || commands || !self.binds.is_empty();
        let paths = self
            .paths
            .iter()
            .filter(|p| !p.points.is_empty())
            .map(|p| super::Path::new(&p.name, &p.points.iter().map(|l| l.value).collect::<Vec<_>>()))
            .collect();
        Some(CameraSetup { rigs, blends, mouse, layers: names, views, tracks, blocks, paths })
    }

    /// The `mouse` line, or the default.
    pub fn mouse(&self) -> Mouse {
        self.mouse.as_ref().map_or_else(Mouse::default, |m| m.value)
    }
}

fn rig(c: &SceneFileCamera, v: CameraView) -> Rig {
    let get = |k: &str| c.properties.iter().map(|p| &p.value).find(|p| p.keyword() == k);
    let num = |k: &str, default: f32| match get(k) {
        Some(
            CameraProp::Distance(n)
            | CameraProp::Height(n)
            | CameraProp::Shoulder(n)
            | CameraProp::Fov(n)
            | CameraProp::Collide(n)
            | CameraProp::EaseOut(n)
            | CameraProp::Hold(n)
            | CameraProp::FadeNear(n),
        ) => *n,
        _ => default,
    };
    let mode = match get("mode") {
        Some(CameraProp::Mode(m)) => *m,
        _ => CameraMode::Orbit,
    };
    let (pitch, limits) = match (get("pitch"), mode) {
        (Some(&CameraProp::Pitch { start, min, max }), CameraMode::TopDown) => {
            let p = start.unwrap_or((min + max) * 0.5);
            (Some(p), [p, p])
        }
        (Some(&CameraProp::Pitch { start, min, max }), _) => (start, [min, max]),
        (_, CameraMode::TopDown) => (Some(TOP_DOWN_PITCH), [TOP_DOWN_PITCH; 2]),
        (_, CameraMode::Orbit) => (None, ORBIT_PITCH),
        _ => (None, FIRST_PERSON_PITCH),
    };
    let follows = matches!(mode, CameraMode::Orbit | CameraMode::TopDown);
    let target = match get("target") {
        Some(CameraProp::Target(t)) if !t.eq_ignore_ascii_case("player") => Some(t.clone()),
        _ => None,
    };
    // An `at` line wins: a fixed camera with both stands still, as before riding existed.
    // So does a `path` line: the camera rides the path, not the target.
    let rides = mode == CameraMode::Fixed && get("target").is_some() && get("at").is_none() && get("path").is_none();
    let look = match (get("look"), get("look-at")) {
        (Some(CameraProp::Look(p)), _) => Look::Point(*p),
        (_, Some(CameraProp::LookAt(name))) => Look::Object(name.clone()),
        _ if rides => Look::Ahead,
        _ => Look::Point(Vec3::ZERO),
    };
    let distance = if mode == CameraMode::TopDown { TOP_DOWN_DISTANCE } else { ORBIT_DISTANCE };
    // An orbit's pivot is at eye height; anything else sits right at its target.
    let offset = match get("offset") {
        Some(CameraProp::Offset(o)) => *o,
        _ if follows => Vec3::new(num("shoulder", 0.0), num("height", HEIGHT), 0.0),
        _ => Vec3::ZERO,
    };
    let mut rig = Rig {
        name: c.name.clone(),
        mode,
        target,
        at: match get("at") {
            Some(CameraProp::At(p)) => *p,
            _ => Vec3::ZERO,
        },
        look,
        distance: if follows { num("distance", distance) } else { 0.0 },
        height: offset.y,
        shoulder: offset.x,
        back: offset.z,
        rotate: match get("rotate") {
            Some(CameraProp::Rotate(r)) => *r,
            _ => Vec3::ZERO,
        },
        turn_with: matches!(get("turn-with"), Some(CameraProp::TurnWith(true))),
        rides,
        pitch,
        pitch_limits: limits,
        fov: num("fov", FOV),
        smooth: match get("smooth") {
            Some(CameraProp::Smooth(s)) => *s,
            _ => Vec3::ZERO,
        },
        collide: num("collide", if follows { COLLIDE } else { 0.0 }),
        ease_out: num("ease-out", EASE_OUT),
        hold: num("hold", HOLD),
        fade_near: num("fade-near", FADE_NEAR),
        priority: match get("priority") {
            Some(CameraProp::Priority(p)) => *p,
            _ => 0,
        },
        projection: v.projection,
        ortho_size: v.ortho_size,
        near: v.near,
        far: v.far,
        viewport: v.viewport,
        show: v.show,
        order: v.order,
        hide: v.hide,
        hide_bits: v.hide_bits,
        film: film(c),
        tune: Tuning::default(),
    };
    rig.tune.fov_base = rig.fov;
    // The building blocks' lines, in file order on top of the defaults.
    for p in &c.properties {
        if let CameraProp::Rig(r, value) = &p.value {
            r.put(&mut rig, value);
        }
    }
    rig
}

/// A camera block's film lines on top of the defaults, in file order.
fn film(c: &SceneFileCamera) -> Film {
    let mut film = Film::default();
    // A min or max never crosses the other (`FilmValue::put`), so the range
    // lines go in twice, backwards then forwards: `exposure-min 8` before
    // `exposure-max 10` still goes in past the default max of 6. (A file
    // whose own min is above its max is an error in `check`.)
    let (ranges, rest): (Vec<_>, Vec<_>) = c
        .properties
        .iter()
        .filter_map(|p| match &p.value {
            CameraProp::Film(f, v) => Some((*f, v)),
            _ => None,
        })
        .partition(|(f, _)| matches!(f, FilmValue::ExposureMin | FilmValue::ExposureMax));
    for (f, v) in ranges.iter().rev().chain(&ranges).chain(&rest) {
        f.put(&mut film, v);
    }
    film
}
