//! Tests for rules: the property table, every command, event order, the
//! cascade cap, tweens at exact steps and between frames, spawn, destroy,
//! slot reuse, attach, carrying, the API and replays.

use super::props::{row, ObjectValue, Setter, Value};
use super::*;
use crate::control::command::Shape;
use crate::control::{Input, Mode, Player};
use crate::render::RenderSettings;

/// A world from scene lines (after the header and a start far from everything).
fn world(lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

/// A flying player at (x, 1, z) from time 0.
fn player_at(x: f32, z: f32) -> Player {
    Player::new(Camera::new(Vec3::new(x, 1.0, z)), 0.0, false)
}

/// One step with the player at (x, 1, z); the step's events as text.
fn step_at(game: &mut Game, player: &mut Player, x: f32, z: f32) -> Vec<String> {
    player.camera.position = Vec3::new(x, 1.0, z);
    advance(player, game, &Input::default(), &mut RenderSettings::default()).iter().map(|e| e.to_string()).collect()
}

/// `n` steps far away from everything.
fn wait(game: &mut Game, player: &mut Player, n: usize) -> Vec<String> {
    (0..n).flat_map(|_| step_at(game, player, 0.0, 50.0)).collect()
}

fn prop(name: &str) -> ObjectValue {
    ObjectValue::from_name(name).unwrap()
}

fn get(game: &Game, name: &str, p: &str) -> Value {
    game.property(game.find(name).unwrap_or_else(|| panic!("no {name}")), prop(p)).unwrap()
}

fn v3(x: f32, y: f32, z: f32) -> Value {
    Value::numbers(&[x, y, z])
}

fn at(game: &Game, name: &str) -> Vec3 {
    match get(game, name, "at") {
        Value::Numbers([x, y, z, _]) => Vec3::new(x, y, z),
        v => panic!("{v:?}"),
    }
}

/// The last step's events as text.
fn fired(game: &Game) -> Vec<String> {
    assert_eq!(game.events().len(), game.event_lines().len());
    game.event_lines().to_vec()
}

#[test]
fn every_field_is_a_property_or_says_why_not() {
    // No `..` below: a new field stops this compiling until it is listed
    // here, as a property (by its name in the table) or with why it is not one.
    let game = world("object a\n  shape box\n");
    let t = game.get(game.find("a").unwrap()).unwrap().clone();
    let Thing {
        name: _,        // name (read-only)
        at: _,          // at (with the object's position)
        object,         // below
        collectible: _, // collectible
        kill: _,        // kill
        triggers: _,    // not a property: what touching does (trigger lines; rules do it now)
        spawner: _,     // not a property: a spawner's timer (spawner lines)
        template: _,    // not a property: templates are not in the world
        solid: _,       // solid
        local_box: _,   // not a property: the mesh's box
        touching: _,    // not a property: the touch state of the last step
        rules: _,       // not a property: the on lines
        hidden: _,      // visible
        solid_as: _,    // not a property: what solid on collides as
        link: _,        // parent (read-only; attach and detach change it)
        copies: _,      // not a property: names spawn's copies
        commands: _,    // not a property: what touching runs (set/add lines; `on touched` does it too)
        physics: _, // mass, bounce, friction (and velocity, asleep from the body); body is chosen when the scene loads
        script: _,  // not a property: its script file (script lines)
        felt: _,    // not a property: whether a script listens for touching it
        anim: _,    // clip values, per clip: set_clip and get_clip, clip lines (`anim.rs`)
        walker: _,  // not a property: its walker line (walk, grounded, ground, blocked are its body's)
        collides: _, // collides-with
        touched_by: _, // touched-by
        touch_reach: _, // touch-reach
    } = t; // tags: the game keeps them by slot (`tags.rs`)
    let crate::scene::Object {
        name: _,           // name
        mesh: _,           // not a property: the shape is chosen when the scene loads
        position: _,       // at
        rotation: _,       // turn
        scale: _,          // size
        spin: _,           // spin
        slide: _,          // not a property: the mover (start and stop commands drive it)
        material,          // below
        casts_shadow: _,   // shadow
        layers: _,         // layers
        opacity: _,        // opacity
        shadow_opacity: _, // shadow-opacity
        order: _,          // order
    } = object.unwrap();
    let crate::scene::Material {
        color: _,   // color
        pattern: _, // not a property: checker and texture are chosen when the scene loads
        finish: _,  // below
    } = material;
    let crate::scene::Finish {
        metallic: _,            // metallic
        roughness: _,           // roughness
        reflectance: _,         // reflectance
        emissive: _,            // emissive
        emissive_brightness: _, // emissive-brightness
        normal_scale: _,        // normal-scale
        occlusion_strength: _,  // occlusion-strength
        cutout: _,              // cutout
        maps: _,                // not a property: the map images are chosen when the scene loads
    } = *material.finish();
    // An object's light part, kept by slot (`lights.rs`).
    let super::lights::LightPart { light, shine: _ /* shine */ } =
        super::lights::LightPart::new(crate::scene::LightKind::Spot);
    let crate::scene::Light {
        name: _,       // its object's name
        kind: _,       // light
        color: _,      // light-color
        brightness: _, // brightness
        range: _,      // range
        cone: _,       // cone
        shadows: _,    // light-shadows
        at: _,         // not a property: its object's at
        aim: _,        // aim
        on: _,         // not a property: the drawn object it rides
        volumetric: _, // volumetric
        shape: _,      // light-shape
        size: _,       // light-size
        two_sided: _,  // light-two-sided
        roll: _,       // light-roll
    } = light;
    // An object's particle part, kept by slot (`particles.rs`).
    let crate::particles::Emitter {
        on: _,         // particles
        rate: _,       // particle-rate
        burst: _,      // particle-burst
        life: _,       // particle-life
        speed: _,      // particle-speed
        direction: _,  // particle-direction
        spread: _,     // particle-spread
        gravity: _,    // particle-gravity
        drag: _,       // particle-drag
        size: _,       // particle-size
        color: _,      // particle-color
        color_end: _,  // particle-color-end
        brightness: _, // particle-brightness
        lit: _,        // particle-lit
        opacity: _,    // particle-opacity
        blend: _,      // particle-blend
        area: _,       // particle-area
        area_shape: _, // particle-area-shape
        space: _,      // particle-space
        max: _,        // particle-max
        seed: _,       // particle-seed
        stretch: _,    // particle-stretch
        soft: _,       // particle-soft
    } = crate::particles::Emitter::default();
    let particle_names = crate::control::object_value::PARTICLE_PROPERTIES.map(|p| p.name());
    let listed = [
        "light",
        "shine",
        "light-color",
        "brightness",
        "range",
        "aim",
        "cone",
        "light-shadows",
        "volumetric",
        "light-shape",
        "light-size",
        "light-two-sided",
        "light-roll",
        "name",
        "at",
        "collectible",
        "kill",
        "solid",
        "visible",
        "parent",
        "turn",
        "size",
        "spin",
        "shadow",
        "opacity",
        "shadow-opacity",
        "order",
        "color",
        "metallic",
        "roughness",
        "reflectance",
        "emissive",
        "emissive-brightness",
        "normal-scale",
        "occlusion-strength",
        "cutout",
        "mass",           // physics (and its body's)
        "bounce",         // physics
        "friction",       // physics
        "velocity",       // its body's
        "asleep",         // its body's
        "tags",           // the thing's tags
        "walk",           // its walker body's (`walkers.rs`)
        "grounded",       // its walker body's
        "ground",         // its walker body's
        "blocked",        // its walker body's
        "layers",         // the object's layers
        "collides-with",  // the thing's
        "touched-by",     // the thing's
        "touch-reach",    // the thing's
        "max-speed",      // physics (and its body's)
        "push-out-speed", // physics (and its body's)
    ];
    let mut table: Vec<&str> = ObjectValue::ALL.iter().map(|p| p.name()).collect();
    table.sort_unstable();
    let mut listed = listed.to_vec();
    listed.extend(particle_names);
    listed.push("particle-count"); // not a field: how many particles its swarm holds
    listed.sort_unstable();
    assert_eq!(table, listed, "the table and the fields above name the same properties");
}

#[test]
fn shadow_opacity_follows_opacity_until_it_is_set() {
    let mut game = world("object a\n  shape box\n");
    let a = game.find("a").unwrap();
    let number = |game: &Game, p: &str| match game.property(a, prop(p)).unwrap() {
        Value::Numbers([n, ..]) => n,
        v => panic!("{v:?}"),
    };
    assert_eq!((number(&game, "opacity"), number(&game, "shadow-opacity"), number(&game, "order")), (1.0, 1.0, 0.0));
    game.set_property(a, prop("opacity"), Value::numbers(&[0.3]), 0.0, Ease::Linear).unwrap();
    assert_eq!(number(&game, "shadow-opacity"), 0.3, "follows");
    game.set_property(a, prop("shadow-opacity"), Value::numbers(&[0.8]), 0.0, Ease::Linear).unwrap();
    game.set_property(a, prop("opacity"), Value::numbers(&[0.6]), 0.0, Ease::Linear).unwrap();
    assert_eq!(number(&game, "shadow-opacity"), 0.8, "set: it stays");
    let drawn = game.scene().objects.iter().find(|o| &*o.name == "a").unwrap();
    assert_eq!((drawn.opacity, drawn.shadow_cells()), (0.6, 7), "the drawn object has both: 0.8 of 9 cells");
}

#[test]
fn the_table_is_consistent() {
    for p in ObjectValue::ALL {
        let r = row(p);
        // Physics and walker values aren't drawn: frames between steps have nothing to show of them.
        // Nor are contact values (how far a touch reaches, a body's limits).
        let physics = matches!(
            p,
            ObjectValue::Velocity
                | ObjectValue::Mass
                | ObjectValue::Bounce
                | ObjectValue::Friction
                | ObjectValue::Walk
                | ObjectValue::TouchReach
                | ObjectValue::MaxSpeed
                | ObjectValue::PushOutSpeed
        );
        // Light values live in the game's light parts, not on the drawn object:
        // they change once a step (`lights.rs`), so they have no frame blend.
        let light = matches!(r.set, Setter::Light(_) | Setter::Particles(_));
        let drawn = p.blends() && p.settable() && !physics && !light;
        assert_eq!(r.blend.is_some(), drawn, "{}: drawn number properties blend", p.name());
        let named = matches!(p.shape(), Shape::Name { many: false });
        // What the engine keeps up to date: names, a body's sleep, a swarm's live count, a walker's footing.
        let stepped = matches!(
            p,
            ObjectValue::Asleep | ObjectValue::ParticleCount | ObjectValue::Grounded | ObjectValue::Blocked
        );
        let engine_only = named || stepped;
        assert_eq!(p.settable(), !engine_only, "{}: only names and the engine's own are read-only", p.name());
        assert_eq!(matches!(r.set, Setter::ReadOnly), !p.settable(), "{}", p.name());
        if let Setter::Object(_) = r.set {
            assert!(p.blends() || p == ObjectValue::Shadow, "{}", p.name());
        }
    }
}

#[test]
fn every_settable_property_reads_back_what_was_set() {
    let mut game =
        world("object a\n  shape box\n  at 1 2 3\nobject b\n  shape box\n  at 9 2 3\n  body\nobject c\n  shape box\n  walker\n");
    let (a, b, c) = (game.find("a").unwrap(), game.find("b").unwrap(), game.find("c").unwrap());
    let samples = [
        ("light", "spot"), // first: the light lines below need it
        ("shine", "off"),
        ("light-color", "0.5 0.25 1"),
        ("brightness", "40"),
        ("range", "7.5"),
        ("aim", "0 -1 0.5"),
        ("cone", "20 35"),
        ("light-shadows", "on"),
        ("volumetric", "2.5"),
        ("light-shape", "rect"),
        ("light-size", "1.5 0.5"),
        ("light-two-sided", "on"),
        ("light-roll", "30"),
        ("at", "4 5 6"),
        ("turn", "10 20 30"),
        ("size", "2 3 4"),
        ("color", "0.1 0.2 0.3"),
        ("metallic", "1"),
        ("roughness", "0.35"),
        ("reflectance", "0.25"),
        ("emissive", "1 0.5 0.25"),
        ("emissive-brightness", "12.5"),
        ("normal-scale", "0.75"),
        ("occlusion-strength", "0.5"),
        ("cutout", "0.25"),
        ("shadow", "off"),
        ("opacity", "0.25"),
        ("shadow-opacity", "0.5"),
        ("order", "-3"),
        ("visible", "off"),
        ("solid", "off"),
        ("spin", "0 1 0"),
        ("collectible", "on"),
        ("kill", "on"),
        ("velocity", "1 2 3"),
        ("mass", "7"),
        ("bounce", "0.5"),
        ("friction", "1.5"),
        ("tags", "enemy loot"),
        ("particles", "off"), // first of the particle lines: they need it
        ("particle-rate", "25"),
        ("particle-burst", "12"),
        ("particle-life", "0.5 2"),
        ("particle-speed", "1 3"),
        ("particle-direction", "0 0 1"),
        ("particle-spread", "30"),
        ("particle-gravity", "0 -9.8 0"),
        ("particle-drag", "0.5"),
        ("particle-size", "0.1 0.4 0.6 1"),
        ("particle-color", "1 0.5 0.25"),
        ("particle-color-end", "0.25 0.25 0.25"),
        ("particle-brightness", "4"),
        ("particle-lit", "0.75"),
        ("particle-opacity", "0 1 0.5 0"),
        ("particle-blend", "1"),
        ("particle-area", "2 0 2"),
        ("particle-area-shape", "ball"),
        ("particle-space", "local"),
        ("particle-max", "500"),
        ("particle-seed", "7"),
        ("particle-stretch", "0.05"),
        ("particle-soft", "0.5"),
        ("walk", "1 0 -2.5"),
        ("layers", "default"),
        ("collides-with", "default"),
        ("touched-by", "none"),
        ("touch-reach", "0.5"),
        ("max-speed", "50"),
        ("push-out-speed", "1.5"),
    ];
    for (name, text) in samples {
        let p = prop(name);
        let id = match name {
            "velocity" | "mass" => b,
            "walk" => c,
            _ => a,
        };
        let words: Vec<&str> = text.split(' ').collect();
        let value = p.read(&words).unwrap();
        game.set_property(id, p, value.clone(), 0.0, Ease::Linear).unwrap();
        let back = game.property(id, p).unwrap();
        let close = match (&back, &value) {
            (Value::Numbers(a), Value::Numbers(b)) => a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4),
            _ => false,
        };
        assert!(back == value || close, "{name}: {back:?} vs {value:?}");
        assert_eq!(p.text(&value), text, "{name} writes back as read");
    }
    let settable = ObjectValue::ALL.iter().filter(|p| p.settable()).count();
    assert_eq!(samples.len(), settable, "every settable property is tried");
    let id = a;
    assert!(game.dirty, "visible off takes it out of the drawn scene");
    let err = game.set_property(id, prop("color"), v3(2.0, 0.0, 0.0), 0.0, Ease::Linear);
    assert!(err.unwrap_err().contains("out of range"));
    assert!(game.set_property(id, prop("name"), Value::Name("b".into()), 0.0, Ease::Linear).is_err());
    assert!(game.set_property(id, prop("kill"), Value::numbers(&[1.0]), 0.0, Ease::Linear).is_err(), "wrong type");
    // add: every number moves, kept in range.
    game.add_property(id, prop("color"), [0.5, 0.5, 2.0, 0.0]).unwrap();
    assert_eq!(get(&game, "a", "color"), v3(0.6, 0.7, 1.0));
    assert!(game.add_property(id, prop("kill"), [1.0; 4]).is_err(), "switches can't be added to");
    let shapeless = world("object s\n  spawner 1 1 s\n");
    let err = shapeless.property(shapeless.find("s").unwrap(), prop("color")).unwrap_err();
    assert!(err.contains("has no shape"), "{err}");
}

