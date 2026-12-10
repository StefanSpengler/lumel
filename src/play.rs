//! The `play` command: runs an input script through the same steps as the
//! window (the player, then the world), checks the script's `expect` and
//! `always` lines, the world itself after every step (`Game::broken`) and
//! the camera path (the motion check), prints one JSON line, and can write
//! a trace (one JSON line per frame, with the world's events and what the
//! step set) and a filmstrip. `replay` is shared with the window's test.

use crate::cli::Cli;
use crate::frames::RunFrames;
use crate::headless::xyz;
use crate::json::{self, JsonLine};
use crate::ui_run::{self, Session};
use lumel::camera::Camera;
use lumel::canvas::{Canvas, LABEL_PLATE};
use lumel::collision::{separation, sweep, Capsule, Ground};
use lumel::control::command::Command;
use lumel::control::expect::Expect;
use lumel::control::motion::{self, Flag, Sample};
use lumel::control::script::Script;
use lumel::control::{Input, Key, Mode, Player, Toggle, STEPS_PER_SECOND};
use lumel::game::{Event, Game};
use lumel::math::{Aabb, Vec3};
use lumel::png;
use lumel::render::{Pane, RenderSettings, Renderer};
use lumel::scene::Scene;
use lumel::scene_file::Action;
use lumel::ui::{Request, Stepped, Values};
use std::io::Write;

/// Frames in a filmstrip, and how many sit side by side.
const FILM_FRAMES: usize = 12;
const FILM_COLUMNS: usize = 4;
/// Dark space around filmstrip frames, in pixels.
const FILM_GAP: usize = 2;
/// Border around a frame when a flag happened since the frame before it.
const FLAG_BORDER: u32 = 0xff3030;

/// Reads and parses the script at `path`.
pub fn read(path: &str) -> Result<Script, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
    Script::parse(&text).map_err(|e| format!("{path} {e}"))
}

/// The player a script starts with in `game`: its camera line or `camera`,
/// its time or `time`, its mode or the scene's (see [`Player::of_script`]).
pub fn start_player(script: &Script, game: &Game, camera: Camera, time: f32) -> Player {
    Player::of_script(script, camera, time, game.mode())
}

/// Script lines that act before a step: (the step, the element or camera named).
type AtSteps<'a> = &'a [(usize, String)];
/// A script's steps and its lines that act before them: clicks, cameras, commands, typing.
pub type Lines<'a> = (&'a [Input], AtSteps<'a>, AtSteps<'a>, &'a [(usize, Command)], AtSteps<'a>);

/// All of a script's lines that act on steps, as [`replay`] takes them.
pub fn lines_of(script: &Script) -> Lines<'_> {
    (&script.steps, &script.clicks, &script.cameras, &script.commands, &script.typed)
}

/// Runs `steps` one by one through the UI and [`game::advance`]
/// ([`Session::step`]), as the window does, calling `each` with the frame
/// number (1 for the first step) and what happened in it. `clicks` are a
/// script's `click PATH` lines: that step's mouse goes to the element's
/// middle. `cameras` are its `use-camera NAME` lines: that camera is asked
/// for right before the step; `commands` (`set`, `play-track`...) run there too;
/// `typed` (`type`, `edit`) is that step's typing. Stops early when the UI quits.
pub fn replay(
    game: &mut Game,
    player: &mut Player,
    settings: &mut RenderSettings,
    session: &mut Session,
    (steps, clicks, cameras, commands, typed): Lines,
    mut each: impl FnMut(usize, &Game, &Player, &RenderSettings, &Session, &Stepped),
) -> Result<(), String> {
    for i in 0..steps.len() {
        let stepped = step_at(game, player, settings, session, (steps, clicks, cameras, commands, typed), i)?;
        each(i + 1, game, player, settings, session, &stepped);
        if session.quit {
            eprintln!("the UI quit at step {}: the rest of the script is not run", i + 1);
            break;
        }
    }
    Ok(())
}

/// Step `i` of a script's lines (see [`replay`]): its typing, cameras,
/// commands and click, then the step itself. `replay` the command steps one at a time with it.
pub fn step_at(
    game: &mut Game,
    player: &mut Player,
    settings: &mut RenderSettings,
    session: &mut Session,
    (steps, clicks, cameras, commands, typed): Lines,
    i: usize,
) -> Result<Stepped, String> {
    if let Some((_, text)) = typed.iter().find(|(step, _)| *step == i) {
        session.state.typed = text.clone();
    }
    for (_, name) in cameras.iter().filter(|(step, _)| *step == i) {
        game.use_camera(name).map_err(|e| format!("use-camera before frame {}: {e}", i + 1))?;
    }
    for (_, command) in commands.iter().filter(|(step, _)| *step == i) {
        game.run(command).map_err(|e| format!("{command} before frame {}: {e}", i + 1))?;
    }
    let mut input = steps[i];
    if let Some((_, path)) = clicks.iter().find(|(step, _)| *step == i) {
        // At the size and DPI this step lays out at (`ui-size` and `ui-dpi` lines on it count).
        let size = input.resize.map_or(session.state.size, |[w, h]| (w as usize, h as usize));
        let values = lumel::ui::step_values(&session.ui, game, player, size);
        input.pointer = Some(session.middle_of(path, size, input.dpi, &values)?);
    }
    Ok(session.step(player, game, &input, settings))
}

/// What one frame of a run left behind for the trace.
struct Frame {
    sample: Sample,
    score: u32,
    events: Vec<String>,
    /// What the step set (`Game::changes`, capped), while tracing.
    changed: Vec<String>,
    killed: bool,
    /// The flying speed with run held in this frame's step (`player-fly-fast-speed`).
    fly_fast: f32,
    /// What a trigger removed in this frame's step, by name.
    removed: Vec<String>,
    /// While walking: what the body did.
    walk: Option<Walked>,
    /// In a scene with cameras: the live one's name and where it is.
    view: Option<(String, Vec3)>,
}

