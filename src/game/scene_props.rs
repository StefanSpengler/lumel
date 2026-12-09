//! The scene's own properties ([`SceneValue`]: sun, its shadow zones,
//! ambient light, sky colors, fog, the player's `player-*`, the physical
//! sky's air) while the game runs: their values in file units, what each
//! changes in the drawn [`Environment`] (the player's: [`SceneProps::feel`], `player.rs`), and their blends. A scene file's
//! lines set them before the first frame (`SceneFile::build_objects_with`
//! uses [`apply_lines`], so every renderer path draws them); `set scene` and
//! `add scene` (commands, rules, binds, UI), scripts' `set_scene` and
//! scene tracks change them while it runs, through [`Game::set_scene`].
//!
//! A property a scene never sets leaves its fields of the environment
//! exactly as [`Environment::default`] has them (no recomputing), so such
//! scenes draw the same bits as before these properties existed. A blend
//! is a channel (`channels.rs`), as an object's is: made in step S, it first
//! moves in step S+1 and lands on its value in step S+N; a newer `set` or a
//! track of the same property takes over from where it is. They move at
//! world steps only (frames between steps show the last step's value), and
//! send `scene_finished` at their end.

use super::Game;
use crate::control::command::{Ease, Numbers, SceneValue, Value};
use crate::control::walk::WalkSettings;
use crate::control::STEPS_PER_SECOND;
use crate::math::Vec3;
use crate::scene::{Environment, AMBIENT_FILL, SUN_BRIGHTNESS, SUN_COLOR};
use crate::scene_file::camera::DEFAULT_SENSITIVITY;
use crate::scene_file::Mouse;

const COUNT: usize = SceneValue::ALL.len();

/// The scene's properties now.
#[derive(Clone, Debug)]
pub struct SceneProps {
    values: [Value; COUNT],
    /// A line, command, script or track has set one (`inspect` lists them then).
    pub(super) used: bool,
    /// The `player-*` numbers as the player uses them (handed over before each step).
    pub feel: WalkSettings,
    /// `player-color`.
    pub player_color: Vec3,
    /// `antialias` was set since the renderer last took it (`step::advance` hands it over).
    pub antialias_set: bool,
    /// `sun-color` was set (else it follows `sky-model`: [`sun_color_unset`]).
    sun_color_set: bool,
}

impl Default for SceneProps {
    fn default() -> Self {
        let (feel, player_color) = (WalkSettings::default(), super::body::COLOR);
        let values = SceneValue::ALL.map(default_value);
        SceneProps { values, used: false, feel, player_color, antialias_set: false, sun_color_set: false }
    }
}

fn color(v: Vec3) -> Value {
    Value::numbers(&[v.x, v.y, v.z])
}

/// Turn and height in degrees (`sun-angle`) of the direction `d` towards the sun.
fn angles(d: Vec3) -> [f32; 2] {
    let (x, y, z) = (d.x as f64, d.y as f64, d.z as f64);
    let turn = x.atan2(-z).to_degrees();
    let height = (y / (x * x + y * y + z * z).sqrt()).clamp(-1.0, 1.0).asin().to_degrees();
    [turn as f32, height as f32]
}

/// The unit direction towards a sun at `turn` and `height` degrees: where a
/// camera with that yaw and pitch looks (`Camera::forward`).
pub fn sun_direction(turn: f32, height: f32) -> Vec3 {
    let (st, ct) = (turn as f64).to_radians().sin_cos();
    let (sh, ch) = (height as f64).to_radians().sin_cos();
    Vec3::new((ch * st) as f32, sh as f32, (-ch * ct) as f32).normalize()
}