#[test]
fn a_tween_is_exact_at_every_step_for_each_ease() {
    for (ease, mid) in [("linear", 2.0), ("in-out", 2.0), ("in", 1.0), ("out", 3.0)] {
        // 4 m up over 1 s (60 steps): halfway along, each ease is here.
        let mut game =
            world(&format!("object door\n  shape box\n  at 0 0 0\n  on event go set object self at 0 4 0 1 {ease}\n"));
        let mut p = player_at(0.0, 50.0);
        game.emit_event("go", None);
        wait(&mut game, &mut p, 1);
        assert_eq!(at(&game, "door").y, 0.0, "{ease}: the step it starts in, it is still there");
        wait(&mut game, &mut p, 30);
        assert!((at(&game, "door").y - mid).abs() < 1e-5, "{ease}: {:?}", at(&game, "door"));
        let u = 1.0f32 / 60.0;
        let first = Ease::from_name(ease).unwrap().apply(u) * 4.0;
        let mut g2 = world(&format!("object door\n  shape box\n  on event go set object self at 0 4 0 1 {ease}\n"));
        g2.emit_event("go", None);
        wait(&mut g2, &mut p, 2);
        assert_eq!(at(&g2, "door").y, first, "{ease}: one step in, worked out from the start, not added up");
        wait(&mut game, &mut p, 29);
        assert!(at(&game, "door").y < 4.0, "{ease}: not there one step before the end");
        wait(&mut game, &mut p, 1);
        assert_eq!(at(&game, "door"), Vec3::new(0.0, 4.0, 0.0), "{ease} ends exactly");
        assert_eq!(fired(&game), ["finished at door"], "{ease}: finished in the step it ends");
        wait(&mut game, &mut p, 5);
        assert_eq!(at(&game, "door"), Vec3::new(0.0, 4.0, 0.0), "it stays");
        assert!(game.rules.channels.is_empty(), "dropped the step after it ended");
    }
}