/// One frame of the walking body.
struct Walked {
    velocity: Vec3,
    on_ground: bool,
    /// What it stands on, by name.
    standing_on: Option<String>,
    /// What it touched while moving this step, by name, in the order touched.
    hit: Vec<String>,
    /// A solid object the body is inside (a collision bug), by name.
    inside: Option<String>,
    /// A solid object the eyes went into on the way from the last frame (a
    /// collision bug even if the body is out again, under a thin floor say), by name.
    crossed: Option<String>,
}

/// How deep the body may sit in a solid before the motion check calls it
/// inside: rounding, not a bug (contacts keep 1 mm of room).
const INSIDE_SLACK: f32 = 1e-3;

impl Walked {
    /// The walking body now; `from` is where the eyes were in the last frame
    /// (`None` at the first frame, or when it was sent back to the start).
    fn of(game: &Game, player: &Player, from: Option<Vec3>) -> Walked {
        let w = &player.walker;
        let eyes = player.camera.position;
        let body = player.feel.body(eyes);
        let time = player.time();
        // What the walking body collides with (solid, and its layers meet the player's).
        let ground = lumel::game::layers::PlayerGround(game);
        let shape = |slot: u32| ground.shape(slot, time);
        let name = |slot: u32| game.slot_name(slot).map(str::to_string);
        let inside = game
            .solids()
            .near(&body.bounds(), &shape)
            .into_iter()
            .find(|(_, s)| separation(&body, s).gap < -INSIDE_SLACK)
            .and_then(|(slot, _)| name(slot));
        // The eyes stay a body's radius from every solid: reaching one on the
        // way here means the body went into it. The first one reached counts.
        let crossed = from.and_then(|from| {
            let point = Capsule { a: from, b: from, radius: 0.0 };
            let way = Aabb::new(from.min(eyes), from.max(eyes));
            let hits = game.solids().near(&way, &shape).into_iter();
            let first = hits.filter_map(|(slot, s)| Some((sweep(&point, eyes - from, &s)?.time, slot)));
            first.min_by(|a, b| a.0.total_cmp(&b.0)).and_then(|(_, slot)| name(slot))
        });
        Walked {
            velocity: w.motion.velocity,
            on_ground: w.on_ground,
            standing_on: w.standing_on.and_then(|slot| game.slot_name(slot)).map(str::to_string),
            hit: game.touched().into_iter().map(str::to_string).collect(),
            inside,
            crossed,
        }
    }
}

impl Frame {
    /// This frame of a run; `last` is the frame before it, if any.
    fn of(game: &Game, player: &Player, events: &[Event], last: Option<&Frame>) -> Frame {
        // A teleport (`set player at`) is no motion either.
        let killed = events.iter().any(Event::sends_back) || game.player_sent();
        let from = last.filter(|_| !killed).map(|f| f.sample.camera.position);
        let removed = events.iter().filter_map(|e| match e {
            Event::Triggered { action: Action::Remove, target, .. } | Event::Destroyed(target) => Some(target.clone()),
            _ => None,
        });
        Frame {
            sample: Sample { camera: player.camera, time: player.time() },
            score: game.score(),
            events: events.iter().map(Event::to_string).collect(),
            changed: Vec::new(),
            killed,
            fly_fast: player.feel.fly_fast_speed,
            removed: removed.collect(),
            walk: (player.mode == Mode::Walk).then(|| Walked::of(game, player, from)),
            view: game.cameras().map(|c| (c.live().name.clone(), c.now.camera().position)),
        }
    }
}

