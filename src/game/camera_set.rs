//! Changing cameras while the game runs: the [`Command`]s (`set`, `add`)
//! a touched part, a UI action, a play script or an input binding gives,
//! carried out on a camera's [`Rig`]. A `set` with seconds blends from the
//! value it has to the new one, eased, counted in world steps
//! (`Game::steps`), so it pauses with the world and replays exactly; a
//! later `set` or `add` of the same property takes over from where it is.
//! Names and on/off switches change at once. Values go in and out in the
//! units the files use (degrees for fov and rotate).
//!
//! Tracks (`scene_file::track`) play here too: `play-track` starts one from its
//! beginning at the world step it runs (a `playing` line: step 0), and
//! each camera step puts every curve's value at `(step - start) / 60`
//! seconds into its camera, after the blends (a playing track wins). A
//! `loop` track wraps around; another stops at its end, its last values
//! staying, as `stop-track` leaves them where they are.

use super::cameras::Cameras;
use super::view::ease;
use crate::camera::{Projection as Lens, Viewport as Area};
use crate::control::command::{CameraValue, Command, Ease, Numbers, Shape, Value};
use crate::control::STEPS_PER_SECOND;
use crate::math::Vec3;
use crate::scene_file::{CameraMode, CameraSetup, Rig};

/// What is changing over time: properties being set with a blend, and tracks playing.
#[derive(Clone, Debug, Default)]
pub struct Moves {
    ramps: Vec<Ramp>,
    /// Per track (setup order): the world step it started at, while it plays.
    playing: Vec<Option<u64>>,
}

/// One property of one camera on its way from `from` to `to`.
#[derive(Clone, Debug)]
struct Ramp {
    rig: usize,
    prop: CameraValue,
    from: Numbers,
    to: Numbers,
    start: u64,
    steps: u64,
    /// How it moves; `None`: smoothstep, the camera's own.
    ease: Option<Ease>,
}

impl Moves {
    /// Tracks with a `playing` line play from step 0.
    pub(super) fn new(setup: &CameraSetup) -> Moves {
        Moves { ramps: Vec::new(), playing: setup.tracks.iter().map(|t| t.playing.then_some(0)).collect() }
    }

    /// A scene that begins at world step `born`: its playing tracks start there.
    pub(super) fn begin_at(&mut self, born: u64) {
        for start in self.playing.iter_mut().flatten() {
            *start += born;
        }
    }
}

impl Cameras {
    /// Carries out `command` at world step `now`. Errors name what is missing.
    pub fn run(&mut self, command: &Command, now: u64) -> Result<(), String> {
        if let Some(name) = command.track() {
            let t = self
                .setup
                .find_track(name)
                .ok_or_else(|| format!("there is no track called '{name}' in this scene"))?;
            self.moves.playing[t] = matches!(command, Command::PlayTrack(_)).then_some(now);
            return Ok(());
        }
        let Some(name) = command.camera() else {
            return Err(format!("'{command}' is not about a camera"));
        };
        let rig = self.setup.find(name).ok_or_else(|| format!("there is no camera called '{name}' in this scene"))?;
        let (prop, to, seconds, curve) = match command {
            Command::Set { prop, value, seconds, ease, .. } => (*prop, value.clone(), *seconds, *ease),
            Command::Add { prop, amount, .. } => {
                let mut v = numbers(&get(&self.setup.rigs[rig], *prop));
                let Shape::Numbers { lo, hi, .. } = prop.shape() else { return Ok(()) };
                for (n, a) in v.iter_mut().zip(amount) {
                    *n = (*n + a).clamp(lo, hi);
                }
                (*prop, Value::Numbers(v), 0.0, None)
            }
            _ => return Err(format!("'{command}' is not about a camera")),
        };
        if let (CameraValue::Rig(crate::control::command::RigValue::Path), Value::Name(path)) = (prop, &to) {
            if !path.eq_ignore_ascii_case("none") && !self.setup.paths.iter().any(|p| p.name.eq_ignore_ascii_case(path))
            {
                return Err(format!("there is no path called '{path}' in this scene"));
            }
        }
        // A layer the scene doesn't have would quietly turn the camera's walls off: as objects' masks, an error.
        if let (CameraValue::Rig(crate::control::command::RigValue::CollidesWith), Value::Name(words)) = (prop, &to) {
            let layers = &self.setup.layers;
            if let Some(w) = words.split_whitespace().find(|w| crate::scene_file::views::unknown_layer(layers, w, true))
            {
                let known: Vec<&str> = layers.iter().map(String::as_str).chain(["default", "all", "none"]).collect();
                return Err(format!("collides-with has no layer '{w}' (use: {})", known.join(", ")));
            }
            if words.split_whitespace().next().is_none() {
                return Err("collides-with needs layer names, all or none".into());
            }
        }
        // A newer change of the same property takes over.
        self.moves.ramps.retain(|r| !(r.rig == rig && r.prop == prop));
        let steps = (seconds * STEPS_PER_SECOND as f32).round() as u64;
        match &to {
            Value::Numbers(to) if steps > 0 => {
                let from = numbers(&get(&self.setup.rigs[rig], prop));
                self.moves.ramps.push(Ramp { rig, prop, from, to: *to, start: now, steps, ease: curve });
            }
            _ => self.put(rig, prop, &to),
        }
        Ok(())
    }