#[test]
fn a_new_set_starts_from_where_it_is_and_seconds_zero_is_now() {
    let mut game = world(
        "object door\n  shape box\n  on event up set object self at 0 6 0 1\n  on event down set object self at 0 0 0 1\n  \
         on event snap set object self at 5 5 5\n",
    );
    let mut p = player_at(0.0, 50.0);
    game.emit_event("up", None);
    wait(&mut game, &mut p, 31); // 30 steps of 60: y = 3
    assert!((at(&game, "door").y - 3.0).abs() < 1e-5);
    // Sent between steps, it runs in step 32, after the up tween moved to 6 * 31 / 60 = 3.1.
    game.emit_event("down", None);
    wait(&mut game, &mut p, 31);
    assert!((at(&game, "door").y - 1.55).abs() < 1e-5, "halfway from 3.1 to 0: {:?}", at(&game, "door"));
    assert_eq!(game.rules.channels.len(), 1, "one channel per property");
    game.emit_event("snap", None);
    wait(&mut game, &mut p, 1);
    assert_eq!(at(&game, "door"), Vec3::new(5.0, 5.0, 5.0));
    assert!(game.rules.channels.is_empty(), "a set now ends the running channel");
    wait(&mut game, &mut p, 40);
    assert_eq!(at(&game, "door"), Vec3::new(5.0, 5.0, 5.0));
}