/// Runs `script` (read from `script_path`) from `camera` with `settings` in
/// `game`, the world or scene the script names, as `lumel play` does. With
/// `listen` (a WAV path), it is `lumel listen`: the same run, its sound
/// written there and listen's line printed instead of play's.
#[allow(clippy::too_many_arguments)]
pub fn run(
    mut game: Game,
    cli: &Cli,
    script_path: &str,
    script: Script,
    camera: Camera,
    settings: RenderSettings,
    session: &mut Session,
    listen: Option<&str>,
) -> Result<(), String> {
    let mut script = script;
    if cli.frames_given {
        // The first N steps only (the frame budget times long runs this way).
        script.steps.truncate(cli.frames);
        script.expects.retain(|e| e.step <= cli.frames);
    }
    let mut player = start_player(&script, &game, camera, cli.time);
    session.sound.follow(listen.is_some());
    let mut settings = settings;
    script.settings.apply(&mut settings);
    // The motion check's still world, from each frame a scene (re)started at.
    let still = game.still_scene();
    let mut segments = vec![(0, solid_in(&game, &still), still)];
    // Each frame's time: the step, and with --gpu the frame drawn on the card (the film too).
    let card = match cli.backend() {
        crate::cli::Backend::Gpu { software } if listen.is_none() => Some((software, cli.d3d12)),
        _ => None,
    };
    let mut film = match &cli.film {
        Some(_) => Some(Film::new(script.steps.len() + 1, (cli.width, cli.height), settings, card)?),
        None => None,
    };
    let mut failures = Vec::new();
    let mut frames = Vec::with_capacity(script.steps.len() + 1);
    let mut timed = RunFrames::new(card, (cli.width, cli.height), settings, (cli.times.as_deref(), cli.card_alone))?;
    let mut drawn: Result<(), String> = Ok(());
    // `always` lines and the world's own check say only the first step they break at.
    let (mut broke, mut world_broke) = (vec![false; script.expects.len()], false);
    game.trace_changes(cli.trace.is_some());
    let mut look =
        |frame: usize, game: &Game, player: &Player, settings: &RenderSettings, ui: &Session, did: &Stepped| {
            if drawn.is_ok() {
                let frame_ui =
                    |panes: &[Pane], size| ui.frame(size, &crate::headless::ui_values(game, ui, panes, size));
                let load = frame == 0 || did.requests.iter().any(|r| matches!(r, Request::Restart | Request::Scene(_)));
                drawn = timed.frame((frame, load), (game, player, *settings), frame_ui);
            }
            let values = Values::of(game);
            for (i, e) in script.expects.iter().enumerate() {
                if !(e.step == frame || e.always && frame > e.step && !broke[i]) {
                    continue;
                }
                let what = ui_run::differs(&e.check, ui, &values)
                    .or_else(|| crate::listen::differs(&e.check, &ui.sound, frame))
                    .unwrap_or_else(|| differs(&e.check, game, player));
                if let Some(what) = what {
                    let always = if e.always { "always: " } else { "" };
                    failures.push(format!("step {frame}: {always}{}, but {what}", e.check));
                    broke[i] = true;
                }
            }
            if let Some(what) = game.broken().filter(|_| !world_broke) {
                failures.push(format!("step {frame}: the world broke: {what}"));
                world_broke = true;
            }
            if let Some(film) = &mut film {
                let ui = ui.frame((cli.width / 4, cli.height / 4), &values);
                let panes = || game.panes(player, game.view(player), 1.0);
                let shot = film.shoot(frame, (game.scene(), panes), player, *settings, &ui);
                if drawn.is_ok() {
                    drawn = shot;
                }
            }
            // The cues this step started (the steps so far are 0..frame).
            let started = ui.sound.started.iter().rev().take_while(|(s, _)| *s + 1 == frame as u64);
            let mut sounds: Vec<String> = started.map(|(_, cue)| format!("sound {cue}")).collect();
            sounds.reverse();
            let mut frame = Frame::of(game, player, &did.events, frames.last());
            frame.changed = game.changes();
            frame.events.extend(did.ui.iter().map(|e| format!("ui {e}")));
            frame.events.extend(sounds);
            // A restart or another scene sends the player to the start on purpose, like a kill.
            if did.requests.iter().any(|r| matches!(r, Request::Restart | Request::Scene(_))) {
                frame.killed = true;
                frame.walk = (player.mode == Mode::Walk).then(|| Walked::of(game, player, None));
                // A new world from here: the motion check looks at its still things.
                let still = game.still_scene();
                segments.push((frames.len(), solid_in(game, &still), still));
            }
            frames.push(frame);
            timed.step_starts();
        };
    if game.cameras().is_some() {
        // The first camera may set the pitch: frame 0 shows what the first step starts from.
        for (_, name) in script.cameras.iter().filter(|(step, _)| *step == 0) {
            game.use_camera(name).map_err(|e| format!("use-camera at the start: {e}"))?;
        }
    }
    // As the first step would (frame 0's expects read properties at the start's time).
    game.start(&mut player);
    look(0, &game, &player, &settings, session, &Stepped::default());
    let steps = (&script.steps[..], &script.clicks[..], &script.cameras[..], &script.commands[..], &script.typed[..]);
    replay(&mut game, &mut player, &mut settings, session, steps, look)?;
    drawn?;
    let timed = timed.finish()?;
    let failed = || {
        Err(format!(
            "{script_path}: {} of {} expect lines failed\n{}",
            failures.len(),
            // The world's own check counts as a line when it failed.
            script.expects.len().max(failures.len()),
            failures.join("\n")
        ))
    };
    if let Some(out) = listen {
        crate::listen::finish(cli, script.steps.len(), &session.sound, out)?;
        return if failures.is_empty() { Ok(()) } else { failed() };
    }

    let samples: Vec<Sample> = frames.iter().map(|f| f.sample).collect();
    // Each scene's frames against its own still world (a switch's frame is a cut, like a kill).
    let mut flags = Vec::new();
    for (i, (start, solid, still)) in segments.iter().enumerate() {
        let end = segments.get(i + 1).map_or(frames.len(), |s| s.0);
        for mut f in motion_of(still, solid, &frames[*start..end]) {
            (f.frame, f.last) = (f.frame + start, f.last + start);
            flags.push((i, f));
        }
    }
    if let Some(path) = &cli.trace {
        write_trace(path, &frames, &script.steps)?;
    }
    if let (Some(path), Some(film)) = (&cli.film, film) {
        film.save(&flags.iter().map(|(_, f)| f.clone()).collect::<Vec<_>>(), path)?;
    }

    let travelled: f32 = samples.windows(2).map(|w| (w[1].camera.position - w[0].camera.position).length()).sum();
    let (first, last) = (samples[0].camera, samples[samples.len() - 1].camera);
    let line = JsonLine::start()
        .str("command", "play")
        .str("script", script_path)
        .int("frames", script.steps.len())
        .num("seconds", script.steps.len() as f64 / STEPS_PER_SECOND as f64)
        .nums("start", &xyz(first.position))
        .nums("end", &xyz(last.position))
        .nums("looking", &xyz(last.forward()))
        .num("travelled", travelled as f64)
        .opt_str("trace", cli.trace.as_deref())
        .opt_str("film", cli.film.as_deref())
        .int("problems", flags.len())
        .raw("flags", &json::array(flags.iter().map(|(i, f)| flag_json(&segments[*i].2, f))))
        .int("score", game.score() as usize)
        .int("expects", script.expects.len())
        .int("expects_failed", failures.len());
    // Only runs that walked say their mode, so flying runs print what they always did.
    let line = if frames.iter().any(|f| f.walk.is_some()) { line.str("mode", player.mode.name()) } else { line };
    // Each frame's time (`frames.rs`), when asked for: the play line is the
    // same every run otherwise (`tests/fly.rs` pins it byte for byte).
    let line = if card.is_some() || cli.times.is_some() { timed.json(line) } else { line };
    println!("{}", line.finish());
    timed.write(cli.times.as_deref())?;
    if failures.is_empty() {
        Ok(())
    } else {
        failed()
    }
}