    /// Moves every blending property to where it is at world step `now`.
    pub(super) fn animate(&mut self, now: u64) {
        let mut ramps = std::mem::take(&mut self.moves.ramps);
        for r in &ramps {
            let done = now.saturating_sub(r.start).min(r.steps);
            let u = done as f32 / r.steps as f32;
            let t = r.ease.map_or_else(|| ease(u), |e| e.apply(u));
            let v = if done == r.steps { r.to } else { std::array::from_fn(|i| r.from[i] + (r.to[i] - r.from[i]) * t) };
            self.put(r.rig, r.prop, &Value::Numbers(v));
        }
        ramps.retain(|r| now < r.start + r.steps);
        self.moves.ramps = ramps;
        // Tracks after blends: a track playing wins.
        for t in 0..self.setup.tracks.len() {
            let Some(start) = self.moves.playing[t] else { continue };
            let track = &self.setup.tracks[t];
            let Some(rig) = self.setup.find(&track.camera) else { continue };
            let mut seconds = now.saturating_sub(start) as f32 / STEPS_PER_SECOND as f32;
            if track.looping && track.length > 0.0 {
                seconds = seconds.rem_euclid(track.length);
            } else if seconds >= track.length {
                // Played once: it ends on its last keys, which stay.
                (seconds, self.moves.playing[t]) = (track.length, None);
            }
            for c in 0..track.curves.len() {
                let curve = &self.setup.tracks[t].curves[c];
                // An object's track (`moves`) has no camera, so it never gets here.
                let crate::scene_file::track::TrackProp::Camera(prop) = curve.prop else { continue };
                let v = curve.at(seconds);
                self.put(rig, prop, &Value::Numbers(v));
            }
        }
    }

    /// The names of the tracks playing now, in file order.
    pub fn tracks_playing(&self) -> Vec<&str> {
        let playing = self.setup.tracks.iter().zip(&self.moves.playing);
        playing.filter(|(_, p)| p.is_some()).map(|(t, _)| t.name.as_str()).collect()
    }

    /// The value of camera `camera`'s property now, in file units.
    pub fn value(&self, camera: &str, prop: CameraValue) -> Option<Value> {
        self.setup.find(camera).map(|i| get(&self.setup.rigs[i], prop))
    }