#[test]
fn frames_between_steps_show_the_tween_in_between_and_leave_the_world_alone() {
    let mut game = world("object door\n  shape box\n  on event go set object self at 0 6 0 1\n");
    let mut p = player_at(0.0, 50.0);
    game.emit_event("go", None);
    wait(&mut game, &mut p, 11); // made in step 1; at step 11 it is 10/60 of the way
    let before = game.summary();
    game.blend_frame(0.5, p.time());
    let drawn = game.scene().objects[0].position.y;
    assert!((drawn - 6.0 * 9.5 / 60.0).abs() < 1e-5, "half a step before step 11's value: {drawn}");
    assert_eq!(game.summary(), before, "only the drawn scene changed");
    game.blend_frame(1.0, p.time());
    assert_eq!(game.scene().objects[0].position.y, at(&game, "door").y, "a whole step is the step's value");
    wait(&mut game, &mut p, 1);
    assert_eq!(
        game.scene().objects[0].position,
        game.get(game.find("door").unwrap()).unwrap().object.as_ref().unwrap().position
    );
    // A world without tweens or attachments: nothing to do.
    let mut plain = world("object a\n  shape box\n  spin 0 1 0\n");
    let scene = format!("{:?}", plain.scene().objects);
    plain.blend_frame(0.5, 0.3);
    assert_eq!(format!("{:?}", plain.scene().objects), scene);
}

