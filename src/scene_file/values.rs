//! Reading the values on one line of a scene file: numbers, colors, angles,
//! the start, shapes and every property, each checked against its range. A
//! bad value comes back as a [`Bad`]: its problem kind, what is wrong and the
//! fix. Numbers are read straight as `f32` (angles as `f64` before turning
//! them into radians), so written text reads back exactly.

use super::{Action, Mode, Property, Shape, Solid, Start, BALL_DETAIL, RING_DETAIL, RING_THICKNESS};
use crate::math::Vec3;

/// Largest distance from the world's centre accepted, in metres.
pub(super) const MAX_DISTANCE: f32 = 100_000.0;
/// Largest size or checker tile accepted, in metres.
const MAX_SIZE: f32 = 10_000.0;
/// Largest angle accepted, in degrees (the same as input scripts).
const MAX_DEGREES: f64 = 1_000_000.0;
/// Steepest start pitch, in radians (the camera's own limit).
const MAX_PITCH: f32 = 1.5;
/// Longest time a mover or spawner takes, in seconds.
const MAX_SECONDS: f32 = 3600.0;

/// What is wrong with a line: its problem kind, what, and the fix.
pub(super) type Bad = (&'static str, String, String);

pub(super) fn bad(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Bad {
    (kind, what.into(), fix.into())
}

/// How each keyword is written, for error messages.
fn usage(keyword: &str) -> &'static str {
    match keyword {
        "start" => "start X Y Z YAW PITCH, or start X Y Z look X Y Z",
        "player" => "player walk or player fly",
        "solid" => "solid off or solid box",
        "shape" => {
            "shape box, shape ball, shape ring, shape grid REACH CELLS or shape model FILE (.obj, .gltf or .glb)"
        }
        "at" => "at X Y Z",
        "size" => "size S or size X Y Z",
        "turn" => "turn X Y Z (degrees)",
        "color" => "color R G B (each 0 to 1)",
        "checker" => "checker R G B R G B TILE",
        "texture" => "texture FILE.png",
        "tile" => "tile N or tile U V (repeats, above 0)",
        "shiny" => "shiny STRENGTH POWER (old: roughness and reflectance replace it)",
        "reflect" => "reflect AMOUNT (0 to 1; old: reflectance or metallic replace it)",
        "normal-map" | "occlusion-map" | "metal-rough-map" | "emissive-map" => "normal-map FILE.png",
        "shadow" => "shadow on or shadow off",
        "spin" => "spin X Y Z (radians a second)",
        "mover" => "mover X Y Z SECONDS, or mover X Y Z SECONDS waiting",
        "trigger" => "trigger start NAME, trigger stop NAME, trigger remove NAME or trigger camera CAMERA",
        "spawner" => "spawner SECONDS MAX NAME",
        "sound" => "sound CUE (a sound line's name)",
        "emitter" => "emitter CUE [volume V] [pitch P] [range REF MAX] [bus BUS] [loop on|off]",
        "layer" => "layer NAME... (one or more layer names)",
        "tag" => "tag NAME... (one or more tag names)",
        "gravity" => "gravity X Y Z (metres a second squared, each within 1000)",
        "push" => "push NEWTONS (0 to 1000000)",
        "mass" => "mass KG (above 0, at most 1000000)",
        "bounce" => "bounce AMOUNT (0 to 1)",
        "friction" => "friction AMOUNT (0 to 2)",
        "script" => "script FILE.script (relative to the scene file)",
        "script-budget" => "script-budget INSTRUCTIONS (1000 to 100000000)",
        "visible" => "visible on or visible off",
        "parent" => "parent NAME (an object of this file, or a placed piece's part like door3.panel)",
        "use" => "use FILE.piece (relative to this file)",
        _ => "the keyword alone",
    }
}

/// A `script` line's file: one path ending in .script.
pub(super) fn script_file(args: &[&str]) -> Result<String, Bad> {
    let path = args.join(" ");
    if path.is_empty() || !path.to_ascii_lowercase().ends_with(".script") {
        return Err(bad("syntax", "script needs a .script file", format!("write it as {}", usage("script"))));
    }
    Ok(path)
}

/// A `script-budget` line's number.
pub(super) fn script_budget(args: &[&str]) -> Result<u64, Bad> {
    let form =
        || bad("syntax", "script-budget needs one whole number", format!("write it as {}", usage("script-budget")));
    let [n] = args else { return Err(form()) };
    let n: u64 = n.parse().map_err(|_| form())?;
    if !(1000..=100_000_000).contains(&n) {
        return Err(bad("out_of_range", format!("a script budget of {n} is out of range"), "use 1000 to 100000000"));
    }
    Ok(n)
}

fn wrong(keyword: &str) -> Bad {
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {}", usage(keyword)))
}

pub(super) fn number(s: &str) -> Result<f32, Bad> {
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok(v),
        Ok(_) if s.bytes().any(|b| b.is_ascii_digit()) => Err(too_big(s)),
        _ => Err(bad("syntax", format!("'{s}' is not a number"), "write a number like 1.5")),
    }
}