/// The motion check of a run; `killed[i]` says frame `i` was sent back to the start.
/// The motion check of a run against the world's still things. A kill sends
/// the player back to the start on purpose: that move is not motion, for any
/// kind of flag. What a trigger removes is solid until the step that removes it.
///
/// A walking body moves as its own speed says (a long fall is fast, not a
/// jump), and is flagged instead if it ends up inside a solid object or its
/// eyes went into one between two frames: it went through something, a
/// collision bug. Those exact checks replace the camera against the box
/// around a solid object (`solid[i]`) while walking: around a turned wall,
/// that box covers the floor beside it, where the body may walk.
fn motion_of(still: &Scene, solid: &[bool], frames: &[Frame]) -> Vec<Flag> {
    let samples: Vec<Sample> = frames.iter().map(|f| f.sample).collect();
    let removed = |i: usize| {
        let name = &still.objects[i].name;
        frames.iter().position(|f| f.removed.iter().any(|r| r.eq_ignore_ascii_case(name)))
    };
    let mut flags = motion::check_with(still, &samples, |frame| frames[frame].killed, removed);
    flags.retain(|f| f.kind != "jump" || !(walked_there(frames, f.frame) || flew_there(frames, f.frame)));
    let walking = |from: usize, to: usize| frames[from..=to].iter().all(|f| f.walk.is_some());
    flags.retain(|f| {
        let boxed = matches!(f.kind, "inside" | "through") && f.object.is_some_and(|i| solid[i]);
        !(boxed && walking(f.frame.saturating_sub(1), f.last))
    });
    let mut since: Option<(usize, &str)> = None;
    for (frame, f) in frames.iter().enumerate() {
        let now = f.walk.as_ref().and_then(|w| w.inside.as_deref());
        match (since, now) {
            (Some((start, name)), now) if now != Some(name) => {
                flags.push(inside_solid(still, name, start, frame - 1));
                since = now.map(|n| (frame, n));
            }
            (None, Some(name)) => since = Some((frame, name)),
            _ => {}
        }
    }
    if let Some((start, name)) = since {
        flags.push(inside_solid(still, name, start, frames.len() - 1));
    }
    // Went into one between frames and out again (still inside is said above).
    for (frame, f) in frames.iter().enumerate() {
        let Some(w) = &f.walk else { continue };
        if let Some(name) = w.crossed.as_deref().filter(|&name| w.inside.as_deref() != Some(name)) {
            let object = still.objects.iter().position(|o| o.name.eq_ignore_ascii_case(name));
            let detail = format!("the walking body went into '{name}' between frames {} and {frame}", frame - 1);
            flags.push(Flag { frame, last: frame, kind: "through", object, detail });
        }
    }
    flags.sort_by_key(|f| f.frame);
    flags
}

/// For each object of `still`, whether the walking body collides with it
/// (solid, and its layers and mask meet the player's).
fn solid_in(game: &Game, still: &Scene) -> Vec<bool> {
    let meets = |t: &lumel::game::Thing| t.solid.is_some() && lumel::game::layers::PLAYER.meets(t.filter());
    let solid = |name: &str| game.find(name).and_then(|id| game.get(id)).is_some_and(meets);
    still.objects.iter().map(|o| solid(&o.name)).collect()
}

/// Whether the move into `frame` was a walking body's own (no faster than
/// its speed at either end, plus a step's climb or snap).
fn walked_there(frames: &[Frame], frame: usize) -> bool {
    let (Some(before), Some(now)) = (frames[frame - 1].walk.as_ref(), frames[frame].walk.as_ref()) else {
        return false;
    };
    let moved = (frames[frame].sample.camera.position - frames[frame - 1].sample.camera.position).length();
    let speed = before.velocity.length().max(now.velocity.length());
    moved <= speed / STEPS_PER_SECOND as f32 * 1.01 + 0.5
}

/// A flying move into `frame` no faster than the scene's `player-fly-fast-speed`
/// (the motion check's limit is the default speed).
fn flew_there(frames: &[Frame], frame: usize) -> bool {
    let moved = (frames[frame].sample.camera.position - frames[frame - 1].sample.camera.position).length();
    frames[frame].walk.is_none() && moved <= frames[frame].fly_fast * lumel::control::STEP * 1.001 + 1e-5
}

fn inside_solid(still: &Scene, name: &str, start: usize, last: usize) -> Flag {
    let object = still.objects.iter().position(|o| o.name.eq_ignore_ascii_case(name));
    let detail =
        format!("the walking body is inside '{name}' from frame {start} to {last}: it went through a solid object");
    Flag { frame: start, last, kind: "through", object, detail }
}

