//! The scene's own properties in the running world: defaults that leave the
//! environment's bits alone, scene lines, `set scene` blends at exact steps,
//! `add scene` kept in range, scene tracks, and the sun's direction.

use super::scene_props::{default_value, sun_direction};
use super::*;
use crate::control::command::{Command, SceneValue, Value};
use crate::control::{Input, Player};
use crate::render::RenderSettings;
use crate::scene::{Environment, SUN_BRIGHTNESS, SUN_COLOR};

fn world(lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

fn steps(game: &mut Game, n: usize) {
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    for _ in 0..n {
        advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
    }
}

fn run(game: &mut Game, line: &str) {
    game.run(&Command::parse_line(line).unwrap()).unwrap();
}

fn number(game: &Game, p: SceneValue) -> f32 {
    match game.scene_property(p) {
        Value::Numbers(n) => n[0],
        v => panic!("{v:?}"),
    }
}

#[test]
fn a_scene_without_lines_keeps_the_default_environment_bit_for_bit() {
    let game = world("object floor\n  shape box\n");
    assert_eq!(game.scene().env, Environment::default());
    assert!(game.scene_props().is_none(), "inspect lists them only once something set one");
    // Writing every default as a line changes nothing but the sun's direction, which comes from its angles.
    let lines: String =
        SceneValue::ALL.iter().map(|&p| format!("{} {}\n", p.name(), p.text(&default_value(p)))).collect();
    let game = world(&format!("{lines}object floor\n  shape box\n"));
    let (env, default) = (game.scene().env, Environment::default());
    assert_eq!(Environment { sun_dir: default.sun_dir, ..env }, default);
    assert!((env.sun_dir - default.sun_dir).length() < 1e-6, "{:?}", env.sun_dir);
}

#[test]
fn lines_decide_the_sun_ambient_sky_and_fog() {
    let game = world(
        "sun-angle 90 30\nsun-color 1 0.5 0.25\nsun-brightness 2\nambient-color 0.5 1 1\nambient-brightness 0.2\n\
         sky-color 0 0 0.1\nhorizon-color 0.2 0.2 0.3\nground-color 0.1 0 0\nfog-density 0.05\n",
    );
    let env = game.scene().env;
    assert_eq!(env.sun_color, Vec3::new(2.0, 1.0, 0.5));
    assert!((env.sun_dir - Vec3::new(0.75f32.sqrt(), 0.5, 0.0)).length() < 1e-6, "turn 90 is +X: {:?}", env.sun_dir);
    assert_eq!(env.ambient, Vec3::new(0.5, 1.0, 1.0) * (0.2 * crate::scene::AMBIENT_FILL));
    assert_eq!(env.sky_reflect, Vec3::new(0.1, 0.2, 0.2));
    assert_eq!(
        (env.zenith, env.horizon, env.ground_bounce),
        (Vec3::new(0.0, 0.0, 0.1), Vec3::new(0.2, 0.2, 0.3), Vec3::new(0.1, 0.0, 0.0))
    );
    assert_eq!(env.fog_density, 0.05);
    assert!(env.sun_shadows);
    let off = world("sun off\n");
    assert_eq!((off.scene().env.sun_color, off.scene().env.sun_shadows), (Vec3::ZERO, false));
    assert!(!world("sun-shadows off\n").scene().env.sun_shadows);
    assert_eq!(world("sun-shadows off\n").scene().env.sun_color, Environment::default().sun_color);
}

#[test]
fn the_sun_angle_is_where_a_camera_with_that_yaw_and_pitch_looks() {
    for (turn, height) in [(0.0f32, 10.0f32), (90.0, 45.0), (-131.0, 40.0), (200.0, -5.0), (0.0, 90.0)] {
        let mut camera = Camera::new(Vec3::ZERO);
        (camera.yaw, camera.pitch) = (turn.to_radians(), height.to_radians());
        assert!((sun_direction(turn, height) - camera.forward()).length() < 1e-5, "{turn} {height}");
    }
    let Value::Numbers([turn, height, ..]) = default_value(SceneValue::SunAngle) else { panic!() };
    assert!((sun_direction(turn, height) - Environment::default().sun_dir).length() < 1e-6, "{turn} {height}");
}

#[test]
fn zone_lines_set_each_zone_and_the_step_follows_the_world() {
    let mut game =
        world("shadow-zone-scale 1 0.5 0.25 0.125\nshadow-min-caster 0 1 2 3.5\nshadow-zone-refresh 1 2 2.6 60\n");
    let env = game.scene().env;
    assert_eq!(env.shadow_zone_scale, [1.0, 0.5, 0.25, 0.125]);
    assert_eq!(env.shadow_min_caster, [0.0, 1.0, 2.0, 3.5]);
    assert_eq!(env.shadow_zone_refresh, [1, 2, 3, 60], "whole steps");
    // They blend like the other shadow lines, and the environment carries the world's step.
    run(&mut game, "set scene shadow-zone-scale 1 1 1 1 1");
    steps(&mut game, 30);
    assert_eq!(game.scene().env.shadow_zone_scale, [1.0, 0.75, 0.625, 0.5625], "half way at 0.5 s");
    assert_eq!(game.scene().env.step, 30);
}

#[test]
fn shadow_lines_set_the_zones_and_whole_number_ones_round() {
    let mut game = world(
        "shadow-distance 80\nshadow-cascades 2.6\nshadow-split 1\nshadow-fade 0\nshadow-softness 0.2\n\
         shadow-resolution 1023.7\n",
    );
    let env = game.scene().env;
    assert_eq!((env.shadow_distance, env.shadow_cascades, env.shadow_split), (80.0, 3, 1.0));
    assert_eq!((env.shadow_fade, env.shadow_softness, env.shadow_resolution), (0.0, 0.2, 1024));
    // A blend moves the distance step by step; add keeps the count in 1 to 4.
    run(&mut game, "set scene shadow-distance 120 1");
    steps(&mut game, 30);
    assert_eq!(game.scene().env.shadow_distance, 100.0, "half way at 0.5 s");
    run(&mut game, "add scene shadow-cascades 5");
    assert_eq!(game.scene().env.shadow_cascades, 4);
}

#[test]
fn set_scene_blends_at_exact_steps_and_a_newer_set_takes_over() {
    let mut game = world("sun-brightness 1\n");
    run(&mut game, "set scene sun-brightness 3 1");
    assert_eq!(number(&game, SceneValue::SunBrightness), 1.0, "it moves from the next step");
    steps(&mut game, 30);
    assert_eq!(number(&game, SceneValue::SunBrightness), 2.0, "half way at 0.5 s, linear");
    assert_eq!(game.scene().env.sun_color, crate::scene::SUN_COLOR * 2.0, "the drawn sun follows");
    steps(&mut game, 30);
    assert_eq!(number(&game, SceneValue::SunBrightness), 3.0, "on its value at 1 s");
    run(&mut game, "set scene fog-density 0.1 1 in");
    steps(&mut game, 30);
    let fog = number(&game, SceneValue::FogDensity);
    let wanted = 0.009 + (0.1 - 0.009) * 0.25;
    assert!((fog - wanted).abs() < 1e-6, "eased in: a quarter at half time: {fog}");
    run(&mut game, "set scene fog-density 0");
    steps(&mut game, 40);
    assert_eq!(number(&game, SceneValue::FogDensity), 0.0, "a newer set took over");
    run(&mut game, "set scene sun off");
    assert_eq!(game.scene().env.sun_color, Vec3::ZERO, "switches go at once");
    assert!(game.scene_props().is_some());
}

#[test]
fn add_scene_keeps_inside_the_range_and_bad_values_say_so() {
    let mut game = world("sun-angle 350 80\n");
    run(&mut game, "add scene sun-angle 20 20");
    // The turn goes round (a day built from adds never sticks); the height stops at overhead.
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[10.0, 90.0]));
    run(&mut game, "add scene sun-angle -400 0");
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[330.0, 90.0]));
    let ease_on_a_switch = game.set_scene(SceneValue::Sun, Value::Switch(false), 0.0, Ease::In);
    assert!(ease_on_a_switch.is_err(), "as the command refuses 'set scene sun off 0 in'");
    let err = game.set_scene(SceneValue::SunColor, Value::numbers(&[2.0, 0.0, 0.0]), 0.0, Ease::Linear).unwrap_err();
    assert!(err.contains("out of range"), "{err}");
    assert!(game.set_scene(SceneValue::Sun, Value::Switch(false), 1.0, Ease::Linear).is_err(), "no blend for a switch");
}