/// What the property is when nothing set it: today's sun and sky.
pub fn default_value(p: SceneValue) -> Value {
    let env = Environment::default();
    let sky = env.atmosphere;
    let n = |x: f32| Value::numbers(&[x]);
    match p {
        SceneValue::Sun | SceneValue::SunShadows => Value::Switch(true),
        SceneValue::SunAngle => Value::numbers(&angles(env.sun_dir)),
        SceneValue::SunColor => color(SUN_COLOR),
        SceneValue::SunBrightness => n(SUN_BRIGHTNESS),
        SceneValue::ShadowDistance => n(env.shadow_distance),
        SceneValue::ShadowCascades => n(env.shadow_cascades as f32),
        SceneValue::ShadowSplit => n(env.shadow_split),
        SceneValue::ShadowFade => n(env.shadow_fade),
        SceneValue::ShadowSoftness => n(env.shadow_softness),
        SceneValue::ShadowResolution => n(env.shadow_resolution as f32),
        SceneValue::ShadowZoneScale => Value::numbers(&env.shadow_zone_scale),
        SceneValue::ShadowMinCaster => Value::numbers(&env.shadow_min_caster),
        SceneValue::ShadowZoneRefresh => Value::numbers(&env.shadow_zone_refresh.map(|n| n as f32)),
        SceneValue::ShadowCache => n(env.shadow_cache),
        SceneValue::AmbientColor => color(Vec3::ONE),
        SceneValue::AmbientBrightness => n(1.0),
        SceneValue::SkyColor => color(env.zenith),
        SceneValue::HorizonColor => color(env.horizon),
        SceneValue::GroundColor => color(env.ground_bounce),
        SceneValue::FogDensity => n(env.fog_density),
        SceneValue::DepthPrepass => Value::Switch(env.depth_prepass),
        SceneValue::SunShadowRays => Value::Switch(env.sun_shadow_rays),
        SceneValue::OcclusionCulling => Value::Switch(env.occlusion_culling),
        // Every noise shows in full unless a player turns it down.
        SceneValue::NoiseScale => n(1.0),
        // A scene's `mouse` line puts its own in first (`seed_mouse`).
        SceneValue::MouseSensitivity => Value::numbers(&[DEFAULT_SENSITIVITY; 2]),
        SceneValue::MouseInvertX | SceneValue::MouseInvertY => Value::Switch(false),
        SceneValue::PlayerWalkSpeed
        | SceneValue::PlayerRunSpeed
        | SceneValue::PlayerJumpHeight
        | SceneValue::PlayerJumpTime
        | SceneValue::PlayerFallGravity
        | SceneValue::PlayerJumpCut
        | SceneValue::PlayerGroundAccel
        | SceneValue::PlayerGroundDecel
        | SceneValue::PlayerAirAccel
        | SceneValue::PlayerAirDecel
        | SceneValue::PlayerCoyoteTime
        | SceneValue::PlayerJumpBuffer
        | SceneValue::PlayerStepUp
        | SceneValue::PlayerSlopeLimit
        | SceneValue::PlayerFlySpeed
        | SceneValue::PlayerFlyFastSpeed
        | SceneValue::PlayerKeyTurnSpeed
        | SceneValue::PlayerHeight
        | SceneValue::PlayerRadius
        | SceneValue::PlayerEyeHeight
        | SceneValue::PlayerFallLimit
        | SceneValue::PlayerColor => super::player::default_value(p),
        SceneValue::WindowSize => Value::numbers(&[1280.0, 720.0]),
        SceneValue::Fullscreen => Value::Switch(false),
        SceneValue::Vsync | SceneValue::Antialias => Value::Switch(true),
        SceneValue::Renderer => Value::Name(crate::control::options_value::RENDERERS[0].into()),
        SceneValue::KeyForward
        | SceneValue::KeyBack
        | SceneValue::KeyLeft
        | SceneValue::KeyRight
        | SceneValue::KeyJump
        | SceneValue::KeyDown
        | SceneValue::KeyRun
        | SceneValue::KeyTurnLeft
        | SceneValue::KeyTurnRight
        | SceneValue::KeyLookUp
        | SceneValue::KeyLookDown => {
            let key = p.key_move().expect("a key row");
            Value::Name(crate::control::bind::default_button(key).name().to_string())
        }
        SceneValue::SkyModel => Value::Name("gradient".into()),
        SceneValue::PlanetRadius => n(sky.planet_radius),
        SceneValue::AtmosphereHeight => n(sky.height),
        SceneValue::RayleighScattering => color(sky.rayleigh),
        SceneValue::RayleighHeight => n(sky.rayleigh_height),
        SceneValue::MieScattering => n(sky.mie_scattering),
        SceneValue::MieAbsorption => n(sky.mie_absorption),
        SceneValue::MieHeight => n(sky.mie_height),
        SceneValue::MieAnisotropy => n(sky.mie_g),
        SceneValue::OzoneAbsorption => color(sky.ozone),
        SceneValue::GroundAlbedo => color(sky.ground_albedo),
        SceneValue::SunDiscSize => n(sky.sun_size),
        SceneValue::SunDiscBrightness => n(sky.disc_brightness),
        SceneValue::SkyBrightness => n(sky.brightness),
        SceneValue::AerialScale => n(sky.aerial_scale),
        SceneValue::Ao => Value::Switch(env.ao.on),
        SceneValue::AoIntensity => n(env.ao.intensity),
        SceneValue::AoRadius => n(env.ao.radius),
        SceneValue::AoThickness => n(env.ao.thickness),
        SceneValue::AoSamples => Value::numbers(&[env.ao.slices as f32, env.ao.steps as f32]),
        SceneValue::AoResolution => n(env.ao.resolution as f32),
        SceneValue::ContactShadows => Value::Switch(env.contact.on),
        SceneValue::ContactShadowIntensity => n(env.contact.intensity),
        SceneValue::ContactShadowLength => n(env.contact.length),
        SceneValue::ContactShadowThickness => n(env.contact.thickness),
        SceneValue::ContactShadowSteps => n(env.contact.steps as f32),
        SceneValue::FogHeight => n(env.fog.height),
        SceneValue::FogFalloff => n(env.fog.falloff),
        SceneValue::FogAnisotropy => n(env.fog.anisotropy),
        SceneValue::FogLight => n(env.fog.light),
        SceneValue::FogAlbedo => color(env.fog.albedo),
        SceneValue::FogDistance => n(env.fog.distance),
        SceneValue::FogQuality => Value::Name("medium".into()),
        SceneValue::FogNoise => n(env.fog.noise),
        SceneValue::FogNoiseSize => n(env.fog.noise_size),
        SceneValue::Bounce => Value::Switch(env.bounce.on),
        SceneValue::BounceIntensity => n(env.bounce.intensity),
        SceneValue::BounceCenter => color(env.bounce.center),
        SceneValue::BounceSize => color(env.bounce.size),
        SceneValue::BounceSpacing => n(env.bounce.spacing),
        SceneValue::BounceRays => n(env.bounce.rays as f32),
        SceneValue::BounceUpdate => n(env.bounce.update as f32),
        SceneValue::BounceCount => n(env.bounce.bounces as f32),
        SceneValue::BounceBias => n(env.bounce.bias),
    }
}