/// A number written right but too big to keep (like 1e40; "inf" is no number at all).
fn too_big(s: &str) -> Bad {
    bad("out_of_range", format!("'{s}' is too big for this field"), "use a smaller number")
}

pub(super) fn whole(s: &str) -> Result<u32, Bad> {
    s.parse::<u32>().map_err(|_| bad("syntax", format!("'{s}' is not a whole number"), "write a whole number like 3"))
}

/// `v` if `ok`, else an out-of-range problem saying what `range` it must be in.
pub(super) fn limit<T: std::fmt::Display>(v: T, ok: bool, what: &str, range: &str) -> Result<T, Bad> {
    if ok {
        Ok(v)
    } else {
        Err(bad("out_of_range", format!("{what} is {v}, but it must be {range}"), format!("use a value {range}")))
    }
}

/// Three numbers, each at most `max` from 0.
fn vec3(args: &[&str], keyword: &str, max: f32) -> Result<Vec3, Bad> {
    let [x, y, z] = args else { return Err(wrong(keyword)) };
    let n = |s: &str| number(s).and_then(|v| limit(v, v.abs() <= max, keyword, &format!("from -{max} to {max}")));
    Ok(Vec3::new(n(x)?, n(y)?, n(z)?))
}

/// An angle written in degrees, as radians.
pub(super) fn degrees(s: &str) -> Result<f32, Bad> {
    let d = match s.parse::<f64>() {
        Ok(d) if d.is_finite() => d,
        Ok(_) if s.bytes().any(|b| b.is_ascii_digit()) => return Err(too_big(s)),
        _ => return Err(bad("syntax", format!("'{s}' is not a number"), "write a number like 45")),
    };
    let d = limit(d, d.abs() <= MAX_DEGREES, "an angle", &format!("from -{MAX_DEGREES} to {MAX_DEGREES} degrees"))?;
    Ok(d.to_radians() as f32)
}

fn color(args: &[&str], keyword: &str) -> Result<Vec3, Bad> {
    let [r, g, b] = args else { return Err(wrong(keyword)) };
    let channel = |s: &str| number(s).and_then(|v| limit(v, (0.0..=1.0).contains(&v), "a color", "from 0 to 1"));
    Ok(Vec3::new(channel(r)?, channel(g)?, channel(b)?))
}

/// The words after `start`.
pub(super) fn start(args: &[&str]) -> Result<Start, Bad> {
    let place = |a: &[&str]| vec3(a, "start", MAX_DISTANCE);
    match args {
        [p @ .., look, tx, ty, tz] if p.len() == 3 && look.eq_ignore_ascii_case("look") => {
            let (position, target) = (place(p)?, place(&[tx, ty, tz])?);
            if position == target {
                return Err(bad("out_of_range", "start looks at its own position", "look at another point"));
            }
            Ok(Start::Look { position, target })
        }
        [x, y, z, yaw, pitch] => {
            let pitch_radians = degrees(pitch)?;
            let pitch = limit(pitch_radians, pitch_radians.abs() <= MAX_PITCH, "the pitch", "within 85 degrees")?;
            Ok(Start::Angles { position: place(&[x, y, z])?, yaw: degrees(yaw)?, pitch })
        }
        _ => Err(wrong("start")),
    }
}

/// The words after `player`.
pub(super) fn mode(args: &[&str]) -> Result<Mode, Bad> {
    let [word] = args else { return Err(wrong("player")) };
    Mode::from_name(word).ok_or_else(|| wrong("player"))
}