#[test]
fn a_script_reads_and_sets_the_scene_and_the_check_knows_the_names() {
    let dir = std::env::temp_dir().join("lumel-scene-props-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_start()\n  local a = get_scene(\"sun_angle\")\n  print(a[1], a[2], get_scene(\"sun\"))\n\
                  set_scene(\"sun_angle\", [90, 20])\n  set_scene(\"ambient_brightness\", 0, 1, \"out\")\n\
                  set_scene(\"sun-shadows\", false)\nend\n";
    std::fs::write(dir.join("sky.script"), script).unwrap();
    let (scene_file, problems) = crate::scene_file::parse("lumel scene 1\nsun-angle 10 30\nscript sky.script\n");
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    steps(&mut game, 61);
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    assert_eq!(game.script_lines().log, ["10 30 true"]);
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[90.0, 20.0]));
    assert_eq!(number(&game, SceneValue::AmbientBrightness), 0.0, "blended to 0 over 1 s");
    assert_eq!(game.scene().env.ambient, Vec3::ZERO);
    assert!(!game.scene().env.sun_shadows);
    let schema = &crate::game::schema::SCHEMA;
    for (source, wanted) in [
        ("set_scene(\"sun_brightnes\", 1)", "did you mean sun_brightness"),
        ("set_scene(\"sun_color\", 1)", "sun_color takes a vec"),
        ("set_scene(\"sun\", true, 2)", "can't blend"),
        ("set_scene(\"fog_density\", 0, 1, \"bouncy\")", "no ease called bouncy"),
        ("local x = get_scene(\"sky\")", "the scene has no property sky"),
    ] {
        let problems = crate::script::check(&format!("function f()\n{source}\nend\n"), schema);
        assert!(problems.iter().any(|p| p.error && p.what.contains(wanted)), "{source}: {problems:?}");
    }
    let bad = crate::script::check("function f()\nset_scene(\"sun_color\", vec(1, 0.5, 0), 2, \"in\")\nend\n", schema);
    assert!(bad.iter().all(|p| !p.error), "{bad:?}");
}