/// The sun's color when the scene sets none: the gradient's warm one, or
/// white with the physical sky (its air colors the sun).
fn sun_color_unset(physical: bool) -> Value {
    color(if physical { Vec3::ONE } else { SUN_COLOR })
}

/// Sets `env.sun_color` from the sun above the air: as it is with the
/// gradient sky, after the air between it and the ground with the physical one.
fn light_of_sun(env: &mut Environment) {
    let a = &env.atmosphere;
    env.sun_color = match a.physical {
        true => a.sun * crate::render::atmosphere::sun_transmittance(a, env.sun_dir),
        false => a.sun,
    };
}

impl SceneProps {
    /// A property's value now, in file units.
    pub fn get(&self, p: SceneValue) -> &Value {
        &self.values[p as usize]
    }

    fn vec(&self, p: SceneValue) -> Vec3 {
        match self.get(p) {
            Value::Numbers([x, y, z, _]) => Vec3::new(*x, *y, *z),
            _ => Vec3::ZERO,
        }
    }

    fn number(&self, p: SceneValue) -> f32 {
        match self.get(p) {
            Value::Numbers([x, ..]) => *x,
            _ => 0.0,
        }
    }

    fn four(&self, p: SceneValue) -> [f32; 4] {
        match self.get(p) {
            Value::Numbers(n) => *n,
            _ => [0.0; 4],
        }
    }