/// The words after `gravity`: what pulls physics bodies.
pub(super) fn gravity(args: &[&str]) -> Result<Vec3, Bad> {
    vec3(args, "gravity", 1000.0)
}

/// The words after `push`: the walking player's push on bodies, newtons.
pub(super) fn push(args: &[&str]) -> Result<f32, Bad> {
    let [n] = args else { return Err(wrong("push")) };
    number(n).and_then(|v| limit(v, (0.0..=1_000_000.0).contains(&v), "push", "from 0 to 1000000"))
}

/// One number of a physics line, in `range` (`ok` checks it).
fn amount(args: &[&str], keyword: &str, ok: impl Fn(f32) -> bool, range: &str) -> Result<f32, Bad> {
    let [n] = args else { return Err(wrong(keyword)) };
    number(n).and_then(|v| limit(v, ok(v), keyword, range))
}

/// A property line inside an object: its lowercase keyword and the words after it.
pub(super) fn property(keyword: &str, args: &[&str]) -> Result<Property, Bad> {
    let positive = |s: &str, what: &str, max: f32| {
        number(s).and_then(|v| limit(v, v > 0.0 && v <= max, what, &format!("above 0 and at most {max}")))
    };
    let alone = |p: Property| if args.is_empty() { Ok(p) } else { Err(wrong(keyword)) };
    // A line that is gone says what replaced it.
    if keyword == "see-through" {
        let what = "see-through is no longer a line: cameras pull in for the layers in their collides-with";
        let fix = "give it 'layer NAME' and the cameras a collides-with line listing every layer but NAME \
                   ('collides-with default' when the rest are in default)";
        return Err(bad("old_line", what, fix));
    }
    Ok(match keyword {
        "set" | "add" | "play-track" | "stop-track" | "play-sound" | "stop-sound" => {
            Property::Do(crate::control::command::Command::parse(keyword, args)?)
        }
        "shape" => Property::Shape(shape(args)?),
        "at" => Property::At(vec3(args, keyword, MAX_DISTANCE)?),
        "size" => match args {
            [s] => Property::Size(Vec3::splat(positive(s, "size", MAX_SIZE)?)),
            [x, y, z] => {
                let n = |s| positive(s, "size", MAX_SIZE);
                Property::Size(Vec3::new(n(x)?, n(y)?, n(z)?))
            }
            _ => return Err(wrong(keyword)),
        },
        "turn" => {
            let [x, y, z] = args else { return Err(wrong(keyword)) };
            Property::Turn(Vec3::new(degrees(x)?, degrees(y)?, degrees(z)?))
        }
        "color" => Property::Color(color(args, keyword)?),
        "checker" => {
            let [a @ .., tile] = args else { return Err(wrong(keyword)) };
            let (a, b) = (a.get(..3).unwrap_or_default(), a.get(3..).unwrap_or_default());
            let (a, b) = (color(a, keyword)?, color(b, keyword)?);
            Property::Checker { a, b, tile: positive(tile, "a checker tile", MAX_SIZE)? }
        }
        "texture" if !args.is_empty() => Property::Texture(args.join(" ")),
        "texture" => return Err(wrong(keyword)),
        "tile" => {
            let n = |s| positive(s, "tile", MAX_SIZE);
            match args {
                [s] => Property::Tile { u: n(s)?, v: n(s)? },
                [u, v] => Property::Tile { u: n(u)?, v: n(v)? },
                _ => return Err(wrong(keyword)),
            }
        }
        "shiny" => {
            let [s, p] = args else { return Err(wrong(keyword)) };
            let strength =
                number(s).and_then(|v| limit(v, (0.0..=100.0).contains(&v), "shiny strength", "0 to 100"))?;
            let power = number(p).and_then(|v| limit(v, (1.0..=10_000.0).contains(&v), "shiny power", "1 to 10000"))?;
            Property::Shiny { strength, power }
        }
        "reflect" => {
            let [r] = args else { return Err(wrong(keyword)) };
            Property::Reflect(number(r).and_then(|v| limit(v, (0.0..=1.0).contains(&v), "reflect", "from 0 to 1"))?)
        }
        "shadow" => match args {
            [on] if on.eq_ignore_ascii_case("on") => Property::Shadow(true),
            [off] if off.eq_ignore_ascii_case("off") => Property::Shadow(false),
            _ => return Err(wrong(keyword)),
        },
        "solid" => match args {
            [off] if off.eq_ignore_ascii_case("off") => Property::Solid(Solid::Off),
            [b] if b.eq_ignore_ascii_case("box") => Property::Solid(Solid::Box),
            _ => return Err(wrong(keyword)),
        },
        "spin" => Property::Spin(vec3(args, keyword, 100.0)?),
        "mover" => {
            let (numbers, waiting) = match args {
                [n @ .., w] if w.eq_ignore_ascii_case("waiting") => (n, true),
                n => (n, false),
            };
            let [x, y, z, s] = numbers else { return Err(wrong(keyword)) };
            let to = vec3(&[x, y, z], keyword, MAX_DISTANCE)?;
            Property::Mover { to, seconds: positive(s, "a mover's time", MAX_SECONDS)?, waiting }
        }
        "layer" if args.iter().any(|a| a.eq_ignore_ascii_case("all") || a.eq_ignore_ascii_case("none")) => {
            let what = "all and none are mask words, not layer names";
            return Err(bad("syntax", what, "write layer NAME... (default is the layer of objects without one)"));
        }
        "layer" if !args.is_empty() => Property::Layer(args.iter().map(|s| s.to_string()).collect()),
        "layer" => return Err(wrong(keyword)),
        "tag" if !args.is_empty() => {
            if let Some(what) = args.iter().find_map(|a| crate::game::bad_tag_name(a)) {
                return Err(bad("syntax", what, "write tag NAME... with one-word names"));
            }
            Property::Tag(args.iter().map(|s| s.to_ascii_lowercase()).collect())
        }
        "tag" => return Err(wrong(keyword)),
        "collectible" => alone(Property::Collectible)?,
        "kill" => alone(Property::Kill)?,
        "template" => alone(Property::Template)?,
        "body" => alone(Property::Body)?,
        "mass" => Property::Mass(amount(args, keyword, |v| v > 0.0 && v <= 1_000_000.0, "above 0, at most 1000000")?),
        "bounce" => Property::Bounce(amount(args, keyword, |v| (0.0..=1.0).contains(&v), "from 0 to 1")?),
        "friction" => Property::Friction(amount(args, keyword, |v| (0.0..=2.0).contains(&v), "from 0 to 2")?),
        "sound" => {
            let [cue] = args else { return Err(wrong(keyword)) };
            Property::Sound(cue.to_string())
        }
        "emitter" => Property::Emitter(Box::new(crate::audio::read_emitter(args)?)),
        "trigger" => {
            let [action, name @ ..] = args else { return Err(wrong(keyword)) };
            let action = Action::ALL.into_iter().find(|a| a.name().eq_ignore_ascii_case(action));
            match (action, name.is_empty()) {
                (Some(action), false) => Property::Trigger { action, target: name.join(" ") },
                _ => return Err(wrong(keyword)),
            }
        }
        k if super::MapKind::from_keyword(k).is_some() => {
            let path = args.join(" ");
            if path.is_empty() || !path.to_ascii_lowercase().ends_with(".png") {
                return Err(bad("syntax", format!("{k} needs a .png file"), format!("write it as {k} FILE.png")));
            }
            Property::Map { kind: super::MapKind::from_keyword(k).expect("a map keyword"), path }
        }
        // `metallic`, `roughness`, `emissive`...: read and checked by the property table.
        k if crate::control::command::ObjectValue::from_name(k).is_some_and(|p| p.is_material()) => {
            let prop = crate::control::command::ObjectValue::from_name(k).expect("a material property");
            Property::Look { prop, value: prop.read(args)? }
        }
        // `collides-with`, `touched-by`, `touch-reach`, `max-speed`, `push-out-speed`.
        k if super::COLLIDE_LINES.iter().any(|p| p.name() == k) => {
            let prop = crate::control::command::ObjectValue::from_name(k).expect("a contact property");
            Property::Collide { prop, value: prop.read(args)? }
        }
        "opacity" | "shadow-opacity" | "order" => {
            let prop = crate::control::command::ObjectValue::from_name(keyword).expect("a look property");
            Property::Look { prop, value: prop.read(args)? }
        }
        "light" | "shine" | "light-color" | "brightness" | "range" | "aim" | "cone" | "light-shadows" => {
            let prop = crate::control::command::ObjectValue::from_name(keyword).expect("a light property");
            Property::Light { prop, value: prop.read(args)? }
        }
        "volumetric" | "light-shape" | "light-size" | "light-two-sided" | "light-roll" => {
            let prop = crate::control::command::ObjectValue::from_name(keyword).expect("a light property");
            Property::Light { prop, value: prop.read(args)? }
        }
        // `particles` and `particle-...`: read and checked by the property table.
        k if crate::control::command::ObjectValue::from_name(k).is_some_and(|p| p.is_particle() && p.settable()) => {
            let prop = crate::control::command::ObjectValue::from_name(k).expect("matched above");
            Property::Particle { prop, value: prop.read(args)? }
        }
        "on" => Property::On(super::rules::rule(args)?),
        "clip" => Property::Clip(super::clips::parse(args)?),
        "walker" => Property::Walker(crate::control::walk_body::WalkerPart::read(args)?),
        "script" => Property::Script(script_file(args)?),
        "visible" => match args {
            [on] if on.eq_ignore_ascii_case("on") => Property::Visible(true),
            [off] if off.eq_ignore_ascii_case("off") => Property::Visible(false),
            _ => return Err(wrong(keyword)),
        },
        "parent" if !args.is_empty() => Property::Parent(args.join(" ")),
        "parent" => return Err(wrong(keyword)),
        "use" => Property::Use(super::pieces::piece_path(args)?),
        "spawner" => {
            let [s, max, name @ ..] = args else { return Err(wrong(keyword)) };
            if name.is_empty() {
                return Err(wrong(keyword));
            }
            let seconds = positive(s, "a spawner's time", MAX_SECONDS)?;
            let max = whole(max).and_then(|m| limit(m, (1..=1000).contains(&m), "a spawner's maximum", "1 to 1000"))?;
            Property::Spawner { seconds, max, template: name.join(" ") }
        }
        other => {
            let what = format!("unknown property '{other}'");
            let fix = format!("use one of: {}", Property::KEYWORDS.join(", "));
            return Err(bad("unknown_property", what, fix));
        }
    })
}