    pub(super) fn put(&mut self, i: usize, prop: CameraValue, value: &Value) {
        let layers = &self.setup.layers;
        let (rig, st) = (&mut self.setup.rigs[i], &mut self.states[i]);
        let v = numbers(value);
        let point = Vec3::new(v[0], v[1], v[2]);
        // Through f64, as scene files read degrees, so a value reads back as written.
        let degrees = |d: f32| (d as f64).to_radians() as f32;
        use CameraValue::*;
        match (prop, value) {
            (Fov, _) => rig.fov = degrees(v[0]),
            (Distance, _) => rig.distance = v[0],
            (Offset, _) => (rig.shoulder, rig.height, rig.back) = (v[0], v[1], v[2]),
            (Rotate, _) => rig.rotate = Vec3::new(degrees(v[0]), degrees(v[1]), degrees(v[2])),
            (At, _) => rig.at = point,
            (Look, _) => rig.look = crate::scene_file::Look::Point(point),
            (Smooth, _) => rig.smooth = point,
            (Rig(r), value) => r.put(rig, value),
            (Collide, _) => rig.collide = v[0],
            (EaseOut, _) => rig.ease_out = v[0],
            (Hold, _) => rig.hold = v[0],
            (FadeNear, _) => rig.fade_near = v[0],
            (Target, Value::Name(name)) => {
                rig.target = (!name.eq_ignore_ascii_case("player")).then(|| name.clone());
                rig.rides |= rig.mode == CameraMode::Fixed;
                (st.object, st.fresh) = (None, true);
            }
            (LookAt, Value::Name(name)) => {
                rig.look = crate::scene_file::Look::Object(name.clone());
                (st.object, st.looked) = (if rig.rides { st.object } else { None }, None);
            }
            (TurnWith, Value::Switch(on)) => rig.turn_with = *on,
            (Projection, Value::Name(p)) => {
                if let Some(p) = Lens::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(p)) {
                    rig.projection = p;
                }
            }
            (OrthoSize, _) => rig.ortho_size = v[0],
            // Near stays below far (else nothing draws): a change that would cross stays out.
            (Near, _) if v[0] < rig.far => rig.near = v[0],
            (Far, _) if v[0] > rig.near => rig.far = v[0],
            // An `add` may push it past the window's edge: it keeps inside, or stays if nothing is left.
            (Viewport, _) => {
                let (width, height) = (v[2].min(1.0 - v[0]), v[3].min(1.0 - v[1]));
                if width > 0.0 && height > 0.0 {
                    rig.viewport = Area { x: v[0], y: v[1], width, height };
                }
            }
            (Show, Value::Switch(on)) => rig.show = *on,
            (Order, _) => rig.order = v[0].round() as i32,
            (Hide, Value::Name(names)) => {
                rig.hide = names.split_whitespace().map(String::from).collect();
                rig.hide_bits = crate::scene_file::views::layer_bits(layers, &rig.hide);
            }
            (Film(f), value) => f.put(&mut rig.film, value),
            _ => {}
        }
    }
}

/// A rig's property in file units.
pub fn get(rig: &Rig, prop: CameraValue) -> Value {
    let n = |x: f32| Value::numbers(&[x]);
    let v = |p: Vec3| Value::numbers(&[p.x, p.y, p.z]);
    let degrees = |r: f32| (r as f64).to_degrees() as f32;
    use CameraValue::*;
    match prop {
        Fov => n(degrees(rig.fov)),
        Distance => n(rig.distance),
        Offset => Value::numbers(&[rig.shoulder, rig.height, rig.back]),
        Rotate => v(Vec3::new(degrees(rig.rotate.x), degrees(rig.rotate.y), degrees(rig.rotate.z))),
        At => v(rig.at),
        Look => match &rig.look {
            crate::scene_file::Look::Point(p) => v(*p),
            _ => v(Vec3::ZERO),
        },
        Smooth => v(rig.smooth),
        Collide => n(rig.collide),
        EaseOut => n(rig.ease_out),
        Hold => n(rig.hold),
        FadeNear => n(rig.fade_near),
        Target => Value::Name(rig.target.clone().unwrap_or_else(|| "player".into())),
        LookAt => Value::Name(match &rig.look {
            crate::scene_file::Look::Object(name) => name.clone(),
            _ => String::new(),
        }),
        TurnWith => Value::Switch(rig.turn_with),
        Projection => Value::Name(rig.projection.name().into()),
        OrthoSize => n(rig.ortho_size),
        Near => n(rig.near),
        Far => n(rig.far),
        Viewport => Value::Numbers([rig.viewport.x, rig.viewport.y, rig.viewport.width, rig.viewport.height]),
        Show => Value::Switch(rig.show),
        Order => n(rig.order as f32),
        Hide => Value::Name(rig.hide.join(" ")),
        Film(f) => f.get(&rig.film),
        Rig(r) => r.get(rig),
    }
}

fn numbers(v: &Value) -> Numbers {
    match v {
        Value::Numbers(n) => *n,
        _ => [0.0; 4],
    }
}

/// Whether `value` is within `tolerance` of `wanted` (numbers), or the same (names, switches).
pub fn close(value: &Value, wanted: &Value, tolerance: f32) -> bool {
    match (value, wanted) {
        (Value::Numbers(a), Value::Numbers(b)) => a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance),
        (Value::Name(a), Value::Name(b)) => a.eq_ignore_ascii_case(b),
        (a, b) => a == b,
    }
}