#[test]
fn events_run_in_a_fixed_order_through_the_phases_of_a_step() {
    // In one step: start, then timers in file order, then a finished tween,
    // then touches in slot order (touched, collected), then what the rules caused.
    let mut game = world(
        "timer b 0.0167\ntimer a 0.0167\non start emit hello\non timer b emit from-b\non timer a emit from-a\n\
         object first\n  shape box\n  at 0 1 0\n  size 0.5\n  collectible\n  on touched emit touched-first\n\
         object second\n  shape box\n  at 0 1 0\n  size 0.5\n  on touched emit touched-second\n",
    );
    let mut p = player_at(0.0, 0.0);
    // The player starts inside both: entering counts, so step away and back first.
    step_at(&mut game, &mut p, 0.0, 50.0);
    assert_eq!(fired(&game), ["start", "timer b", "timer a", "event hello", "event from-b", "event from-a"]);
    step_at(&mut game, &mut p, 0.0, 0.0);
    assert_eq!(
        fired(&game),
        [
            "touched first",
            "collected first",
            "touched second",
            "event touched-first",
            "event touched-second",
            "destroyed first"
        ]
    );
    step_at(&mut game, &mut p, 0.0, 50.0);
    assert_eq!(fired(&game), ["left second"]);
}

#[test]
fn a_cascade_stops_at_depth_ten_with_an_error() {
    let mut game = world("on event ping emit ping\nobject a\n  shape box\n");
    let mut p = player_at(0.0, 50.0);
    game.emit_event("ping", None);
    let events = wait(&mut game, &mut p, 1);
    let pings: Vec<u8> = game.events().iter().filter(|e| e.kind != EventKind::Start).map(|e| e.depth).collect();
    assert_eq!(pings, (0..=MAX_DEPTH).collect::<Vec<_>>(), "depths 0 to 10");
    let errors: Vec<_> = events.iter().filter(|e| e.starts_with("rule error")).collect();
    assert_eq!(errors.len(), 1, "{events:?}");
    assert!(errors[0].contains("more than 10 deep") && errors[0].contains("event ping"), "{}", errors[0]);
    assert!(wait(&mut game, &mut p, 1).is_empty(), "the next step is quiet again");
    // Fan-out is capped by the total.
    let mut wide = world("on event ping emit ping\non event ping emit ping\nobject a\n  shape box\n");
    wide.emit_event("ping", None);
    let events = wait(&mut wide, &mut p, 1);
    assert!(wide.events().len() <= MAX_EVENTS, "{}", wide.events().len());
    let errors = events.iter().filter(|e| e.starts_with("rule error")).count();
    assert_eq!(errors, 1, "the depth stops 2048 events, said once");
}

