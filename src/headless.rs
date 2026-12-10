//! The headless commands `shot`, `bench`, `inspect`, `doctor` and `diff`.
//! Each prints exactly one JSON line on stdout (what each key means: the
//! notes in `json.rs`); the key order of every line is pinned by `tests/cli.rs`.

use crate::cli::ShotText;
#[cfg(windows)]
use crate::frames::card_times;
use crate::frames::{ms, Busy, FrameTimes, Parts};
use crate::json::{self, JsonLine};
use crate::ui_run::Session;
use crate::Place;
use lumel::camera::Camera;
use lumel::compare;
use lumel::control::{Input, Player};
use lumel::doctor::{self, Warning};
use lumel::font::Font;
use lumel::game::{self, Cameras, Game, Report};
#[cfg(windows)]
use lumel::gpu12::Card;
use lumel::math::Vec3;
use lumel::png;
use lumel::render::{FrameStats, Inspection, ObjectReport, Pane, PassTimes, RenderSettings, Renderer, View};
use lumel::scene::Scene;
use lumel::scene_file::{Problem, Rig, SceneFile};
use lumel::text::{self, Glyphs, Layout, TextDraw};
use lumel::ui::{Frame, Values};
use std::sync::OnceLock;
use std::time::Instant;

/// When the program started ([`mark_start`]): `bench`'s `startup_ms` counts from here.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// Notes the program's start; `main` calls it first thing.
pub fn mark_start() {
    STARTED.get_or_init(Instant::now);
}