#[test]
fn a_scene_track_moves_the_sun_at_exact_steps() {
    let mut game =
        world("track day\n  scene\n  key 0 sun-angle 0 10\n  key 2 sun-angle 90 50\n  key 2 sun-brightness 0.5\n");
    steps(&mut game, 5);
    assert_eq!(game.scene_property(SceneValue::SunAngle), default_value(SceneValue::SunAngle), "waits for play-track");
    run(&mut game, "play-track day");
    steps(&mut game, 60);
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[45.0, 30.0]), "half way at 1 s");
    assert_eq!(game.scene().env.sun_dir, sun_direction(45.0, 30.0), "the shadows' sun follows it");
    steps(&mut game, 70);
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[90.0, 50.0]), "ends on its last keys");
    run(&mut game, "set scene sun-angle 10 10");
    steps(&mut game, 2);
    assert_eq!(game.scene_property(SceneValue::SunAngle), Value::numbers(&[10.0, 10.0]), "an ended track lets go");
}

#[test]
fn an_unset_sun_color_is_white_under_the_physical_sky_and_a_set_one_stays() {
    let white = Value::numbers(&[1.0, 1.0, 1.0]);
    let game = world("sky-model physical\nsun-brightness 2\n");
    assert_eq!(game.scene_property(SceneValue::SunColor), white);
    assert_eq!(game.scene().env.atmosphere.sun, Vec3::splat(2.0), "the air colors it, not the sun itself");
    let mut game = world("sun-color 1 0.5 0.5\nsky-model physical\n");
    assert_eq!(game.scene().env.atmosphere.sun, Vec3::new(1.0, 0.5, 0.5) * SUN_BRIGHTNESS, "a set color stays");
    // Back to the gradient without a set color: its warm default again.
    let mut plain = world("sky-model physical\n");
    run(&mut plain, "set scene sky-model gradient");
    assert_eq!(plain.scene_property(SceneValue::SunColor), default_value(SceneValue::SunColor));
    assert_eq!(plain.scene().env.atmosphere.sun, SUN_COLOR * SUN_BRIGHTNESS);
    run(&mut game, "set scene sky-model gradient");
    assert_eq!(game.scene().env.atmosphere.sun, Vec3::new(1.0, 0.5, 0.5) * SUN_BRIGHTNESS);
}