/// What differs from `expect`, or `None` if it holds.
fn differs(expect: &Expect, game: &Game, player: &Player) -> Option<String> {
    match expect {
        Expect::Score(n) => (game.score() != *n).then(|| format!("the score is {}", game.score())),
        Expect::Gone(name) if !game.ever_had(name) => {
            Some(format!("there never was an object called '{name}' (a typo?)"))
        }
        Expect::Gone(name) => game.find(name).map(|_| format!("'{name}' is still there")),
        Expect::Exists(name) => game.find(name).is_none().then(|| format!("there is no '{name}'")),
        Expect::AtStart => {
            let (at, start) = (player.camera.position, game.start_camera().position);
            (at != start).then(|| format!("the camera is at {:?}, the start at {:?}", xyz(at), xyz(start)))
        }
        Expect::OnGround if player.mode != Mode::Walk => Some("the player is flying".into()),
        Expect::OnGround => (!player.walker.on_ground).then(|| "the body is in the air".into()),
        Expect::InAir => (player.mode == Mode::Walk && player.walker.on_ground).then(|| {
            let on = player.walker.standing_on.and_then(|s| game.slot_name(s)).unwrap_or("something");
            format!("the body stands on '{on}'")
        }),
        Expect::Near(name, r) => {
            let Some(id) = game.find(name) else { return Some(format!("there is no '{name}'")) };
            let eyes = player.camera.position;
            let Some(shape) = game.shape_of(id, player.time()) else {
                return Some(format!("'{name}' has no shape"));
            };
            let far = separation(&Capsule { a: eyes, b: eyes, radius: 0.0 }, &shape).gap.max(0.0);
            (far > *r).then(|| format!("the eyes are {far:.2} m from '{name}'"))
        }
        Expect::StandingOn(name) => {
            let on = player.walker.standing_on.filter(|_| player.mode == Mode::Walk).and_then(|s| game.slot_name(s));
            match on {
                Some(on) if on.eq_ignore_ascii_case(name) => None,
                Some(on) => Some(format!("the body stands on '{on}'")),
                None => Some("the body stands on nothing".into()),
            }
        }
        Expect::CameraValue(name, prop, wanted) => {
            let Some(cameras) = game.cameras() else { return Some("the scene has no cameras".into()) };
            match cameras.value(name, *prop) {
                None => Some(format!("there is no camera called '{name}'")),
                Some(v) if lumel::game::camera_set::close(&v, wanted, 0.01) => None,
                Some(v) => Some(format!("its {} is {}", prop.name(), prop.text(&v))),
            }
        }
        Expect::Camera(_) | Expect::CameraDistance(..) | Expect::TargetVisible => {
            let Some(live) = game.camera_report(player) else { return Some("the scene has no cameras".into()) };
            match expect {
                Expect::Camera(name) => {
                    (!live.name.eq_ignore_ascii_case(name)).then(|| format!("the live camera is '{}'", live.name))
                }
                Expect::CameraDistance(min, max) => (live.distance < *min || live.distance > *max)
                    .then(|| format!("'{}' is {:.2} m from its target", live.name, live.distance)),
                _ => (!live.target_visible).then(|| format!("something solid hides the target from '{}'", live.name)),
            }
        }
        Expect::Object { name, prop, value, tolerance } => {
            use lumel::control::command::Value;
            let Some(id) = game.find(name) else { return Some(format!("there is no '{name}'")) };
            let now = match game.property(id, *prop) {
                Ok(now) => now,
                Err(e) => return Some(e),
            };
            let most = tolerance.unwrap_or(lumel::control::expect::OBJECT_TOLERANCE);
            let differs = match (&now, value) {
                (Value::Name(a), Value::Name(b)) => !a.eq_ignore_ascii_case(b),
                (Value::Numbers(a), Value::Numbers(b)) => a.iter().zip(b).any(|(x, y)| (x - y).abs() > most),
                _ => now != *value,
            };
            differs.then(|| format!("{} of '{name}' is {}", prop.name(), prop.text(&now)))
        }
        Expect::SceneValue { prop, value, tolerance } => {
            let now = game.scene_property(*prop);
            let most = tolerance.unwrap_or(lumel::control::expect::OBJECT_TOLERANCE);
            let close = lumel::game::camera_set::close(&now, value, most);
            (!close).then(|| format!("the scene's {} is {}", prop.name(), prop.text(&now)))
        }
        // `ui_run::differs` answers these.
        Expect::Focus(_) | Expect::Visible(_) | Expect::Hidden(_) | Expect::Text(..) => {
            Some("it is about the UI, which play checks elsewhere".into())
        }
        // `listen::differs` answers these.
        Expect::Sound(..) | Expect::Silent => Some("it is about sound, which play checks elsewhere".into()),
        Expect::Log(text) => {
            let log = &game.script_lines().log;
            (!log.iter().any(|l| l.contains(text.as_str()))).then(|| match log.last() {
                Some(last) => format!("no script printed it ({} lines, the last: \"{last}\")", log.len()),
                None => "no script printed anything".into(),
            })
        }
        Expect::NoErrors => {
            let errors = &game.script_lines().errors;
            errors.first().map(|first| format!("{} errors, the first: {first}", errors.len()))
        }
        Expect::Scene(name) => {
            let now = game.scene_name();
            (now != *name).then(|| format!("the scene is '{now}'"))
        }
        Expect::Value(name, text) => {
            let now = game.value_texts().into_iter().find(|(n, _)| n == name).map(|(_, t)| t);
            match now {
                Some(now) if now == *text => None,
                Some(now) => Some(format!("{name} is \"{now}\"")),
                None => Some(format!("no script set a value called {name}")),
            }
        }
        Expect::Tagged(tag, n) => {
            let now = game.tagged(tag).len();
            (now != *n).then(|| format!("{now} live objects carry the tag {tag}"))
        }
        Expect::Noise(name, prop, wanted) => match game.noise_value(name, *prop) {
            Err(e) => Some(e),
            Ok(v) if v[..prop.count()].iter().zip(wanted).all(|(a, b)| (a - b).abs() <= 0.01) => None,
            Ok(v) => Some(format!("its {} is {}", prop.name(), prop.text(&v))),
        },
    }
}