/// Milliseconds since [`mark_start`] (since the first call, if it never ran).
fn since_start() -> f64 {
    STARTED.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// `--text` laid out in its font, ready to draw over a shot.
pub struct Caption {
    layout: Layout,
    at: (i32, i32),
    color: u32,
}

impl Caption {
    pub fn read(t: &ShotText) -> Result<Caption, String> {
        let font = Font::load(&t.font)?;
        Ok(Caption { layout: text::layout(&font, t.size, &t.text, t.width, t.align), at: t.at, color: t.color })
    }

    fn draw(&self) -> [TextDraw<'_>; 1] {
        [TextDraw::new(&self.layout, self.at.0, self.at.1, self.color)]
    }
}

/// Draws `panes` (one full-window pane, or a scene's cameras), the JSON
/// telling where `camera` (the live one) is; `ui` is drawn over the picture
/// (nothing without UI files), then `caption`.
pub fn shot(
    scene: &Scene,
    renderer: &mut Renderer,
    (camera, panes): (&Camera, &[Pane]),
    time: f32,
    path: &str,
    ui: &Frame,
    caption: Option<&Caption>,
) -> Result<(), String> {
    if renderer.settings.view == View::Motion {
        renderer.render_panes(scene, panes, before(time));
    }
    for _ in 0..warm_frames(panes) {
        renderer.render_panes(scene, panes, time);
    }
    // The shot's own frame only, after the frames that set it up.
    let start = Instant::now();
    let stats = renderer.render_panes(scene, panes, time);
    let mut glyphs = Glyphs::default();
    draw_ui(renderer, ui, &mut glyphs);
    if let Some(c) = caption {
        renderer.draw_text(&mut glyphs, &c.draw());
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    png::save(path, renderer.width(), renderer.height(), renderer.pixels())?;
    let size = (renderer.width(), renderer.height());
    shot_line(scene, camera, time, path, describe(size, &renderer.settings, None), stats, true, ms);
    Ok(())
}

/// Frames drawn at the shot's time before it, so a temporal camera's
/// picture has settled (`render::taa::warm_frames`).
fn warm_frames(panes: &[Pane]) -> usize {
    lumel::render::taa::warm_frames(panes.iter().map(|p| &p.camera))
}

/// The motion view's frame before a shot at `time`: one step earlier, so
/// what spins and slides with the time shows its motion (the camera stays).
fn before(time: f32) -> f32 {
    time - lumel::control::STEP
}

/// `counted`: the renderer counted triangles on screen and pixels shaded
/// (the CPU does; the graphics card doesn't, so they print as null).
#[allow(clippy::too_many_arguments)]
fn shot_line(
    scene: &Scene,
    camera: &Camera,
    time: f32,
    path: &str,
    settings: JsonLine,
    stats: FrameStats,
    counted: bool,
    ms: f64,
) {
    let line = JsonLine::start().str("command", "shot").str("file", path).append(settings);
    let line = viewpoint(line, scene, camera, time).int("triangles", stats.triangles);
    let line = if counted {
        line.int("on_screen", stats.on_screen).int("pixels_shaded", stats.pixels_shaded)
    } else {
        line.null("on_screen").null("pixels_shaded")
    };
    println!("{}", pass_times(line.num("ms", ms), stats.ms).finish());
}

/// `shot` on the graphics card. `ms` is the wall time of the frame
/// including waiting for the card; the `ms_*` times are measured on the card.
#[cfg(windows)]
pub fn shot_gpu(
    scene: &Scene,
    gpu: &mut impl Card,
    (camera, panes): (&Camera, &[Pane]),
    time: f32,
    path: &str,
    ui: &Frame,
    caption: Option<&Caption>,
) -> Result<(), String> {
    if let Some(w) = lumel::gpu12::depth_of_field_warning(gpu, panes) {
        eprintln!("{w}");
    }
    if let Some(w) = lumel::gpu12::fog_warning(gpu, scene) {
        eprintln!("{w}");
    }
    if let Some(w) = lumel::gpu12::bounce_warning(gpu, scene) {
        eprintln!("{w}");
    }
    let motion = gpu.settings().view == View::Motion;
    if motion {
        gpu.render_panes(scene, panes, before(time))?;
    }
    let warm = warm_frames(panes);
    for _ in 0..warm {
        gpu.render_panes(scene, panes, time)?;
    }
    if motion || warm > 0 {
        // The shot's own frame only: the card is done with the frames that set it up.
        gpu.finish()?;
    }
    let start = Instant::now();
    let mut stats = gpu.render_panes(scene, panes, time)?;
    let mut glyphs = Glyphs::default();
    gpu.draw_ui(ui, &mut glyphs)?;
    if let Some(c) = caption {
        gpu.draw_text(&mut glyphs, &c.draw())?;
    }
    stats.ms = gpu.finish()?.unwrap_or_default();
    let pixels = gpu.pixels()?;
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    report_debug_messages(gpu);
    png::save(path, gpu.width(), gpu.height(), &pixels)?;
    let size = (gpu.width(), gpu.height());
    shot_line(scene, camera, time, path, describe(size, gpu.settings(), Some(gpu.adapter())), stats, false, ms);
    Ok(())
}

/// Steps the world once per bench frame with a player riding the orbit
/// camera (the clock reads `frame / 60` like the frames' times), timing the steps.
pub struct Stepper {
    pub player: Player,
    ms: f64,
    /// The last step's ms (0 for frame 0).
    last: f64,
}

impl Stepper {
    pub fn new(place: &Place) -> Self {
        Stepper { player: Player::new(place.orbit_camera(0.0), 0.0, false), ms: 0.0, last: 0.0 }
    }

    /// The world's step for `frame` (none for frame 0, the start); returns the frame's time.
    pub fn step(&mut self, game: &mut Game, place: &Place, frame: usize) -> f32 {
        self.last = 0.0;
        if frame > 0 {
            self.player.camera = place.orbit_camera(frame as f32 / 60.0);
            let start = Instant::now();
            game::advance(&mut self.player, game, &Input::default(), &mut RenderSettings::default());
            self.last = start.elapsed().as_secs_f64() * 1000.0;
            self.ms += self.last;
        }
        self.player.time()
    }
}

/// The bench's live camera at `time`: the world's orbit camera, through the
/// film of the scene's live camera (exposure, anti-aliasing, depth of
/// field...), so a scene is benched with the film it is seen through.
fn bench_view(game: &Game, place: &Place, player: &Player, time: f32) -> Camera {
    let mut camera = place.orbit_camera(time);
    if game.cameras().is_some() {
        camera.film = game.view(player).film;
    }
    camera
}

/// Renders `frames` frames with the world's orbit camera, stepping the
/// world before each, and prints the average speed and the per-frame times
/// (every frame's also to `times`, a file, if given).
pub fn bench(
    game: &mut Game,
    place: &Place,
    renderer: &mut Renderer,
    (frames, times): (usize, Option<&str>),
    session: &Session,
) -> Result<(), String> {
    let mut stepper = Stepper::new(place);
    let (mut busy, mut each) = (Busy::start(), FrameTimes::keeping(times));
    let clock = Clock::start();
    let (mut triangles, mut total, mut startup) = (0, PassTimes::default(), 0.0);
    let size = (renderer.width(), renderer.height());
    // Kept across frames, as the window keeps it: each glyph is baked once.
    let mut glyphs = Glyphs::default();
    for i in 0..frames {
        busy.lap();
        let time = stepper.step(game, place, i);
        let drawing = Instant::now();
        let panes = game.panes(&stepper.player, bench_view(game, place, &stepper.player, time), 1.0);
        let stats = renderer.render_panes(game.scene(), &panes, time);
        // The UI is laid out and drawn every frame, as the window does.
        if !session.ui.is_empty() {
            draw_ui(renderer, &session.frame(size, &ui_values(game, session, &panes, size)), &mut glyphs);
        }
        let parts = Parts { step: stepper.last, draw: ms(drawing), busy: busy.lap(), ..Parts::default() };
        each.add(i, parts);
        triangles = stats.triangles;
        total += stats.ms;
        if i == 0 {
            startup = since_start();
        }
    }
    let spent = clock.per_frame(frames);
    let size = (renderer.width(), renderer.height());
    let settings = describe(size, &renderer.settings, None);
    let ms_step = stepper.ms / frames as f64;
    let line = bench_line(frames, settings, game.scene(), place, triangles, spent, total.divided(frames as f32));
    println!("{}", each.json(memory_fields(line.num("ms_step", ms_step).num("startup_ms", startup))).finish());
    each.write(times)
}

/// `bench` on the graphics card: no window, no vsync, and at most one frame
/// in flight while the next is made, as the window runs (before 2026-12-09
/// up to eight were, a few percent faster on light scenes: compare
/// `ms_per_frame` only with builds since); `ms_per_frame` is wall time over
/// all of them once the card has finished, the `ms_*` times are averages
/// measured on the card. The card's frame time leaves out the UI's drawing.
/// `alone` (`--card-alone`): none in flight (`frames.rs`, "The card alone").
#[cfg(windows)]
pub fn bench_gpu(
    game: &mut Game,
    place: &Place,
    gpu: &mut impl Card,
    (frames, times, alone): (usize, Option<&str>, bool),
    session: &Session,
) -> Result<(), String> {
    let size = (gpu.width(), gpu.height());
    // One frame first so mesh uploads and shader warm-up aren't timed.
    let mut stepper = Stepper::new(place);
    let first = game.panes(&stepper.player, bench_view(game, place, &stepper.player, 0.0), 1.0);
    if let Some(w) = lumel::gpu12::depth_of_field_warning(gpu, &first) {
        eprintln!("{w}");
    }
    if let Some(w) = lumel::gpu12::fog_warning(gpu, game.scene()) {
        eprintln!("{w}");
    }
    if let Some(w) = lumel::gpu12::bounce_warning(gpu, game.scene()) {
        eprintln!("{w}");
    }
    gpu.render_panes(game.scene(), &first, 0.0)?;
    let mut glyphs = Glyphs::default();
    gpu.draw_ui(&session.frame(size, &Values::of(game)), &mut glyphs)?;
    gpu.finish()?;
    // From the program's start to this first frame finished on the card.
    let startup = since_start();
    gpu.take_average_times();
    gpu.take_frame_times();
    lumel::sys::card_priority::match_card_priority();
    let (mut busy, mut each) = (Busy::start(), FrameTimes::keeping(times));
    // Frames sent to the card whose times haven't come back: (card's frame number, bench frame, parts).
    let mut waiting: Vec<(u64, usize, Parts)> = Vec::with_capacity(4);
    let clock = Clock::start();
    let mut triangles = 0;
    for i in 0..frames {
        // At most one frame in flight while this one is made, as the window
        // runs: the processor's times then hold no waiting for the card.
        let through = gpu.frames_drawn().saturating_sub(1);
        if alone {
            gpu.finish()?;
        } else {
            gpu.wait_for_frame(through)?;
        }
        card_times(gpu, &mut waiting, &mut each, through);
        busy.lap();
        let time = stepper.step(game, place, i);
        let drawing = Instant::now();
        let panes = game.panes(&stepper.player, bench_view(game, place, &stepper.player, time), 1.0);
        triangles = gpu.render_panes(game.scene(), &panes, time)?.triangles;
        if !session.ui.is_empty() {
            gpu.draw_ui(&session.frame(size, &ui_values(game, session, &panes, size)), &mut glyphs)?;
        }
        crate::frames::plant(i, gpu)?;
        let parts = Parts { step: stepper.last, draw: ms(drawing), busy: busy.lap(), ..Parts::default() };
        waiting.push((gpu.frames_drawn(), i, parts));
    }
    gpu.finish()?;
    let spent = clock.per_frame(frames);
    card_times(gpu, &mut waiting, &mut each, u64::MAX);
    report_debug_messages(gpu);
    let size = (gpu.width(), gpu.height());
    let passes = gpu.take_average_times().unwrap_or_default();
    let settings = describe(size, gpu.settings(), Some(gpu.adapter()));
    let ms_step = stepper.ms / frames as f64;
    let line = bench_line(frames, settings, game.scene(), place, triangles, spent, passes);
    println!("{}", each.json(memory_fields(line.num("ms_step", ms_step).num("startup_ms", startup))).finish());
    each.write(times)
}

/// Wall time and this process's processor time (every thread, user and
/// kernel) since `start`. Windows counts processor time in 15.6 ms ticks,
/// so use enough frames for `cpu_ms_per_frame` to mean something.
struct Clock {
    wall: Instant,
    cpu: Option<f64>,
}

/// Milliseconds per frame: wall time and processor time (`None` where it can't be read).
struct Spent {
    wall: f64,
    cpu: Option<f64>,
}

impl Clock {
    fn start() -> Self {
        Clock { wall: Instant::now(), cpu: process_cpu_seconds() }
    }

    fn per_frame(&self, frames: usize) -> Spent {
        let frames = frames as f64;
        let cpu = self.cpu.zip(process_cpu_seconds()).map(|(a, b)| (b - a) * 1000.0 / frames);
        Spent { wall: self.wall.elapsed().as_secs_f64() * 1000.0 / frames, cpu }
    }
}

/// Processor time this process has used, in seconds (Windows only for now).
fn process_cpu_seconds() -> Option<f64> {
    #[cfg(windows)]
    return Some(lumel::sys::win32::process_cpu_seconds());
    #[cfg(not(windows))]
    return None;
}

/// The bench line up to `objects`; the caller adds `ms_step` (the world's
/// step per frame, one thread, wall time, apart from the render times),
/// `startup_ms` (from the program's start to its first frame done), the
/// memory ([`memory_fields`]) and the per-frame keys (`frames::FrameTimes::json`).
fn bench_line(
    frames: usize,
    settings: JsonLine,
    scene: &Scene,
    place: &Place,
    triangles: usize,
    spent: Spent,
    times: PassTimes,
) -> JsonLine {
    let line = JsonLine::start()
        .str("command", "bench")
        .int("frames", frames)
        .append(settings)
        .int("triangles", triangles)
        .num("ms_per_frame", spent.wall)
        .num("fps", 1000.0 / spent.wall);
    let line = pass_times(line, times);
    let line = match spent.cpu {
        Some(cpu) => line.num("cpu_ms_per_frame", cpu),
        None => line.null("cpu_ms_per_frame"),
    };
    line.num("wall_ms_per_frame", spent.wall).str("scene", place.name()).int("objects", scene.objects.len())
}

/// This process's memory at the end of a run, in MB, its open handles and
/// its video memory on the default card (`sys::memory`; null where they
/// can't be read). Private bytes is what a leak grows; the working set is
/// only what sits in RAM right now.
pub fn memory_fields(line: JsonLine) -> JsonLine {
    let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    #[cfg(windows)]
    let line = match lumel::sys::memory::now() {
        Some(m) => line
            .num("working_set_mb", mb(m.working_set))
            .num("peak_working_set_mb", mb(m.peak_working_set))
            .num("private_mb", mb(m.private_bytes))
            .int("handles", m.handles as usize),
        None => line.null("working_set_mb").null("peak_working_set_mb").null("private_mb").null("handles"),
    };
    #[cfg(windows)]
    return match lumel::sys::memory::video_memory() {
        Ok(bytes) => line.num("gpu_memory_mb", mb(bytes as usize)),
        Err(_) => line.null("gpu_memory_mb"),
    };
    #[cfg(not(windows))]
    line.null("working_set_mb").null("peak_working_set_mb").null("private_mb").null("handles").null("gpu_memory_mb")
}

/// The debug layer's messages go to stderr for a person; none is the normal case.
#[cfg(windows)]
pub fn report_debug_messages(gpu: &(impl Card + ?Sized)) {
    for m in gpu.debug_messages() {
        eprintln!("gpu {m}");
    }
}

/// Prints what the camera sees of every object, and of one pixel if asked;
/// then `live_camera` ([`camera_json`]) if the scene has cameras, and `ui`,
/// the UI tree as a JSON array, if the game has UI files.
pub fn inspect(
    scene: &Scene,
    renderer: &mut Renderer,
    pane: &Pane,
    time: f32,
    pixel: Option<(usize, usize)>,
    (live, views, rules, ui): (Option<String>, Option<String>, Option<String>, Option<String>),
    (sound, bodies, scene_props, pieces): (Option<String>, Option<String>, Option<String>, Option<String>),
) {
    let report = renderer.inspect_pane(scene, pane, time);
    let size = (renderer.width(), renderer.height());
    let line = JsonLine::start().str("command", "inspect").append(describe(size, &renderer.settings, None));
    let objects = json::array(report.objects.iter().map(|o| object_json(o, scene)));
    let mut line = viewpoint(line, scene, &pane.camera, time).raw("objects", &objects);
    if let Some(lights) = &report.lights {
        line = line.raw("lights", &lights_json(lights));
    }
    if let Some((x, y)) = pixel {
        line = line.raw("pixel", &pixel_json(&report, scene, x, y));
    }
    if let Some(live) = live {
        line = line.raw("live_camera", &live);
    }
    if let Some(views) = views {
        line = line.raw("views", &views);
    }
    if let Some(bodies) = bodies {
        line = line.raw("bodies", &bodies);
    }
    if let Some(props) = scene_props {
        line = line.raw("scene_properties", &props);
    }
    if let Some(rules) = rules {
        line = line.raw("rules", &rules);
    }
    if let Some(tree) = ui {
        line = line.raw("ui", &tree);
    }
    if let Some(voices) = sound {
        line = line.raw("sound", &voices);
    }
    if let Some(pieces) = pieces {
        line = line.raw("pieces", &pieces);
    }
    println!("{}", line.finish());
}

/// The pieces a scene places, as a JSON array (`None` without any): each
/// `{name, piece, line, parts}`, each part `{name, lines}`, each line
/// `{text, from: "piece"|"override", file, line}`: where every value comes
/// from, the scene's own lines (`override`) or a piece file's.
pub fn pieces_json(scene_path: &str, scene_file: &SceneFile) -> Option<String> {
    let placed = &scene_file.pieces.placed;
    let slashed = lumel::scene_file::pieces::join("", &scene_path.replace('\\', "/"));
    let dir = lumel::scene_file::pieces::folder(&slashed);
    let line_json = |l: &lumel::scene_file::pieces::LineFrom| {
        let (from, file) = match &l.file {
            Some(file) => ("piece", lumel::scene_file::pieces::join(dir, file)),
            None => ("override", scene_path.to_string()),
        };
        JsonLine::start().str("text", &l.text).str("from", from).str("file", &file).int("line", l.line).finish()
    };
    let one = |p: &lumel::scene_file::pieces::Placement| {
        let parts = p.parts.iter().map(|(name, lines)| {
            JsonLine::start().str("name", name).raw("lines", &json::array(lines.iter().map(line_json))).finish()
        });
        JsonLine::start()
            .str("name", &p.name)
            .str("piece", &lumel::scene_file::pieces::join(dir, &p.piece))
            .int("line", p.line)
            .raw("parts", &json::array(parts))
            .finish()
    };
    (!placed.is_empty()).then(|| json::array(placed.iter().map(one)))
}

/// The world's physics bodies as a JSON array, by slot, if it has any: each
/// `{name, position (its object's), velocity, asleep}`.
pub fn bodies_json(game: &Game) -> Option<String> {
    let bodies = game.bodies();
    let one = |(_, name, at, state): &(_, &str, Vec3, lumel::physics::State)| {
        JsonLine::start()
            .str("name", name)
            .nums("position", &xyz(*at))
            .nums("velocity", &xyz(state.velocity))
            .bool("asleep", !state.awake)
            .finish()
    };
    (!bodies.is_empty()).then(|| json::array(bodies.iter().map(one)))
}

/// The scene's own properties (sun, ambient, sky, fog) as a JSON object of
/// texts as scene lines write them, once a line, command, script or track set one.
pub fn scene_props_json(game: &Game) -> Option<String> {
    use lumel::control::command::SceneValue;
    game.scene_props()?;
    let line =
        SceneValue::ALL.iter().fold(JsonLine::start(), |line, &p| line.str(p.name(), &p.text(&game.scene_property(p))));
    Some(line.finish())
}

/// A world with rules as a JSON object: every live object's properties (as
/// scene text) at `time`, the timers with the step each fires next, and the
/// running channels.
pub fn rules_json(game: &Game, time: f32) -> String {
    use lumel::control::command::ObjectValue;
    let physics = [
        ObjectValue::Velocity,
        ObjectValue::Mass,
        ObjectValue::Bounce,
        ObjectValue::Friction,
        ObjectValue::Asleep,
        ObjectValue::MaxSpeed,
        ObjectValue::PushOutSpeed,
    ];
    let objects = game.things().filter(|(_, t)| !t.template).map(|(id, t)| {
        let mut line = JsonLine::start();
        // Physics values only for objects with physics lines (the rest feel the defaults).
        for p in ObjectValue::ALL.into_iter().filter(|p| t.physics.is_some() || !physics.contains(p)) {
            if let Ok(v) = game.property_at(id, p, time) {
                line = line.str(p.name(), &p.text(&v));
            }
        }
        line.finish()
    });
    let timers = game.timers().into_iter().map(|(name, next)| {
        let line = JsonLine::start().str("name", name);
        match next {
            Some(step) => line.int("next_step", step as usize),
            None => line.null("next_step"),
        }
        .finish()
    });
    let channels = game.channels().iter().map(|c| channel_json(game, c));
    let line = JsonLine::start()
        .raw("objects", &json::array(objects))
        .raw("timers", &json::array(timers))
        .raw("channels", &json::array(channels));
    match scripts_json(game) {
        Some(scripts) => line.raw("scripts", &scripts).finish(),
        None => line.finish(),
    }
}

/// One running channel: what it moves, and its ramp or its track.
fn channel_json(game: &Game, c: &lumel::game::Channel) -> String {
    use lumel::control::command::Value;
    use lumel::game::{Source, Target};
    let owner = c.owner.and_then(|id| game.get(id)).map_or("scene", |o| o.name.as_str());
    let text = |v: &Value| match (c.target, v) {
        (Target::Object(_, p), v) => p.text(v),
        (Target::Scene(p), v) => p.text(v),
        (Target::Clip(..), Value::Numbers(n)) => format!("{}", n[0]),
        (Target::Clip(..), _) => String::new(),
    };
    let property = match c.target {
        Target::Object(_, p) => p.name().to_string(),
        Target::Scene(p) => p.name().to_string(),
        Target::Clip(_, clip, which) => format!("clip {clip} {}", if which == 0 { "weight" } else { "speed" }),
    };
    let line = JsonLine::start().str("moves", owner).str("property", &property);
    match &c.source {
        Source::Ramp { start, steps, from, to, ease } => line
            .str("from", &text(from))
            .str("to", &text(to))
            .int("start_step", *start as usize)
            .int("end_step", (start + steps) as usize)
            .str("ease", ease.name()),
        Source::Track { track, .. } => line.str("track", game.track_name(*track as usize)),
    }
    .finish()
}

/// A world's scripts as a JSON object (`None` without scripts): its files,
/// the last 20 lines they printed, the last 20 errors and every named value.
fn scripts_json(game: &Game) -> Option<String> {
    let files = game.script_files();
    if files.is_empty() {
        return None;
    }
    let lines = game.script_lines();
    let last = |list: &[String]| -> Vec<String> { list[list.len().saturating_sub(20)..].to_vec() };
    let (log, errors) = (last(&lines.log), last(&lines.errors));
    fn strs(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }
    let values = game.value_texts();
    let values = values.iter().fold(JsonLine::start(), |line, (n, v)| line.str(n, v));
    let line = JsonLine::start()
        .strs("files", &files.iter().map(|f| f.0).collect::<Vec<_>>())
        .strs("log", &strs(&log))
        .strs("errors", &strs(&errors))
        .raw("values", &values.finish());
    Some(line.finish())
}

/// The live camera as a JSON object: name, mode, position, target, vertical
/// fov in degrees, wanted and actual distance from the target, blend
/// progress (1: no switch going on), whether the target is in sight, and
/// whether the player's body is hidden (too close). In a scene using the
/// camera building blocks, also their values; with lens, screen or layer
/// lines, also how it draws ([`view_keys`]).
pub fn camera_json(r: &Report, cameras: Option<&Cameras>) -> String {
    let mut line = JsonLine::start()
        .str("name", &r.name)
        .str("mode", r.mode.name())
        .nums("position", &xyz(r.position))
        .nums("target", &xyz(r.target))
        .num("fov", r.fov.to_degrees() as f64)
        .num("wanted_distance", r.wanted as f64)
        .num("distance", r.distance as f64)
        .num("blend", r.blend as f64)
        .bool("target_visible", r.target_visible)
        .bool("body_hidden", r.body_hidden);
    if let Some(b) = &r.blocks {
        let f64s = |v: [f32; 3]| v.map(|n| n as f64);
        let tracks: Vec<&str> = b.tracks.iter().map(String::as_str).collect();
        line = line
            .nums("offset", &f64s(b.offset))
            .nums("rotate", &f64s(b.rotate))
            .bool("turn_with", b.turn_with)
            .str("follows", &b.follows)
            .strs("tracks", &tracks);
    }
    match cameras.filter(|c| c.setup().views) {
        Some(c) => view_keys(line, c.live()).finish(),
        None => line.finish(),
    }
}

/// How a camera draws: projection, ortho_size, near, far, viewport
/// (fractions x, y, width, height), show, order and the layers it hides.
fn view_keys(line: JsonLine, rig: &Rig) -> JsonLine {
    let v = rig.viewport;
    let hide: Vec<&str> = rig.hide.iter().map(String::as_str).collect();
    line.str("projection", rig.projection.name())
        .num("ortho_size", rig.ortho_size as f64)
        .num("near", rig.near as f64)
        .num("far", rig.far as f64)
        .nums("viewport", &[v.x, v.y, v.width, v.height].map(|f| f as f64))
        .bool("show", rig.show)
        .num("order", rig.order as f64)
        .strs("hide", &hide)
}

/// Every camera the frame draws, in draw order: name, its pixels in the
/// window (x, y, width, height; the window is `(w, h)`), then [`view_keys`].
pub fn views_json(cameras: &Cameras, (w, h): (usize, usize)) -> String {
    let rigs = &cameras.setup().rigs;
    let items = cameras.pane_names().into_iter().filter_map(|name| {
        let rig = &rigs[cameras.setup().find(name)?];
        let area = rig.viewport.pixels(w, h).unwrap_or_default();
        Some(view_keys(JsonLine::start().str("name", name).ints("pixels", &area), rig).finish())
    });
    json::array(items)
}

/// The UI's values for a frame of `panes` on a `size` picture, its pins seen by the first pane's camera.
pub fn ui_values(game: &Game, session: &Session, panes: &[Pane], size: (usize, usize)) -> Values {
    let aspect = size.0 as f32 / size.1.max(1) as f32;
    let pins = panes.first().map(|p| lumel::ui::pins(&session.ui, game, &p.camera, aspect)).unwrap_or_default();
    Values { pins, ..Values::of(game) }
}

/// Draws the UI over the renderer's finished picture.
pub fn draw_ui(renderer: &mut Renderer, frame: &Frame, glyphs: &mut Glyphs) {
    if !frame.is_empty() {
        let (w, h) = (renderer.width(), renderer.height());
        lumel::ui::draw_frame(frame, renderer.pixels_mut(), w, h, glyphs);
    }
}

/// Prints how two pictures differ, and saves the red differences if asked.
pub fn diff(a_path: &str, b_path: &str, out: Option<&str>, tolerance: u8) -> Result<(), String> {
    let (a, b) = (png::load(a_path)?, png::load(b_path)?);
    if (a.width, a.height) != (b.width, b.height) {
        return Err(format!("{a_path} is {}x{} but {b_path} is {}x{}", a.width, a.height, b.width, b.height));
    }
    let d = compare::compare(&a.pixels, &b.pixels, a.width, tolerance);
    if let Some(path) = out {
        png::save(path, a.width, a.height, &compare::highlight(&a.pixels, &b.pixels, tolerance))?;
    }
    let line = JsonLine::start()
        .str("command", "diff")
        .str("a", a_path)
        .str("b", b_path)
        .int("width", a.width)
        .int("height", a.height)
        .int("tolerance", tolerance as usize)
        .bool("same", d.different == 0)
        .int("different", d.different)
        .num("percent", 100.0 * d.different as f64 / a.pixels.len() as f64)
        .int("max", d.max as usize)
        .num("mean", d.mean);
    let line = match d.area {
        Some(area) => line.ints("area", &area),
        None => line.null("area"),
    };
    println!("{}", line.opt_str("out", out).finish());
    Ok(())
}

/// Prints every doctor warning for the scene and camera, after the scene
/// file's own problems (`file`, empty for a built-in world), which name their line.
pub fn doctor(
    scene: &Scene,
    camera: &Camera,
    time: f32,
    file: &[Problem],
    saves: Option<&str>,
    world: World,
    card_missing: Option<String>,
) {
    let from_file = file.iter().map(|p| Warning {
        kind: p.kind,
        object: None,
        problem: format!("line {}: {}", p.line, p.what),
        fix: p.fix.clone(),
    });
    // A light a track, a rule or a script may turn up is not dark for good.
    let dark_for_now = |w: &Warning| {
        let name = w.object.and_then(|i| scene.objects.get(i)).map(|o| &*o.name);
        w.kind == "light_lights_nothing" && world.0.zip(name).is_some_and(|(game, name)| game.may_change_light(name))
    };
    let checks = doctor::check(scene, Some(camera), time).into_iter().filter(|w| !dark_for_now(w));
    let broke = world.1.map(|(step, what)| Warning {
        kind: "world_broke",
        object: None,
        problem: format!("running to {time} s, the world broke at step {step}: {what}"),
        fix: "look at what rules and scripts set in the steps before it (play --trace lists each step's changes)"
            .into(),
    });
    #[cfg(windows)]
    let software = card_missing.map(|why| Warning {
        kind: "software_card",
        object: None,
        problem: lumel::gpu12::software_line(&why),
        fix: "install the graphics card maker's newest driver; or draw with renderer vulkan if the card has Vulkan"
            .into(),
    });
    #[cfg(not(windows))]
    let software: Option<Warning> = card_missing.and(None);
    let warnings: Vec<Warning> = from_file.chain(checks).chain(broke).chain(software).collect();
    let line = JsonLine::start()
        .str("command", "doctor")
        .num("time", time as f64)
        .nums("camera", &xyz(camera.position))
        .int("objects", scene.objects.len())
        .int("problems", warnings.len())
        .raw("warnings", &json::array(warnings.iter().map(|w| warning_json(scene, w))));
    // Only scenes say: a built-in world prints what it always did.
    let line = match saves {
        Some(dir) => line.str("saves", dir),
        None => line,
    };
    println!("{}", line.finish());
}

/// The running world `doctor` looked at (none for a file that didn't load),
/// and the first step it broke at running to `--time`, if it did.
pub type World<'a> = (Option<&'a Game>, Option<(u64, String)>);

/// Warnings of one kind printed to stderr before the rest are summed up in one line.
const WARNINGS_SHOWN_PER_KIND: usize = 3;

/// Adds where the camera is and looks, and how many doctor warnings the
/// scene has. The warnings also go to stderr so a person sees them, at most
/// a few of each kind: a big world can have thousands of one kind.
fn viewpoint(line: JsonLine, scene: &Scene, camera: &Camera, time: f32) -> JsonLine {
    let warnings = doctor::check(scene, Some(camera), time);
    for text in warning_lines(&warnings) {
        eprintln!("{text}");
    }
    line.num("time", time as f64)
        .nums("camera", &xyz(camera.position))
        .nums("looking", &xyz(camera.forward()))
        .int("warnings", warnings.len())
}

/// The stderr lines for `warnings`: the first few of each kind in full, then
/// "... and N more KIND warnings" for each kind with more, in the order kinds first appear.
fn warning_lines(warnings: &[Warning]) -> Vec<String> {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    let mut lines = Vec::new();
    for w in warnings {
        let k = match kinds.iter().position(|(kind, _)| *kind == w.kind) {
            Some(k) => k,
            None => {
                kinds.push((w.kind, 0));
                kinds.len() - 1
            }
        };
        kinds[k].1 += 1;
        if kinds[k].1 <= WARNINGS_SHOWN_PER_KIND {
            lines.push(format!("warning: {} (fix: {}; run `lumel doctor` for all of them as JSON)", w.problem, w.fix));
        }
    }
    for (kind, count) in kinds {
        if count > WARNINGS_SHOWN_PER_KIND {
            let more = count - WARNINGS_SHOWN_PER_KIND;
            lines.push(format!("warning: ... and {more} more {kind} warnings (`lumel doctor` lists them all)"));
        }
    }
    lines
}

fn warning_json(scene: &Scene, w: &Warning) -> String {
    let line = JsonLine::start().str("kind", w.kind);
    let line = match w.object {
        Some(i) => line.int("object", i).str("name", &scene.label(i)),
        None => line.null("object").null("name"),
    };
    line.str("problem", &w.problem).str("fix", &w.fix).finish()
}

/// One object's report; in a scene with layer names, also the layers it is in.
fn object_json(o: &ObjectReport, scene: &Scene) -> String {
    let line = JsonLine::start()
        .int("index", o.index)
        .str("name", &o.name)
        .int("visible_pixels", o.visible_pixels)
        .int("unblocked_pixels", o.unblocked_pixels)
        .num("blocked", o.blocked() as f64)
        .num("sunlit", o.sunlit() as f64);
    let line = match o.screen_box {
        Some(b) => line.ints("screen_box", &b),
        None => line.null("screen_box"),
    };
    let line = match o.bounds {
        Some(b) => line.nums("center", &xyz(b.center())).nums("size", &xyz(b.size())),
        None => line.null("center").null("size"),
    };
    // A see-through object says how much it covers (opaque ones leave it out).
    let line = match scene.objects.get(o.index).map(|object| object.opacity) {
        Some(opacity) if opacity < 1.0 => line.num("opacity", opacity as f64),
        _ => line,
    };
    if scene.layers.is_empty() {
        return line.finish();
    }
    let bits = scene.objects.get(o.index).map_or(0, |object| object.layers);
    let names = lumel::scene_file::views::layer_names_of(&scene.layers, bits);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    line.strs("layers", &names).finish()
}

fn pixel_json(report: &Inspection, scene: &Scene, x: usize, y: usize) -> String {
    let line = JsonLine::start().int("x", x).int("y", y);
    let line = match report.at(x, y) {
        Some(p) => {
            let line = line
                .int("object", p.object)
                .str("name", &scene.label(p.object))
                .num("distance", p.distance as f64)
                .nums("point", &xyz(p.point))
                .bool("sunlit", p.sunlit);
            match report.lights {
                None => line,
                Some(_) => {
                    let each = p
                        .lights
                        .iter()
                        .map(|(name, k)| JsonLine::start().str("name", name).num("light", *k as f64).finish());
                    line.raw("lights", &json::array(each))
                }
            }
        }
        None => line.null("object"),
    };
    if !report.has_see_through() {
        return line.finish();
    }
    // The see-through objects in front of what the pixel shows, nearest first.
    let each = report
        .through(x, y)
        .into_iter()
        .map(|i| JsonLine::start().int("object", i).str("name", &scene.label(i)).finish());
    line.raw("through", &json::array(each)).finish()
}

/// The inspected view's lights: `{in_view, left_out, full_clusters}`.
fn lights_json(lights: &lumel::render::ViewLights) -> String {
    JsonLine::start()
        .int("in_view", lights.in_view)
        .int("left_out", lights.left_out)
        .int("full_clusters", lights.full_clusters)
        .finish()
}

pub fn xyz(v: Vec3) -> [f64; 3] {
    [v.x as f64, v.y as f64, v.z as f64]
}

/// The image size, what drew it and the render settings: `renderer` is
/// "cpu" or "gpu", `adapter` the graphics card's name (null on the CPU).
fn describe(size: (usize, usize), settings: &RenderSettings, adapter: Option<&str>) -> JsonLine {
    let line = JsonLine::start()
        .int("width", size.0)
        .int("height", size.1)
        .str("renderer", if adapter.is_some() { "gpu" } else { "cpu" });
    let line = match adapter {
        Some(name) => line.str("adapter", name),
        None => line.null("adapter"),
    };
    line.int("threads", settings.threads)
        .bool("shadows", settings.shadows)
        .bool("antialias", settings.antialias)
        .str("view", settings.view.name())
        .bool("boxes", settings.boxes)
}

/// Adds the time of each render step.
fn pass_times(line: JsonLine, ms: PassTimes) -> JsonLine {
    line.num("ms_shadow", ms.shadow as f64)
        .num("ms_geometry", ms.geometry as f64)
        .num("ms_pixels", ms.pixels as f64)
        .num("ms_post", ms.post as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_draws_through_the_scene_cameras_film() {
        let text = "lumel scene 1\nstart 0 1.6 6 look 0 1 0\ncamera eyes\n  mode first-person\n  \
                    depth-of-field on\nobject box\n  shape box\n  at 0 0.5 0\n";
        let (file, problems) = lumel::scene_file::parse(text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let game = Game::from_scene_file(&file, std::path::Path::new(".")).unwrap();
        let place = Place::World(lumel::demo::World::Demo);
        let player = Stepper::new(&place).player;
        let camera = bench_view(&game, &place, &player, 1.0);
        assert!(camera.film.dof.on, "the scene camera's film");
        assert_eq!(camera.position, place.orbit_camera(1.0).position, "through the orbit camera");
        // A world without cameras of its own keeps the orbit camera's film.
        let world = lumel::demo::World::Demo;
        let plain = Game::from_scene(world.build(None), world.default_camera());
        assert!(!bench_view(&plain, &place, &player, 1.0).film.dof.on);
    }
}