fn shape(args: &[&str]) -> Result<Shape, Bad> {
    let Some((kind, rest)) = args.split_first() else { return Err(wrong("shape")) };
    let count = |s: &str, lo: u32, hi: u32, what: &str| {
        whole(s).and_then(|n| limit(n, (lo..=hi).contains(&n), what, &format!("from {lo} to {hi}")))
    };
    let ring =
        |t: &str| number(t).and_then(|v| limit(v, v > 0.0 && v < 1.0, "a ring's thickness", "above 0 and below 1"));
    let kind = kind.to_ascii_lowercase();
    Ok(match (kind.as_str(), rest) {
        ("box", []) => Shape::Box,
        ("ball", []) => Shape::Ball { rings: BALL_DETAIL.0, segments: BALL_DETAIL.1 },
        ("ball", [r, s]) => Shape::Ball {
            rings: count(r, 2, 512, "a ball's rings")?,
            segments: count(s, 3, 1024, "a ball's segments")?,
        },
        ("ring", []) => Shape::Ring { thickness: RING_THICKNESS, rings: RING_DETAIL.0, sides: RING_DETAIL.1 },
        ("ring", [t]) => Shape::Ring { thickness: ring(t)?, rings: RING_DETAIL.0, sides: RING_DETAIL.1 },
        ("ring", [t, r, s]) => Shape::Ring {
            thickness: ring(t)?,
            rings: count(r, 3, 1024, "a ring's rings")?,
            sides: count(s, 3, 1024, "a ring's sides")?,
        },
        ("grid", [reach, cells]) => {
            let reach = number(reach)
                .and_then(|v| limit(v, v > 0.0 && v <= MAX_DISTANCE, "a grid's reach", "above 0, at most 100000"))?;
            Shape::Grid { reach, cells: count(cells, 1, 1024, "a grid's cells")? }
        }
        ("model", path) if !path.is_empty() => Shape::Model(path.join(" ")),
        ("box" | "ball" | "ring" | "grid" | "model", _) => return Err(wrong("shape")),
        (other, _) => {
            let what = format!("unknown shape '{other}'");
            return Err(bad(
                "unknown_shape",
                what,
                "use box, ball, ring, grid REACH CELLS or model FILE (.obj, .gltf or .glb)",
            ));
        }
    })
}