fn flag_json(scene: &Scene, f: &Flag) -> String {
    let line = JsonLine::start().int("frame", f.frame).int("last_frame", f.last).str("kind", f.kind);
    let line = match f.object {
        Some(i) => line.int("object", i).str("name", &scene.label(i)),
        None => line.null("object").null("name"),
    };
    line.str("detail", &f.detail).finish()
}

/// One JSON line per frame: the camera, what was held and pressed to get
/// there, the score and what happened in the world.
fn write_trace(path: &str, frames: &[Frame], steps: &[Input]) -> Result<(), String> {
    let error = |e: std::io::Error| format!("can't write {path}: {e}");
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).map_err(error)?);
    for (frame, f) in frames.iter().enumerate() {
        let (s, input) = (f.sample, frame.checked_sub(1).map(|i| steps[i]).unwrap_or_default());
        let keys: Vec<&str> = input.held_keys().map(Key::name).collect();
        let toggles = input.pressed_toggles().map(Toggle::key_name);
        let pressed: Vec<&str> = toggles.chain(input.ui_keys().map(|k| k.name())).collect();
        let events: Vec<&str> = f.events.iter().map(String::as_str).collect();
        let line = JsonLine::start()
            .int("frame", frame)
            .num("time", s.time as f64)
            .nums("camera", &xyz(s.camera.position))
            .nums("looking", &xyz(s.camera.forward()))
            .num("yaw", s.camera.yaw.to_degrees() as f64)
            .num("pitch", s.camera.pitch.to_degrees() as f64)
            .strs("keys", &keys)
            .strs("pressed", &pressed)
            .int("score", f.score as usize)
            .strs("events", &events);
        // Walking frames add the body's motion; flying frames stay as they were.
        let line = match &f.walk {
            Some(w) => {
                let hit: Vec<&str> = w.hit.iter().map(String::as_str).collect();
                line.nums("velocity", &xyz(w.velocity))
                    .bool("on_ground", w.on_ground)
                    .opt_str("standing_on", w.standing_on.as_deref())
                    .strs("hit", &hit)
            }
            None => line,
        };
        // Scenes with cameras add the live camera; others stay as they were.
        let line = match &f.view {
            Some((name, at)) => line.str("live_camera", name).nums("view", &xyz(*at)),
            None => line,
        };
        // Steps that set properties name them; the rest stay as they were.
        let changed: Vec<&str> = f.changed.iter().map(String::as_str).collect();
        let line = if changed.is_empty() { line } else { line.strs("changed", &changed) }.finish();
        writeln!(out, "{line}").map_err(error)?;
    }
    out.flush().map_err(error)
}

/// Which frames the filmstrip shows: all of them, or evenly spaced from first to last.
fn film_frames(count: usize) -> Vec<usize> {
    if count <= FILM_FRAMES {
        (0..count).collect()
    } else {
        (0..FILM_FRAMES).map(|k| k * (count - 1) / (FILM_FRAMES - 1)).collect()
    }
}

/// A filmstrip shot while the run goes (the world changes, so each frame is
/// drawn when it happens): the chosen frames, each a quarter of the size.
/// Drawn on the processor, or with `--gpu` on the card (`--d3d12` too).
struct Film {
    picks: Vec<usize>,
    renderer: Renderer,
    #[cfg(windows)]
    card: Option<Box<dyn lumel::gpu12::Card>>,
    /// Each chosen frame's pixels, in order.
    shots: Vec<Vec<u32>>,
    glyphs: lumel::text::Glyphs,
}

impl Film {
    /// `card`: draw on the graphics card (software: on WARP; d3d12: through Direct3D 12).
    fn new(
        frames: usize,
        size: (usize, usize),
        settings: RenderSettings,
        card: Option<(bool, bool)>,
    ) -> Result<Film, String> {
        let (w, h) = (size.0 / 4, size.1 / 4);
        let renderer = Renderer::with_settings(w, h, settings);
        #[cfg(windows)]
        let card = match card {
            Some((software, d3d12)) => {
                Some(lumel::gpu12::headless_card(d3d12, (w.max(1), h.max(1)), settings, software)?)
            }
            None => None,
        };
        #[cfg(not(windows))]
        let _ = card;
        Ok(Film {
            picks: film_frames(frames),
            renderer,
            #[cfg(windows)]
            card,
            shots: Vec::new(),
            glyphs: Default::default(),
        })
    }