    fn on(&self, p: SceneValue) -> bool {
        self.get(p) == &Value::Switch(true)
    }

    /// Sets `p` to `value` (checked by its reader) and the fields of `env` it decides.
    pub fn put(&mut self, p: SceneValue, value: &Value, env: &mut Environment) {
        self.values[p as usize] = value.clone();
        self.used = true;
        use SceneValue::*;
        self.sun_color_set |= p == SunColor;
        if p == SkyModel && !self.sun_color_set {
            let physical = matches!(value, Value::Name(n) if n == "physical");
            self.values[SunColor as usize] = sun_color_unset(physical);
        }
        match p {
            Sun | SunColor | SunBrightness | SunShadows => {
                let on = self.on(Sun);
                env.atmosphere.sun = if on { self.vec(SunColor) * self.number(SunBrightness) } else { Vec3::ZERO };
                env.sun_shadows = on && self.on(SunShadows);
                light_of_sun(env);
            }
            SunAngle => {
                if let Value::Numbers([turn, height, ..]) = value {
                    env.sun_dir = sun_direction(*turn, *height);
                }
                light_of_sun(env);
            }
            AmbientColor | AmbientBrightness => {
                let (tint, brightness) = (self.vec(AmbientColor), self.number(AmbientBrightness));
                env.ambient = tint * (brightness * AMBIENT_FILL);
                env.sky_reflect = tint * brightness;
            }
            ShadowDistance => env.shadow_distance = self.number(p),
            ShadowCascades => env.shadow_cascades = self.number(p).round() as usize,
            ShadowSplit => env.shadow_split = self.number(p),
            ShadowFade => env.shadow_fade = self.number(p),
            ShadowSoftness => env.shadow_softness = self.number(p),
            ShadowResolution => env.shadow_resolution = self.number(p).round() as usize,
            ShadowZoneScale => env.shadow_zone_scale = self.four(p),
            ShadowMinCaster => env.shadow_min_caster = self.four(p),
            ShadowZoneRefresh => env.shadow_zone_refresh = self.four(p).map(|n| n.round() as u32),
            ShadowCache => env.shadow_cache = self.number(p),
            SkyColor => env.zenith = self.vec(SkyColor),
            HorizonColor => env.horizon = self.vec(HorizonColor),
            GroundColor => env.ground_bounce = self.vec(GroundColor),
            FogDensity => env.fog_density = self.number(FogDensity),
            FogHeight => env.fog.height = self.number(p),
            FogFalloff => env.fog.falloff = self.number(p),
            FogAnisotropy => env.fog.anisotropy = self.number(p),
            FogLight => env.fog.light = self.number(p),
            FogAlbedo => env.fog.albedo = self.vec(p),
            FogDistance => env.fog.distance = self.number(p),
            FogQuality => {
                let word = if let Value::Name(w) = self.get(p) { w.as_str() } else { "" };
                env.fog.quality = crate::scene::FogQuality::from_name(word).unwrap_or(env.fog.quality);
            }
            FogNoise => env.fog.noise = self.number(p),
            FogNoiseSize => env.fog.noise_size = self.number(p),
            DepthPrepass => env.depth_prepass = self.on(DepthPrepass),
            SunShadowRays => env.sun_shadow_rays = self.on(SunShadowRays),
            OcclusionCulling => env.occlusion_culling = self.on(OcclusionCulling),
            Ao => env.ao.on = self.on(p),
            AoIntensity => env.ao.intensity = self.number(p),
            AoRadius => env.ao.radius = self.number(p),
            AoThickness => env.ao.thickness = self.number(p),
            AoSamples => {
                let [slices, steps, ..] = self.four(p);
                (env.ao.slices, env.ao.steps) = (slices.round() as u32, steps.round() as u32);
            }
            AoResolution => env.ao.resolution = self.number(p).round() as u32,
            ContactShadows => env.contact.on = self.on(p),
            ContactShadowIntensity => env.contact.intensity = self.number(p),
            ContactShadowLength => env.contact.length = self.number(p),
            ContactShadowThickness => env.contact.thickness = self.number(p),
            ContactShadowSteps => env.contact.steps = self.number(p).round() as u32,
            Bounce => env.bounce.on = self.on(p),
            BounceIntensity => env.bounce.intensity = self.number(p),
            BounceCenter => env.bounce.center = self.vec(p),
            BounceSize => env.bounce.size = self.vec(p),
            BounceSpacing => env.bounce.spacing = self.number(p),
            BounceRays => env.bounce.rays = self.number(p).round() as u32,
            BounceUpdate => env.bounce.update = self.number(p).round() as u32,
            BounceCount => env.bounce.bounces = self.number(p).round() as u32,
            BounceBias => env.bounce.bias = self.number(p),
            // The cameras and the mouse read them; nothing drawn changes.
            NoiseScale | MouseSensitivity | MouseInvertX | MouseInvertY => {}
            PlayerColor => self.player_color = self.vec(p),
            PlayerWalkSpeed | PlayerRunSpeed | PlayerJumpHeight | PlayerJumpTime | PlayerFallGravity
            | PlayerJumpCut | PlayerGroundAccel | PlayerGroundDecel | PlayerAirAccel | PlayerAirDecel
            | PlayerCoyoteTime | PlayerJumpBuffer | PlayerStepUp | PlayerSlopeLimit | PlayerFlySpeed
            | PlayerFlyFastSpeed | PlayerKeyTurnSpeed | PlayerHeight | PlayerRadius | PlayerEyeHeight
            | PlayerFallLimit => super::player::put(p, self.number(p), &mut self.feel),
            // The window reads these itself; the next step hands anti-aliasing to the renderer.
            WindowSize | Fullscreen | Vsync | Renderer => {}
            Antialias => self.antialias_set = true,
            // The bindings are the keys' truth (`Game::set_scene` changes them).
            KeyForward | KeyBack | KeyLeft | KeyRight | KeyJump | KeyDown | KeyRun | KeyTurnLeft | KeyTurnRight
            | KeyLookUp | KeyLookDown => {}
            SkyModel | PlanetRadius | AtmosphereHeight | RayleighScattering | RayleighHeight | MieScattering
            | MieAbsorption | MieHeight | MieAnisotropy | OzoneAbsorption | GroundAlbedo | SunDiscSize
            | SunDiscBrightness | SkyBrightness | AerialScale => {
                let on = self.on(Sun);
                let a = &mut env.atmosphere;
                match p {
                    SkyModel => {
                        a.physical = matches!(self.get(p), Value::Name(n) if n == "physical");
                        a.sun = if on { self.vec(SunColor) * self.number(SunBrightness) } else { Vec3::ZERO };
                    }
                    AerialScale => a.aerial_scale = self.number(p),
                    PlanetRadius => a.planet_radius = self.number(p),
                    AtmosphereHeight => a.height = self.number(p),
                    RayleighScattering => a.rayleigh = self.vec(p),
                    RayleighHeight => a.rayleigh_height = self.number(p),
                    MieScattering => a.mie_scattering = self.number(p),
                    MieAbsorption => a.mie_absorption = self.number(p),
                    MieHeight => a.mie_height = self.number(p),
                    MieAnisotropy => a.mie_g = self.number(p),
                    OzoneAbsorption => a.ozone = self.vec(p),
                    GroundAlbedo => a.ground_albedo = self.vec(p),
                    SunDiscSize => a.sun_size = self.number(p),
                    SunDiscBrightness => a.disc_brightness = self.number(p),
                    _ => a.brightness = self.number(p),
                }
                light_of_sun(env);
            }
        }
    }