#[test]
fn spawn_names_copies_places_them_and_reuses_freed_slots_last_freed_first() {
    let mut game = world(
        "object crate\n  shape box\n  at 0 5 0\n  template\n  on spawned set object self color 1 0 0\n\
         object marker\n  shape box\n  at 7 1 7\n\
         on event make spawn crate\non event there spawn crate at 1 2 3\non event marked spawn crate at marker\n\
         object a\n  shape box\nobject b\n  shape box\n",
    );
    let mut p = player_at(0.0, 50.0);
    for e in ["make", "there", "marked"] {
        game.emit_event(e, None);
    }
    let events = wait(&mut game, &mut p, 1);
    assert!(events.contains(&"spawned crate #1".to_string()) && events.contains(&"spawned crate #3".to_string()));
    assert_eq!(at(&game, "crate #1"), Vec3::new(0.0, 5.0, 0.0), "where the template is");
    assert_eq!(at(&game, "crate #2"), Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(at(&game, "crate #3"), Vec3::new(7.0, 1.0, 7.0), "where the marker is");
    assert_eq!(get(&game, "crate #3", "color"), v3(1.0, 0.0, 0.0), "its spawned rule ran");
    // Free a's slot, then b's: the next copies take b's slot, then a's.
    let (a, b) = (game.find("a").unwrap(), game.find("b").unwrap());
    game.destroy(a);
    wait(&mut game, &mut p, 1);
    game.destroy(b);
    wait(&mut game, &mut p, 1);
    game.emit_event("make", None);
    game.emit_event("make", None);
    wait(&mut game, &mut p, 1);
    let (c4, c5) = (game.find("crate #4").unwrap(), game.find("crate #5").unwrap());
    assert_eq!((c4.index, c5.index), (b.index, a.index), "last freed first");
    assert!(game.get(a).is_none() && game.get(b).is_none(), "the old IDs stay dead");
}

#[test]
fn destroy_waits_for_the_end_of_the_step_and_takes_what_is_attached() {
    let mut game = world(
        "on start attach wheel to cart\non start attach hub to wheel\n\
         object cart\n  shape box\n  at 0 1 0\n  size 0.5\n  on touched destroy self\n  \
         on destroyed spawn puff at self\n  on destroyed set object self color 0 0 1\n\
         object wheel\n  shape box\n  at 0 0 2\n  on destroyed spawn puff at self\n\
         object hub\n  shape box\n  at 0 0 3\nobject puff\n  shape box\n  template\n",
    );
    let mut p = player_at(0.0, 50.0);
    wait(&mut game, &mut p, 1);
    assert_eq!(get(&game, "hub", "parent"), Value::Name("wheel".into()));
    let events = step_at(&mut game, &mut p, 0.0, 0.0);
    assert_eq!(
        fired(&game),
        ["touched cart", "destroyed cart", "destroyed wheel", "destroyed hub", "spawned puff #1", "spawned puff #2"]
    );
    assert!(events.contains(&"destroyed cart".to_string()) && events.contains(&"destroyed hub".to_string()));
    assert!(!events.iter().any(|e| e.starts_with("rule error")), "self was still there for its rules: {events:?}");
    assert_eq!(at(&game, "puff #1"), Vec3::new(0.0, 1.0, 0.0), "made where the cart was");
    assert_eq!(at(&game, "puff #2"), Vec3::new(0.0, 0.0, 2.0));
    assert!(game.find("cart").is_none() && game.find("wheel").is_none() && game.find("hub").is_none());
    assert!(game.rules.linked.is_empty());
}

#[test]
fn an_attached_object_keeps_its_place_and_follows_movers_and_spinners() {
    let mut game = world(
        "object cart\n  shape box\n  at 0 0 0\n  mover 6 0 0 1\nobject lamp\n  shape ball\n  at 0 1 0\n  size 0.2\n\
         object wheel\n  shape box\n  at 2 0 0\n  spin 0 1 0\nobject rim\n  shape box\n  at 3 0 0\n\
         on start attach lamp to cart\non start attach rim to wheel\non event off detach lamp\n",
    );
    let mut p = player_at(0.0, 50.0);
    let turns = |game: &Game| match (get(game, "rim", "turn"), get(game, "wheel", "turn")) {
        (Value::Numbers(rim), Value::Numbers(wheel)) => rim[1] - wheel[1],
        _ => panic!(),
    };
    wait(&mut game, &mut p, 1);
    assert!((at(&game, "lamp") - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5, "it kept its world place");
    let offset = at(&game, "lamp") - at(&game, "cart");
    let turned = turns(&game);
    wait(&mut game, &mut p, 17);
    let cart = at(&game, "cart");
    assert!(cart.x > 1.0, "the cart moved: {cart:?}");
    assert!((at(&game, "lamp") - (cart + offset)).length() < 1e-4, "{:?}", at(&game, "lamp"));
    // The rim keeps 1 m from the spinning wheel's centre and turns with it.
    let rim = at(&game, "rim") - Vec3::new(2.0, 0.0, 0.0);
    assert!((rim.length() - 1.0).abs() < 1e-4 && rim.x < 0.99, "it went round: {rim:?}");
    assert!((turns(&game) - turned).abs() < 6e-3, "it turns as the wheel does (degrees)");
    game.emit_event("off", None);
    wait(&mut game, &mut p, 1);
    let left = at(&game, "lamp");
    wait(&mut game, &mut p, 10);
    assert_eq!(at(&game, "lamp"), left, "detached, it stays");
    assert_eq!(get(&game, "lamp", "parent"), Value::Name("none".into()));
    // No loops.
    let (cart, lamp) = (game.find("cart").unwrap(), game.find("lamp").unwrap());
    game.attach(lamp, cart).unwrap();
    assert!(game.attach(cart, lamp).unwrap_err().contains("can't be attached"));
    assert!(game.attach(cart, cart).is_err());
}

#[test]
fn frames_between_steps_show_attached_objects_on_their_moving_parent() {
    let mut game = world(
        "on start attach lamp to cart\nobject cart\n  shape box\n  mover 6 0 0 1\nobject lamp\n  shape box\n  at 0 1 0\n",
    );
    let mut p = player_at(0.0, 50.0);
    wait(&mut game, &mut p, 2);
    let offset = at(&game, "lamp") - at(&game, "cart");
    let before = game.summary();
    let frame = p.time() - 0.5 / 60.0;
    game.blend_frame(0.5, frame);
    let cart = game.scene().objects[0].position_at(frame);
    let lamp = game.scene().objects[1].position_at(frame);
    assert!(cart.x < at(&game, "cart").x, "the frame is before the step");
    assert!((lamp - (cart + offset)).length() < 1e-5, "the lamp is on the cart in the frame too: {lamp:?} {cart:?}");
    assert_eq!(game.summary(), before);
}

#[test]
fn a_walking_player_rides_what_a_tween_moves() {
    let text = "player walk\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n\
                object lift\n  shape box\n  at 0 0.25 0\n  size 4 0.5 4\n  on event up set object self at 0 3.25 0 1\n";
    let (scene_file, _) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 2.1 0 0 0\n{text}"));
    let mut game = Game::from_scene_file(&scene_file, Path::new(".")).unwrap();
    let mut p = Player::new(scene_file.start_camera(), 0.0, false);
    p.set_mode(Mode::Walk);
    let mut settings = RenderSettings::default();
    for _ in 0..30 {
        advance(&mut p, &mut game, &Input::default(), &mut settings);
    }
    let lift = game.find("lift").map(|id| id.index);
    assert_eq!(p.walker.standing_on, lift, "standing on the lift");
    let feet = p.camera.position.y;
    game.emit_event("up", None);
    for _ in 0..70 {
        advance(&mut p, &mut game, &Input::default(), &mut settings);
        assert_eq!(p.walker.standing_on, lift, "still on it at y {}", p.camera.position.y);
    }
    assert!((p.camera.position.y - (feet + 3.0)).abs() < 0.01, "carried up 3 m: {} from {feet}", p.camera.position.y);
}

#[test]
fn moved_solids_collide_where_they_are_now() {
    let mut game = world("object wall\n  shape box\n  on event go set object self at 10 0 0\n");
    let mut p = player_at(0.0, 50.0);
    let near = |game: &Game, x: f32| {
        let area = Aabb::new(Vec3::new(x - 0.1, -0.1, -0.1), Vec3::new(x + 0.1, 0.1, 0.1));
        game.solids().near(&area, &|slot| game.shape(slot, 0.0)).len()
    };
    assert_eq!((near(&game, 0.0), near(&game, 10.0)), (1, 0));
    game.emit_event("go", None);
    wait(&mut game, &mut p, 1);
    assert_eq!((near(&game, 0.0), near(&game, 10.0)), (0, 1));
}

#[test]
fn rule_errors_are_said_and_the_game_goes_on() {
    let mut game = world(
        "object a\n  shape box\n  on event go set object b at 1 1 1\n  on event go start self\n  \
         on event go set object self at 2 2 2\nobject b\n  shape box\n  on event go destroy self\n",
    );
    let mut p = player_at(0.0, 50.0);
    wait(&mut game, &mut p, 1);
    let b = game.find("b").unwrap();
    game.destroy(b);
    wait(&mut game, &mut p, 1);
    game.emit_event("go", None);
    let events = wait(&mut game, &mut p, 1);
    let errors: Vec<_> = events.iter().filter(|e| e.starts_with("rule error")).collect();
    assert_eq!(errors.len(), 2, "{events:?}");
    assert!(errors[0].contains("there is no 'b'") && errors[1].contains("has no mover"), "{errors:?}");
    assert_eq!(at(&game, "a"), Vec3::new(2.0, 2.0, 2.0), "the next rule still ran");
}

/// Hears every event and answers `ping` by turning its sender red.
struct Painter(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

impl Listener for Painter {
    fn heard(&mut self, game: &mut Game, event: &WorldEvent) {
        self.0.borrow_mut().push(game.event_text(event));
        if event.kind == EventKind::Custom("ping".into()) {
            let id = event.other.unwrap();
            game.set_property(id, ObjectValue::Color, v3(1.0, 0.0, 0.0), 0.5, Ease::Out).unwrap();
            game.emit_event("pong", Some(id));
        }
    }
}

#[test]
fn a_listener_hears_every_event_after_the_rules_and_can_change_the_world() {
    let mut game = world("object a\n  shape box\n  color 0 0 1\n");
    assert!(!game.rules.listening, "a scene without rules records nothing");
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    game.set_listener(Box::new(Painter(heard.clone())));
    let a = game.find("a").unwrap();
    game.emit_event("ping", Some(a));
    let mut p = player_at(0.0, 50.0);
    wait(&mut game, &mut p, 1);
    assert_eq!(*heard.borrow(), ["event ping", "start", "event pong"], "sent before the step, so first");
    assert_eq!(game.events()[2].depth, 1, "what the listener caused is one deeper");
    wait(&mut game, &mut p, 30);
    assert_eq!(get(&game, "a", "color"), v3(1.0, 0.0, 0.0));
}

#[test]
fn the_same_inputs_give_the_same_world_with_rules_at_every_step() {
    let text = std::fs::read_to_string("scenes/rules.scene").unwrap();
    let scene_file = crate::scene_file::parse(&text).0;
    let run = || {
        let mut game = Game::from_scene_file(&scene_file, Path::new("scenes")).unwrap();
        let mut p = Player::new(scene_file.start_camera(), 1.0, false);
        let mut settings = RenderSettings::default();
        let mut states = Vec::new();
        for i in 0..240 {
            let input = if i < 160 { Input::default().hold(crate::control::Key::W) } else { Input::default() };
            let events = advance(&mut p, &mut game, &input, &mut settings);
            states.push((game.summary(), events, p));
        }
        states
    };
    let (a, b) = (run(), run());
    assert!(a.iter().zip(&b).all(|(x, y)| x == y), "two runs differ");
    let last = &a.last().unwrap().0;
    assert!(last.contains("lantern #4") && !last.contains("glass wall"), "{last}");
}

#[test]
fn a_scene_without_rules_records_nothing_and_steps_as_before() {
    let mut game = world("object coin\n  shape box\n  at 0 1 0\n  size 0.5\n  collectible\n");
    let mut p = player_at(0.0, 50.0);
    wait(&mut game, &mut p, 1);
    let events = step_at(&mut game, &mut p, 0.0, 0.0);
    assert_eq!(events, ["collected coin"]);
    assert!(game.events().is_empty() && game.rules.channels.is_empty() && game.rules.linked.is_empty());
}

#[test]
fn bindings_and_touches_run_object_commands_without_any_on_line() {
    use crate::control::bind::Button;
    let mut game = world(
        "bind e spawn crate at 0 3 0\nbind wheel add object door at 0 0.5 0\nbind r destroy door\n\
         object door\n  shape box\n  at 0 0 -9\nobject pad\n  shape box\n  at 0 1 0\n  size 0.5\n  \
         set object self color 1 0 0\n  set object door visible off\nobject crate\n  shape box\n  template\n",
    );
    let mut p = player_at(0.0, 50.0);
    fn press(game: &mut Game, p: &mut Player, f: &dyn Fn(&mut Input)) -> Vec<String> {
        let mut input = Input::default();
        f(&mut input);
        p.camera.position = Vec3::new(0.0, 1.0, 50.0);
        advance(p, game, &input, &mut RenderSettings::default()).iter().map(|e| e.to_string()).collect()
    }
    let events = press(&mut game, &mut p, &|i| i.bound_down = Button::from_name("e").unwrap().bit());
    assert_eq!(events, ["spawned crate #1"]);
    assert_eq!(at(&game, "crate #1"), Vec3::new(0.0, 3.0, 0.0));
    press(&mut game, &mut p, &|i| i.wheel = 3);
    assert_eq!(at(&game, "door"), Vec3::new(0.0, 1.5, -9.0), "three notches, scaled like a camera's add");
    // Touching the pad runs its own set lines: self is the pad.
    let events = step_at(&mut game, &mut p, 0.0, 0.0);
    assert!(events.iter().any(|e| e == "pad ran set object self color 1 0 0"), "{events:?}");
    assert_eq!(get(&game, "pad", "color"), v3(1.0, 0.0, 0.0));
    assert_eq!(get(&game, "door", "visible"), Value::Switch(false));
    let events = press(&mut game, &mut p, &|i| i.bound_down = Button::from_name("r").unwrap().bit());
    assert_eq!(events, ["destroyed door"]);
    assert!(game.find("door").is_none());
    assert!(game.moved_by_rules().iter().any(|n| n == "door"), "what commands change is left out of the still world");
}