    /// Draws `frame` if it is one of the picks from `view` (the live camera's,
    /// or the player's own), with the UI (laid out at its size) over it.
    fn shoot(
        &mut self,
        frame: usize,
        (scene, panes): (&Scene, impl Fn() -> Vec<lumel::render::Pane>),
        player: &Player,
        settings: RenderSettings,
        ui: &lumel::ui::Frame,
    ) -> Result<(), String> {
        if !self.picks.contains(&frame) {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(card) = &mut self.card {
            card.set_settings(settings);
            card.render_panes(scene, &panes(), player.time())?;
            card.draw_ui(ui, &mut self.glyphs)?;
            self.shots.push(card.pixels()?);
            return Ok(());
        }
        self.renderer.settings = settings;
        self.renderer.render_panes(scene, &panes(), player.time());
        crate::headless::draw_ui(&mut self.renderer, ui, &mut self.glyphs);
        self.shots.push(self.renderer.pixels().to_vec());
        Ok(())
    }

    /// Saves the strip, each frame labelled with its number, with a red
    /// border when a flag happened since the frame before.
    fn save(self, flags: &[Flag], path: &str) -> Result<(), String> {
        let (cell_w, cell_h) = (self.renderer.width(), self.renderer.height());
        let picks = &self.picks;
        let (columns, rows) = (picks.len().min(FILM_COLUMNS), picks.len().div_ceil(FILM_COLUMNS));
        let (width, height) = (columns * (cell_w + FILM_GAP) + FILM_GAP, rows * (cell_h + FILM_GAP) + FILM_GAP);
        let mut pixels = vec![LABEL_PLATE; width * height];
        let scale = (cell_w / 160).max(1);
        for (k, (&frame, shot)) in picks.iter().zip(&self.shots).enumerate() {
            let (x, y) = (
                FILM_GAP + (k % FILM_COLUMNS) * (cell_w + FILM_GAP),
                FILM_GAP + (k / FILM_COLUMNS) * (cell_h + FILM_GAP),
            );
            let mut canvas = Canvas::new(&mut pixels, width, height);
            canvas.paste(shot, cell_w, x, y);
            // A problem that happened since the frame before this one, or is still going on.
            let since = if k == 0 { 0 } else { picks[k - 1] + 1 };
            if flags.iter().any(|f| f.frame <= frame && f.last >= since) {
                let (x, y, b) = (x as i64, y as i64, 2 * scale);
                canvas.fill_rect(x, y, cell_w, b, FLAG_BORDER);
                canvas.fill_rect(x, y + cell_h.saturating_sub(b) as i64, cell_w, b.min(cell_h), FLAG_BORDER);
                canvas.fill_rect(x, y, b, cell_h, FLAG_BORDER);
                canvas.fill_rect(x + cell_w.saturating_sub(b) as i64, y, b.min(cell_w), cell_h, FLAG_BORDER);
            }
            let text = frame.to_string();
            let text_width = (text.len() * 4 - 1) * scale;
            canvas.label((x + 4 * scale + text_width / 2) as f32, (y + 4 * scale + 5 * scale / 2) as f32, &text, scale);
        }
        png::save(path, width, height, &pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filmstrip_shows_first_and_last_and_spreads_the_rest() {
        assert_eq!(film_frames(3), [0, 1, 2]);
        let picks = film_frames(601);
        assert_eq!((picks.len(), picks[0], picks[11]), (12, 0, 600));
        assert!(picks.windows(2).all(|w| w[1] > w[0]));
    }

    /// Walking towards -z, then sent back to the start (0, 0.6, 8) facing
    /// another way at frame `kill`, past a wall at z = 2 between the two.
    fn killed_run(yaw_after: f32) -> (Scene, Vec<Sample>, Vec<bool>) {
        let text = "lumel scene 1\nstart 0 0.6 8 0 0\nobject wall\n  shape box\n  at 0 1 2\n  size 6 3 0.4\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let scene = scene_file.build(std::path::Path::new(".")).unwrap();
        let mut samples = Vec::new();
        let mut camera = Camera::new(lumel::math::Vec3::new(0.0, 0.6, -2.0));
        for i in 0..10 {
            camera.position.z -= 0.05;
            samples.push(Sample { camera, time: i as f32 / 60.0 });
        }
        let mut start = scene_file.start_camera();
        start.yaw += yaw_after;
        samples.push(Sample { camera: start, time: 10.0 / 60.0 });
        samples.push(Sample { camera: start, time: 11.0 / 60.0 });
        let mut killed = vec![false; samples.len()];
        killed[10] = true;
        (scene, samples, killed)
    }

    #[test]
    fn expect_gone_fails_for_a_name_that_never_was() {
        let text = "lumel scene 1\nobject coin\n  shape box\n  collectible\nobject spare\n  shape box\n  \
            template\nobject maker\n  spawner 1 2 spare\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let player = Player::new(scene_file.start_camera(), 0.0, false);
        let gone = |name: &str| Expect::Gone(name.into());
        let typo = differs(&gone("coni"), &game, &player).expect("a typo must not pass");
        assert!(typo.contains("there never was an object called 'coni'"), "{typo}");
        assert!(differs(&gone("coin"), &game, &player).unwrap().contains("still there"));
        assert!(differs(&gone("spare #1"), &game, &player).unwrap().contains("never was"), "not made yet");
        let (mut p, mut s) = (player, RenderSettings::default());
        for _ in 0..60 {
            lumel::game::advance(&mut p, &mut game, &Input::default(), &mut s);
        }
        let copy = game.find("spare #1").unwrap();
        assert!(game.remove(copy));
        assert_eq!(differs(&gone("SPARE #1"), &game, &p), None, "made, then removed: gone");
    }

    /// Flies the camera from (0, 1, 6) through a gate at z = 2 (about step 48),
    /// touching the gate's button at (0, 1, `button_z`) on the way.
    fn through_gate(button_z: f32) -> Vec<Flag> {
        let text = format!(
            "lumel scene 1\nstart 0 1 6 0 0\nobject gate\n  shape box\n  at 0 1 2\n  size 6 3 0.2\n\
             object button\n  shape box\n  at 0 1 {button_z}\n  size 0.2\n  trigger remove gate\n"
        );
        let scene_file = lumel::scene_file::parse(&text).0;
        let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        let still = game.still_scene();
        let mut frames = vec![Frame::of(&game, &player, &[], None)];
        let steps = vec![Input::default().hold(Key::W); 80];
        let mut settings = RenderSettings::default();
        let no_lines = (&steps[..], &[][..], &[][..], &[][..], &[][..]);
        replay(&mut game, &mut player, &mut settings, &mut Session::none(), no_lines, |_, g, p, _, _, did| {
            let frame = Frame::of(g, p, &did.events, frames.last());
            frames.push(frame)
        })
        .unwrap();
        motion_of(&still, &solid_in(&game, &still), &frames)
    }

    #[test]
    fn a_gate_blocks_until_its_button_removes_it() {
        let flags = through_gate(-3.0);
        assert!(flags.iter().any(|f| f.detail.contains("gate")), "not pressed yet: {flags:?}");
        let flags = through_gate(4.0);
        assert!(flags.is_empty(), "pressed at z = 4, gone at z = 2: {flags:?}");
    }

    #[test]
    fn a_walking_body_inside_a_solid_is_flagged_as_through() {
        let text = "lumel scene 1\nstart 0 1.6 6 0 0\nplayer walk\nobject wall\n  shape box\n  at 0 1 2\n  \
                    size 6 3 0.4\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        player.set_mode(game.mode());
        let still = game.still_scene();
        let mut frames = Vec::new();
        for z in [6.0, 2.6, 2.0, 2.1, 1.0] {
            player.camera.position.z = z;
            frames.push(Frame::of(&game, &player, &[], frames.last()));
        }
        let solid = solid_in(&game, &still);
        let through: Vec<_> = motion_of(&still, &solid, &frames).into_iter().filter(|f| f.kind == "through").collect();
        assert_eq!(through.len(), 1, "{through:?}");
        assert_eq!((through[0].frame, through[0].last), (2, 3));
        assert!(through[0].detail.contains("'wall'"), "{}", through[0].detail);
    }

    #[test]
    fn a_walking_body_that_drops_through_a_thin_floor_between_two_frames_is_flagged() {
        let text = "lumel scene 1\nstart 0 1.601 0 0 0\nplayer walk\nobject floor\n  shape box\n  at 0 -0.05 0\n  \
                    size 20 0.1 20\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        player.set_mode(game.mode());
        let still = game.still_scene();
        let mut frames = Vec::new();
        // On the floor, then wholly under it a frame later: never inside it at a frame.
        for y in [1.601, 1.601, -2.0, -2.2] {
            player.camera.position.y = y;
            let frame = Frame::of(&game, &player, &[], frames.last());
            frames.push(frame);
        }
        let flags = motion_of(&still, &solid_in(&game, &still), &frames);
        let through: Vec<_> = flags.iter().filter(|f| f.kind == "through").collect();
        assert_eq!(through.len(), 1, "{flags:?}");
        assert_eq!((through[0].frame, through[0].object), (2, Some(0)));
        assert!(through[0].detail.contains("went into 'floor' between frames 1 and 2"), "{}", through[0].detail);
    }

    #[test]
    fn near_measures_to_a_turned_wall_itself_not_the_box_around_it() {
        let text = "lumel scene 1\nstart 12 4.1 -5.9 0 0\nobject wall\n  shape box\n  at 12.6 3.5 -4.5\n  \
                    size 5 2 0.4\n  turn 0 -36.87 0\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let player = Player::new(scene_file.start_camera(), 0.0, false);
        // Inside the box around the wall, but 0.56 m from the wall itself.
        let near = |r: f32| differs(&Expect::Near("wall".into(), r), &game, &player);
        let far = near(0.5).expect("0.56 m away is not within 0.5 m");
        assert!(far.contains("0.56 m from 'wall'"), "{far}");
        assert_eq!(near(0.6), None);
    }

    #[test]
    fn walking_beside_a_turned_wall_is_not_inside_it() {
        // A wall turned 45 degrees: the box around it covers the floor beside it.
        let text = "lumel scene 1\nstart 0 1.6 6 0 0\nplayer walk\nobject wall\n  shape box\n  at 0 1 0\n  \
                    size 6 3 0.4\n  turn 0 45 0\nobject coin\n  shape box\n  at 9 1 0\n  collectible\n";
        let scene_file = lumel::scene_file::parse(text).0;
        let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        let still = game.still_scene();
        let solid = solid_in(&game, &still);
        // 0.71 m out from the wall's middle (the body 0.15 m clear of its face),
        // along it: inside the box around it.
        let along = |player: &mut Player| {
            let mut frames = Vec::new();
            for t in [-0.1, -0.05, 0.0, 0.05, 0.1] {
                player.camera.position = lumel::math::Vec3::new(0.5 + t, 1.6, 0.5 - t);
                let frame = Frame::of(&game, player, &[], frames.last());
                frames.push(frame);
            }
            frames
        };
        let flying = motion_of(&still, &solid, &along(&mut player));
        assert!(flying.iter().any(|f| f.kind == "inside"), "flying keeps the box check: {flying:?}");
        player.set_mode(game.mode());
        let walking = motion_of(&still, &solid, &along(&mut player));
        assert!(walking.is_empty(), "{walking:?}");
    }

    fn motion_flags(scene: &Scene, samples: &[Sample], killed: &[bool]) -> Vec<Flag> {
        let frame = |(&sample, &killed)| Frame {
            sample,
            score: 0,
            events: vec![],
            changed: vec![],
            killed,
            fly_fast: lumel::control::FAST_MOVE_SPEED,
            removed: vec![],
            walk: None,
            view: None,
        };
        let frames: Vec<Frame> = samples.iter().zip(killed).map(frame).collect();
        motion_of(scene, &vec![false; scene.objects.len()], &frames)
    }

    #[test]
    fn being_sent_back_by_a_kill_is_not_motion() {
        let (scene, samples, killed) = killed_run(0.0);
        let flags = motion_flags(&scene, &samples, &killed);
        assert!(flags.is_empty(), "through the wall on the way back: {flags:?}");
        let (scene, samples, killed) = killed_run(2.0);
        let flags = motion_flags(&scene, &samples, &killed);
        assert!(flags.is_empty(), "turned back to the start's view: {flags:?}");
        let mut not_killed = killed;
        not_killed[10] = false;
        assert!(!motion_flags(&scene, &samples, &not_killed).is_empty(), "the same path without a kill is flagged");
    }
}