    /// Starts the mouse's values at a scene's `mouse` line where its own
    /// lines don't set them (not a change: `inspect` doesn't list them for it).
    pub(super) fn seed_mouse(&mut self, m: Mouse, lines: &[(SceneValue, Value)]) {
        let seeds = [
            (SceneValue::MouseSensitivity, Value::numbers(&[m.sensitivity, m.sensitivity_y])),
            (SceneValue::MouseInvertX, Value::Switch(m.invert_x)),
            (SceneValue::MouseInvertY, Value::Switch(m.invert_y)),
        ];
        for (p, v) in seeds.into_iter().filter(|(p, _)| lines.iter().all(|(l, _)| l != p)) {
            self.values[p as usize] = v;
        }
    }

    /// How the mouse turns the view now.
    pub fn mouse(&self) -> Mouse {
        let [x, y, ..] = self.four(SceneValue::MouseSensitivity);
        let (invert_x, invert_y) = (self.on(SceneValue::MouseInvertX), self.on(SceneValue::MouseInvertY));
        Mouse { sensitivity: x, sensitivity_y: y, invert_x, invert_y }
    }
}

/// A scene file's property lines, in file order, put into `env` (and returned).
pub fn apply_lines(lines: &[(SceneValue, Value)], env: &mut Environment) -> SceneProps {
    let mut props = SceneProps::default();
    for (p, v) in lines {
        props.put(*p, v, env);
    }
    props
}