#[test]
fn the_physical_sky_is_scene_lines_and_set_scene_and_the_air_dims_the_sun() {
    let mut game = world(
        "sky-model physical\nsun-color 1 1 1\nsun-brightness 2\nsun-angle 0 30\nrayleigh-scattering 5 13 30\n\
         mie-anisotropy 0.7\nplanet-radius 3000\nsky-brightness 1.5\nsun-disc-size 2\n",
    );
    let a = game.scene().env.atmosphere;
    assert!(a.physical && a.rayleigh == Vec3::new(5.0, 13.0, 30.0) && a.mie_g == 0.7 && a.planet_radius == 3000.0);
    assert_eq!((a.brightness, a.sun_size, a.sun), (1.5, 2.0, Vec3::splat(2.0)));
    let lit = game.scene().env.sun_color;
    assert!(lit.x < 2.0 && lit.z < lit.x, "sunlight crosses the air, losing blue most: {lit:?}");
    // Every sky property reads back what set scene gave it, in file units.
    for (p, v) in [
        (SceneValue::SkyModel, Value::Name("gradient".into())),
        (SceneValue::AtmosphereHeight, Value::numbers(&[60.0])),
        (SceneValue::RayleighHeight, Value::numbers(&[7.0])),
        (SceneValue::MieScattering, Value::numbers(&[20.0])),
        (SceneValue::MieAbsorption, Value::numbers(&[2.0])),
        (SceneValue::MieHeight, Value::numbers(&[2.0])),
        (SceneValue::OzoneAbsorption, Value::numbers(&[0.5, 2.0, 0.1])),
        (SceneValue::GroundAlbedo, Value::numbers(&[0.1, 0.2, 0.3])),
        (SceneValue::SunDiscBrightness, Value::numbers(&[50.0])),
        (SceneValue::AerialScale, Value::numbers(&[40.0])),
    ] {
        game.set_scene(p, v.clone(), 0.0, crate::control::command::Ease::Linear).unwrap();
        assert_eq!(game.scene_property(p), v, "{}", p.name());
    }
    let env = game.scene().env;
    assert!(!env.atmosphere.physical && env.sun_color == Vec3::splat(2.0), "the gradient's sun is as set");
    assert_eq!((env.atmosphere.mie_height, env.atmosphere.ground_albedo), (2.0, Vec3::new(0.1, 0.2, 0.3)));
    let linear = crate::control::command::Ease::Linear;
    assert!(game.set_scene(SceneValue::SkyModel, Value::Name("pretty".into()), 0.0, linear).is_err());
    assert!(game.set_scene(SceneValue::MieAnisotropy, Value::numbers(&[1.5]), 0.0, linear).is_err());
    // A track or a blend moves them like any number.
    run(&mut game, "set scene sky-brightness 3 1");
    steps(&mut game, 30);
    let b = number(&game, SceneValue::SkyBrightness);
    assert!(b > 1.5 && b < 3.0, "{b}");
}

#[test]
fn ambient_occlusion_and_contact_shadows_are_scene_lines_and_set_scene() {
    let mut game = world(
        "ao on\nao-intensity 1.5\nao-radius 2\nao-thickness 0.3\nao-samples 3 6\ncontact-shadows on\n\
         contact-shadow-length 0.8\ncontact-shadow-thickness 0.1\ncontact-shadow-intensity 0.7\ncontact-shadow-steps 16\n",
    );
    let (ao, c) = (game.scene().env.ao, game.scene().env.contact);
    assert!(ao.on && ao.drawn() && (ao.intensity, ao.radius, ao.thickness) == (1.5, 2.0, 0.3));
    assert_eq!((ao.slices, ao.steps), (3, 6));
    assert!(c.on && (c.length, c.thickness, c.intensity, c.steps) == (0.8, 0.1, 0.7, 16));
    // Off, or intensity 0: not drawn.
    run(&mut game, "set scene ao-intensity 0");
    run(&mut game, "set scene contact-shadows off");
    steps(&mut game, 1);
    assert!(!game.scene().env.ao.drawn() && !game.scene().env.contact.drawn());
    // A blend moves them like any number; a world without the lines has them off.
    run(&mut game, "set scene ao-radius 4 1");
    steps(&mut game, 30);
    let r = number(&game, SceneValue::AoRadius);
    assert!(r > 2.0 && r < 4.0, "{r}");
    assert!(!world("").scene().env.ao.on && !world("").scene().env.contact.on);
}

#[test]
fn fog_lines_decide_its_height_light_and_volume_and_blend_like_any_number() {
    let mut game = world(
        "fog-height 2\nfog-falloff 0.3\nfog-anisotropy -0.2\nfog-light 1.5\nfog-albedo 1 0.5 0.25\n\
         fog-distance 80\nfog-quality high\nfog-noise 0.4\nfog-noise-size 7\n",
    );
    let fog = game.scene().env.fog;
    assert_eq!((fog.height, fog.falloff, fog.anisotropy, fog.light), (2.0, 0.3, -0.2, 1.5));
    assert_eq!((fog.albedo, fog.distance, fog.noise, fog.noise_size), (Vec3::new(1.0, 0.5, 0.25), 80.0, 0.4, 7.0));
    assert_eq!(fog.quality, crate::scene::FogQuality::High);
    assert!(fog.lit());
    assert_eq!(game.scene_property(SceneValue::FogQuality), Value::Name("high".into()));
    // fog-light 0 turns the light volume off; a blend moves it like any number.
    run(&mut game, "set scene fog-light 0");
    assert!(!game.scene().env.fog.lit());
    run(&mut game, "set scene fog-light 2 1");
    steps(&mut game, 30);
    let light = number(&game, SceneValue::FogLight);
    assert!(light > 0.5 && light < 2.0, "{light}");
    let linear = crate::control::command::Ease::Linear;
    assert!(game.set_scene(SceneValue::FogQuality, Value::Name("ultra".into()), 0.0, linear).is_err());
}