impl Game {
    /// The scene's property `p` now, in file units.
    pub fn scene_property(&self, p: SceneValue) -> Value {
        match p.key_move() {
            Some(key) => Value::Name(self.move_button(key).to_string()),
            None => self.scene_props.get(p).clone(),
        }
    }

    /// `antialias` if it was set since the last call (`step::advance` hands it to the renderer).
    pub fn take_antialias(&mut self) -> Option<bool> {
        let set = std::mem::take(&mut self.scene_props.antialias_set);
        set.then(|| self.scene_props.get(SceneValue::Antialias) == &Value::Switch(true))
    }

    /// The scene's properties, for `inspect` (`None` while nothing set any).
    pub fn scene_props(&self) -> Option<&SceneProps> {
        Some(&self.scene_props).filter(|s| s.used)
    }

    /// Sets the scene's property `p` to `value` over `seconds` (whole steps,
    /// eased; 0: now), taking over from a blend of it already going.
    pub fn set_scene(&mut self, p: SceneValue, value: Value, seconds: f32, ease: Ease) -> Result<(), String> {
        if let Some(what) = p.check(&value) {
            return Err(what);
        }
        if !p.blends() && ease != Ease::Linear {
            return Err(format!("{} is on or off, so it takes no ease", p.name()));
        }
        let steps = (seconds * STEPS_PER_SECOND as f32).round() as u64;
        if steps > 0 && !p.blends() {
            return Err(format!("{} is on or off, so it can't change over time", p.name()));
        }
        let from = self.scene_props.get(p).clone();
        if self.scene_ramp(p, from, value.clone(), seconds, ease) {
            self.scene_props.used = true;
        } else {
            self.put_scene(p, &value);
        }
        Ok(())
    }

    /// Adds `amount` to the scene's number property `p` now, kept in its range.
    pub fn add_scene(&mut self, p: SceneValue, amount: Numbers) -> Result<(), String> {
        let Value::Numbers(mut v) = self.scene_property(p) else {
            return Err(format!("{} is not a number property", p.name()));
        };
        for (i, (n, a)) in v.iter_mut().zip(amount).take(p.count()).enumerate() {
            *n = p.clamp(i, *n + a);
        }
        self.set_scene(p, Value::Numbers(v), 0.0, Ease::Linear)
    }

    /// Puts the scene's property `p` now (a channel's value, or a checked `set`).
    pub(super) fn put_scene(&mut self, p: SceneValue, value: &Value) {
        self.note_change(super::channels::Target::Scene(p));
        if let (Some(key), Value::Name(button)) = (p.key_move(), value) {
            self.set_move_button(key, button);
            self.keys_chosen.retain(|(q, _)| *q != p);
            self.keys_chosen.push((p, value.clone()));
            self.scene_props.used = true;
            return;
        }
        self.scene_props.put(p, value, &mut self.scene.env);
    }
}
