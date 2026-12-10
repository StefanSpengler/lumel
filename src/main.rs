//! The lumel app: a window to fly around the demo world or a scene file,
//! plus headless commands (`headless.rs`, `play.rs`, `file_check.rs`) that
//! print exactly one JSON line on stdout, so scripts and other tools can read
//! the result. This file picks the command and what it runs in (a built-in
//! world or a scene file: [`Place`]) and the start camera. Exit codes: 0 = ok,
//! 1 = runtime error (e.g. unreadable file), 2 = bad arguments. A program
//! made by `lumel export` finds its pack first and runs its game instead
//! (`export::game`).

mod cli;
mod export;
mod file_check;
mod frames;
mod headless;
mod json;
mod listen;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod mouse_look;
#[cfg(windows)]
mod os_window;
mod piece_move;
mod play;
mod replay;
mod soak;
mod studio;
mod ui_run;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
mod window {
    pub fn run(
        _: lumel::game::Game,
        _: lumel::render::Renderer,
        _: lumel::camera::Camera,
        _: &crate::cli::Cli,
        _: Option<lumel::scene_file::SceneFileTextures>,
        _: crate::ui_run::Session,
    ) -> Result<(), String> {
        Err("the window needs Windows for now; every headless command works here".into())
    }
}

use cli::{Backend, Cli, Command};
use lumel::camera::Camera;
use lumel::control::script::Script;
use lumel::control::Player;
use lumel::demo::World;
use lumel::framing;
use lumel::game::{Game, Report};
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{Pane, RenderSettings, Renderer};
use lumel::scene::Scene;
use lumel::scene_file::{Problem, SceneFile, SceneFileTextures};
use std::path::Path;

/// Why a run stopped: bad arguments (exit 2) or a problem while running (exit 1).
enum Failure {
    Usage(String),
    Runtime(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::Runtime(message)
    }
}

/// Starts making the graphics card's device now, while the scene loads,
/// for the commands that will draw on it (the window always shows its
/// frames through the card): `lumel::gpu`'s `warm.rs`.
fn warm_up_card(cli: &Cli) {
    let software = matches!(cli.backend(), Backend::Gpu { software: true });
    let card = match &cli.command {
        Command::Window => true,
        Command::Shot { .. } | Command::Bench => cli.backend() != Backend::Cpu && cli.edit.is_none(),
        _ => false,
    };
    #[cfg(windows)]
    if card {
        lumel::gpu::warm_up(lumel::gpu::GpuOptions { software, debug: std::env::var_os("LUMEL_GPU_DEBUG").is_some() });
    }
    #[cfg(not(windows))]
    let _ = (card, software);
}

fn main() {
    headless::mark_start();
    // A game made by `lumel export` plays its game instead (a damaged one says so).
    if let Ok(me) = std::env::current_exe() {
        match lumel::assets::find(&me) {
            Ok(None) => {}
            Ok(Some(pack)) => export::game::main(lumel::assets::mount(pack)),
            Err(e) => export::game::fail(&me.file_stem().unwrap_or_default().to_string_lossy(), &e, 1),
        }
    }
    let cli = match cli::parse_os(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("error: {e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    warm_up_card(&cli);
    let result = run(&cli);
    // A warm-up nobody took (the command failed first) ends before the process does.
    #[cfg(windows)]
    lumel::gpu::settle_warm_up();
    match result {
        Ok(()) => {}
        Err(Failure::Usage(e)) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
        Err(Failure::Runtime(e)) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

fn run(cli: &Cli) -> Result<(), Failure> {
    match &cli.command {
        Command::Help { topic } => {
            let text = cli::help_text(topic.as_deref());
            println!("{}", text.trim_end());
            return Ok(());
        }
        Command::Diff { a, b } => {
            let tolerance = cli.tolerance.unwrap_or(cli::DEFAULT_TOLERANCE);
            return Ok(headless::diff(a, b, cli.out.as_deref(), tolerance)?);
        }
        Command::Gpu => return gpu_probe(cli),
        Command::Check { path } => return Ok(file_check::check(path)?),
        Command::Format { path } => return Ok(file_check::format(path)?),
        Command::MovePiece { from, to } => return Ok(piece_move::move_piece(from, to)?),
        Command::Export(options) => return Ok(export::export(options)?),
        Command::Edit { path } => return Ok(studio_window(path.as_deref(), cli)?),
        Command::Batch { path } => return batch(path),
        Command::Checks { path } => return Ok(replay::checks::run(cli, path)?),
        Command::Shot { path } if cli.edit.is_some() => {
            return Ok(studio::headless::shot(cli.edit.as_deref().unwrap_or_default(), path, cli)?)
        }
        Command::Bench if cli.edit.is_some() => {
            return Ok(studio::headless::bench(cli.edit.as_deref().unwrap_or_default(), cli)?)
        }
        Command::Play { script } if studio::run::scene_of(script).is_some() => return studio_run(script, cli),
        _ => {}
    }
    // A script names the world or scene it was recorded in; play replays it there.
    // `listen` runs exactly as play does: the same script handling, the same steps.
    let script = match (&cli.command, script_path(cli)) {
        (_, Some(path)) => Some(play::read(path)?),
        (Command::Listen, None) => Some(listen::idle_script()),
        _ => None,
    };
    let with_place;
    let cli = match (&script, script_path(cli)) {
        (Some(s), Some(path)) => {
            with_place = place_of_script(cli, s, path)?;
            &with_place
        }
        _ => cli,
    };
    let place = match &cli.scene_file {
        Some(path) => Place::read_scene_file(path, cli)?,
        None => Place::World(cli.world),
    };
    let extra = cli.obj.as_deref().map(Mesh::load_obj).transpose()?;
    let mut game = place.game(extra, cli)?;
    // One clock: a picture, inspect or doctor at --time runs the world's real
    // steps there from the start, no input (scripts, tracks, physics, clips), then looks.
    // (Without --time, the world as it starts; things that move by the clock alone
    // are drawn at the default time, 1 s, as before.)
    let mut player = Player::new(place.default_camera(), 0.0, false);
    let mut broke = None;
    if matches!(cli.command, Command::Shot { .. } | Command::Inspect | Command::Doctor) {
        if let (Some(name), true) = (&cli.camera_name, game.cameras().is_some()) {
            game.use_camera(name).map_err(|e| Failure::Usage(format!("--camera {name}: {e}")))?;
        }
        player.set_mode(game.mode());
        // Without --time: the world as it starts (spinners and movers drawn at the default time).
        broke = game.run_to(&mut player, if cli.time_given { cli.time } else { 0.0 });
    }
    if cli.walkmap {
        game.show_walkmap(cli.route).map_err(|e| format!("--view walkmap: {e}"))?;
    }
    let settings = RenderSettings {
        shadows: cli.shadows,
        antialias: cli.antialias,
        threads: cli.threads.unwrap_or_else(|| RenderSettings::default().threads),
        view: cli.view,
        boxes: cli.boxes,
    };
    let camera = start_camera(cli, &place, game.scene(), settings.threads)?;
    let (live, panes) = match scene_camera_view(cli, &mut game, &player)? {
        Some(v) => (Some((v.report, v.live)), v.panes),
        None => (None, vec![Pane::full(camera)]),
    };
    let camera = live.as_ref().map_or(camera, |(_, pane)| pane.camera);
    let mut session = session(cli, &place, script.as_ref())?;
    let caption = cli.text.as_ref().map(headless::Caption::read).transpose()?;
    if let (Backend::Gpu { software }, Command::Shot { .. } | Command::Bench | Command::Soak) =
        (cli.backend(), &cli.command)
    {
        let view = (camera, &panes[..]);
        return Ok(run_gpu(cli, &place, &mut game, settings, view, software, &session, caption.as_ref())?);
    }
    // The window takes only the settings from this one (it makes its own CPU
    // renderer, at the window's size, for --cpu): no picture-sized buffers for it.
    let size = match &cli.command {
        Command::Window => (1, 1),
        _ => (cli.width, cli.height),
    };
    let mut renderer = Renderer::with_settings(size.0, size.1, settings);
    let aspect = cli.width as f32 / cli.height.max(1) as f32;
    let pins = lumel::ui::pins(&session.ui, &game, &camera, aspect);
    let values = lumel::ui::Values { pins, ..lumel::ui::Values::of(&game) };
    let scene = game.scene();
    match &cli.command {
        Command::Window => window::run(game, renderer, camera, cli, place.into_textures(), session)?,
        Command::Play { .. } | Command::Listen => {
            let script = script.expect("read above");
            let path = script_path(cli).unwrap_or("(5 s standing still)");
            if let Some(words) = &script.ui_state {
                session.state =
                    lumel::ui::UiState::from_words(&session.ui, words).map_err(|e| format!("{path} {e}"))?;
            }
            let listen = cli.out.as_deref().filter(|_| cli.command == Command::Listen);
            play::run(game, cli, path, script, camera, renderer.settings, &mut session, listen)?
        }
        Command::Replay { script: path } => {
            let script = script.expect("read above");
            let start = replay::Start { camera, time: cli.time, settings: renderer.settings };
            // The same world and UI again, from their start: a jump back replays from there.
            let mut fresh = || -> Result<(Game, ui_run::Session), String> {
                let extra = cli.obj.as_deref().map(Mesh::load_obj).transpose()?;
                let session = self::session(cli, &place, Some(&script)).map_err(|f| match f {
                    Failure::Usage(e) | Failure::Runtime(e) => e,
                })?;
                Ok((place.game(extra, cli)?, session))
            };
            replay::run(cli, path, &script, (game, session), start, &mut fresh)?
        }
        Command::Shot { path } => {
            let ui = session.frame((cli.width, cli.height), &values);
            let panes = session.fit(panes, (cli.width, cli.height), &values);
            headless::shot(scene, &mut renderer, (&camera, &panes), cli.time, path, &ui, caption.as_ref())?
        }
        Command::Bench => {
            headless::bench(&mut game, &place, &mut renderer, (cli.frames, cli.times.as_deref()), &session)?
        }
        Command::Soak => {
            let size = (cli.width, cli.height);
            let mut glyphs = lumel::text::Glyphs::default();
            let named = (&place, cli.scene_file.as_deref().unwrap_or(place.name()));
            let steady = soak::run(&mut game, named, &session, size, soak_seconds(cli), |scene, panes, time, ui| {
                renderer.render_panes(scene, panes, time);
                headless::draw_ui(&mut renderer, ui, &mut glyphs);
                Ok(())
            })?;
            soak_result(steady)?
        }
        Command::Inspect => {
            let tree = (!session.ui.is_empty()).then(|| ui_run::tree_json(&session, (cli.width, cli.height), &values));
            // What plays once the first step starts it (music, emitters), for a scene with sounds.
            let sound = session.sound.active().then(|| {
                session.sound.follow(false);
                session.sound.end_step(&game, &camera);
                listen::voices_json(&session.sound)
            });
            let pane = live.as_ref().map_or(Pane::full(camera), |(_, pane)| *pane);
            let size = (cli.width, cli.height);
            let views = game.cameras().filter(|c| c.setup().views).map(|c| headless::views_json(c, size));
            let live = live.as_ref().map(|(report, _)| headless::camera_json(report, game.cameras()));
            let rules = game.has_rules().then(|| headless::rules_json(&game, cli.time));
            let scene = game.scene();
            let bodies = headless::bodies_json(&game);
            let props = headless::scene_props_json(&game);
            let pieces = match &place {
                Place::SceneFile { path, scene_file, .. } => headless::pieces_json(path, scene_file),
                Place::World(_) => None,
            };
            let more = (live, views, rules, tree);
            headless::inspect(scene, &mut renderer, &pane, cli.time, cli.pixel, more, (sound, bodies, props, pieces))
        }
        Command::Doctor => {
            // Where the window keeps this game's saves (looked up, nothing made).
            let saves = match &place {
                Place::SceneFile { path, scene_file, .. } => match &cli.saves {
                    Some(dir) => Some(dir.clone()),
                    None => lumel::save::folder::player_dir(&game_name(path, scene_file))
                        .map(|d| d.to_string_lossy().into_owned()),
                },
                Place::World(_) => None,
            };
            // Also a tag the scripts use that nothing sets (`game::tag_check`).
            let mut problems = place.problems().to_vec();
            if let Place::SceneFile { path, scene_file, .. } = &place {
                let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
                problems.extend(lumel::game::tag_check::problems(scene_file, dir));
            }
            headless::doctor(scene, &camera, cli.time, &problems, saves.as_deref(), (Some(&game), broke.take()))
        }
        Command::Help { .. }
        | Command::Edit { .. }
        | Command::Diff { .. }
        | Command::Gpu
        | Command::Check { .. }
        | Command::Format { .. }
        | Command::MovePiece { .. }
        | Command::Batch { .. }
        | Command::Checks { .. }
        | Command::Export(_) => {
            unreachable!("handled above")
        }
    }
    Ok(())
}

/// `lumel edit`: the studio's window (Windows only).
fn studio_window(path: Option<&str>, cli: &Cli) -> Result<(), String> {
    #[cfg(windows)]
    return studio::window::run(path, cli);
    #[cfg(not(windows))]
    {
        let _ = (path, cli);
        Err("the studio's window needs Windows for now; shot --edit and studio run files work here".into())
    }
}

/// `lumel batch FILE`: each line is one headless command, run here one
/// after another, so the graphics card's driver loads once (a new process
/// spends 0.6-8 s on it; a second device in the same one 0.2 s). The frame
/// budget check (`tests/frame_budget.rs`) runs every case this way.
fn batch(path: &str) -> Result<(), Failure> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    #[cfg(windows)]
    return lumel::gpu::sharing_device(|| batch_lines(path, &text));
    #[cfg(not(windows))]
    return batch_lines(path, &text);
}

fn batch_lines(path: &str, text: &str) -> Result<(), Failure> {
    let lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    for (n, line) in lines {
        let at = |e: String| format!("{path}:{}: {e}", n + 1);
        let cli = cli::parse(words(line)).map_err(|e| Failure::Usage(at(e)))?;
        if matches!(cli.command, Command::Window | Command::Edit { .. } | Command::Batch { .. }) {
            return Err(Failure::Usage(at("batch runs headless commands: not the window, edit or batch".into())));
        }
        run(&cli).map_err(|f| match f {
            Failure::Usage(e) => Failure::Usage(at(e)),
            Failure::Runtime(e) => Failure::Runtime(at(e)),
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_batch_lines_quoted_words_keep_their_spaces() {
    let w = words(r#"  play "C:\My Runs\a.txt"  --times x.txt "" "#);
    assert_eq!(w, ["play", r"C:\My Runs\a.txt", "--times", "x.txt", ""]);
}

/// A batch line's words: split at spaces, except inside double quotes
/// (a path with spaces), which are left out.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

/// `lumel gpu`: what the card supports through Direct3D 12, one JSON line.
fn gpu_probe(cli: &Cli) -> Result<(), Failure> {
    #[cfg(windows)]
    {
        // A PC without Direct3D 12 answers "d3d12": false and why: that is an answer, not an error.
        let software = matches!(cli.backend(), cli::Backend::Gpu { software: true });
        let line = json::JsonLine::start().str("command", "gpu");
        let line = match lumel::gpu12::probe::probe(software) {
            Ok(p) => {
                let compiled = lumel::gpu12::ray_shadows::compiled();
                // `sun-shadow-rays` needs both: the card's ray queries and this build's dxc-compiled shader.
                let why = match (p.ray_queries(), compiled) {
                    (true, true) => "",
                    (false, _) => "the card has no DXR 1.1 ray queries",
                    (true, false) => "built without dxc (Windows SDK), so the ray query shader is missing",
                };
                line.bool("d3d12", true)
                    .str("adapter", &p.adapter)
                    .int("binding_tier", p.features.binding_tier as usize)
                    .str("shader_model", &p.features.shader_model_name())
                    .str("raytracing", &p.features.raytracing_name())
                    .bool("ray_queries", p.ray_queries())
                    .bool("bindless", p.bindless())
                    .bool("ray_shadows", why.is_empty())
                    .str("ray_shadows_why", why)
            }
            Err(e) => line.bool("d3d12", false).str("error", &e),
        };
        println!("{}", line.finish());
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = cli;
        Err(Failure::Runtime("Direct3D 12 needs Windows".into()))
    }
}

/// `lumel play RUN.txt` for a studio run file: exit 1 if an expect failed.
fn studio_run(script: &str, cli: &Cli) -> Result<(), Failure> {
    let settings = RenderSettings::default();
    let passed = match cli.backend() {
        #[cfg(windows)]
        cli::Backend::Gpu { software } => {
            let mut gpu = lumel::gpu12::headless_card(cli.d3d12, (cli.width, cli.height), settings, software)?;
            studio::run::run(script, studio::run::Painter::Gpu(&mut *gpu))?
        }
        _ => studio::run::run(script, studio::run::Painter::Cpu(settings))?,
    };
    match passed {
        true => Ok(()),
        false => Err(Failure::Runtime(format!("{script}: an expect failed (listed above)"))),
    }
}

/// The script file `play` or `listen` runs, if any.
fn script_path(cli: &Cli) -> Option<&str> {
    match &cli.command {
        Command::Play { script } | Command::Replay { script } => Some(script),
        Command::Listen => cli.script.as_deref(),
        _ => None,
    }
}

/// The UI the command runs: the scene's UI files, then a play script's
/// (relative to the script), then `--ui`; `--show` screens on top.
fn session(cli: &Cli, place: &Place, script: Option<&Script>) -> Result<ui_run::Session, Failure> {
    let mut extra = Vec::new();
    if let (Some(script), Some(path)) = (script, script_path(cli)) {
        let dir = files_of_script(path);
        extra.extend(script.ui.iter().map(|u| dir.join(u).to_string_lossy().into_owned()));
    }
    extra.extend(cli.ui.iter().cloned());
    let scene_file = match place {
        Place::SceneFile { path, scene_file, .. } => Some((path.as_str(), &**scene_file)),
        Place::World(_) => None,
    };
    let paths = ui_run::paths(scene_file, &extra);
    let size = (cli.width, cli.height);
    let mut session = ui_run::Session::new(&paths, &extra, scene_file.map(|s| s.0), cli.world, size)?;
    session.show(&cli.show).map_err(Failure::Usage)?;
    Ok(session)
}

/// What a command runs in: a built-in world, or a scene file (with its
/// warnings and its images, each file read once).
pub enum Place {
    World(World),
    SceneFile { path: String, scene_file: Box<SceneFile>, problems: Vec<Problem>, textures: SceneFileTextures },
}

impl Place {
    /// Reads the scene file at `path`. A scene with errors can't be used: the
    /// errors are the run's error, and `doctor` first prints them as its warnings.
    fn read_scene_file(path: &str, cli: &Cli) -> Result<Place, Failure> {
        let (scene_file, problems, textures) = lumel::scene_file::read_with_images(path)?;
        if let Some(errors) = lumel::scene_file::errors(path, &problems) {
            if cli.command == Command::Doctor {
                headless::doctor(
                    &Scene::default(),
                    &scene_file.start_camera(),
                    cli.time,
                    &problems,
                    None,
                    (None, None),
                );
            }
            return Err(Failure::Runtime(errors));
        }
        Ok(Place::SceneFile { path: path.to_string(), scene_file: Box::new(scene_file), problems, textures })
    }

    /// The running world at its start. `extra` (a loaded model) only goes
    /// into the demo world. A scene's game starts its run: its saves go where `cli` says.
    fn game(&self, extra: Option<Mesh>, cli: &Cli) -> Result<Game, String> {
        match self {
            Place::World(world) => Ok(Game::from_scene(world.build(extra), world.default_camera())),
            Place::SceneFile { path, scene_file, textures, .. } => {
                let dir = Path::new(path).parent().unwrap_or(Path::new(""));
                let carry = run_start(path, scene_file, cli)?;
                Game::from_scene_file_carrying(scene_file, dir, textures, carry).map_err(|e| format!("{path} {e}"))
            }
        }
    }

    /// The scene's images, for the window's live reload to keep current.
    fn into_textures(self) -> Option<SceneFileTextures> {
        match self {
            Place::World(_) => None,
            Place::SceneFile { textures, .. } => Some(textures),
        }
    }

    /// What `bench` calls it: demo, stress, textured or scene.
    pub fn name(&self) -> &'static str {
        match self {
            Place::World(world) => world.name(),
            Place::SceneFile { .. } => "scene",
        }
    }

    fn default_camera(&self) -> Camera {
        match self {
            Place::World(world) => world.default_camera(),
            Place::SceneFile { scene_file, .. } => scene_file.start_camera(),
        }
    }

    fn look_at(&self) -> Vec3 {
        match self {
            Place::World(world) => world.look_at(),
            Place::SceneFile { scene_file, .. } => scene_file.look_at(),
        }
    }

    /// The camera `bench` flies at `time` seconds.
    pub fn orbit_camera(&self, time: f32) -> Camera {
        match self {
            Place::World(world) => world.orbit_camera(time),
            Place::SceneFile { scene_file, .. } => scene_file.orbit_camera(time),
        }
    }

    /// The scene file's warnings (none for a built-in world).
    fn problems(&self) -> &[Problem] {
        match self {
            Place::World(_) => &[],
            Place::SceneFile { problems, .. } => problems,
        }
    }
}

/// The game name of the scene at `path` (its `game` line, else its folder's
/// name; in an exported game, the name its folder gave, so saves stay put).
pub fn game_name(path: &str, scene_file: &SceneFile) -> String {
    if let Some(pack) = lumel::assets::mounted() {
        // Made safe again: a pack is a file anyone may have changed.
        return lumel::save::folder::game_name(Some(&pack.meta.game), Path::new(""));
    }
    lumel::save::folder::game_name(scene_file.game_lines.game.as_ref().map(|g| g.value.as_str()), Path::new(path))
}

/// The folder a play script's file names are relative to: its own, or in
/// an exported game the game's (a run file sits beside its scene).
fn files_of_script(script_path: &str) -> &Path {
    match lumel::assets::mounted() {
        Some(_) => Path::new(""),
        None => Path::new(script_path).parent().unwrap_or(Path::new("")),
    }
}

/// The start of a run in the scene at `path`: its file and where its saves go (`Cli::saves_place`).
pub fn run_start(path: &str, scene_file: &SceneFile, cli: &Cli) -> Result<lumel::game::switch::Carry, String> {
    let game = game_name(path, scene_file);
    let saves = lumel::save::folder::saves(&game, &cli.saves_place())?;
    Ok(lumel::game::switch::Carry::start(Path::new(path), game, saves))
}

/// `cli` for playing `script` (read from `script_path`): in the world or
/// scene the script names, which `--scene` must not contradict.
fn place_of_script(cli: &Cli, script: &Script, script_path: &str) -> Result<Cli, Failure> {
    let mismatch = |given: String, made_in: String| {
        Failure::Usage(format!("{given} doesn't match the script, which was made in {made_in}"))
    };
    if script.world.is_some() {
        let world = World::from_tag(script.world);
        if let Some(file) = &cli.scene_file {
            return Err(mismatch(format!("--scene {file}"), format!("the {} world", world.name())));
        }
        if cli.world != World::Demo && cli.world != world {
            return Err(mismatch(format!("--scene {}", cli.world.name()), format!("the {} world", world.name())));
        }
        return Ok(Cli { world, ..cli.clone() });
    }
    let Some(scene) = &script.scene else { return Ok(cli.clone()) };
    // Relative to the script's folder, as the window writes it next to its recording.
    let path = files_of_script(script_path).join(scene).to_string_lossy().into_owned();
    if cli.scene_given {
        return Err(mismatch(format!("--scene {}", cli.world.name()), format!("the scene {path}")));
    }
    if let Some(given) = cli.scene_file.as_ref().filter(|given| !same_file(given, &path)) {
        return Err(mismatch(format!("--scene {given}"), format!("the scene {path}")));
    }
    // A recording only replays the same in the scene it was made in. (An
    // unreadable scene file is reported when it is read, below.)
    let read = lumel::scene_file::read_with_images(&path);
    if let (Some(recorded), Ok((scene_file, _, textures))) = (script.fingerprint, read) {
        let dir = Path::new(&path).parent().unwrap_or(Path::new(""));
        let now = lumel::ui::scene_fingerprint(&scene_file, dir, &textures);
        // Replay runs it anyway: its hashes or a check's kept state name the first frame that differs.
        if now != recorded && matches!(cli.command, Command::Replay { .. }) {
            eprintln!("warning: {path} has changed since {script_path} was recorded (fingerprint {now:016x}, recorded {recorded:016x})");
        } else if now != recorded {
            return Err(Failure::Usage(format!(
                "{path} has changed since the script was recorded: its fingerprint is {now:016x}, \
                 the script's is {recorded:016x} (record it again, or remove the fingerprint from \
                 the script's scene line to play it anyway)"
            )));
        }
    }
    Ok(Cli { scene_file: Some(path), ..cli.clone() })
}

/// Whether two paths name the same file (by their full paths if both exist).
fn same_file(a: &str, b: &str) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => Path::new(a) == Path::new(b),
    }
}

/// `shot --gpu` and `bench --gpu`.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn run_gpu(
    cli: &Cli,
    place: &Place,
    game: &mut Game,
    settings: RenderSettings,
    (camera, panes): (Camera, &[Pane]),
    software: bool,
    session: &ui_run::Session,
    caption: Option<&headless::Caption>,
) -> Result<(), String> {
    let options = lumel::gpu::GpuOptions { software, debug: std::env::var_os("LUMEL_GPU_DEBUG").is_some() };
    if cli.vulkan {
        let mut gpu = lumel::gpuvk::VulkanRenderer::headless(cli.width, cli.height, settings)?;
        if cli.ray_shadows {
            gpu.set_ray_traced_shadows(true)?;
        }
        return gpu_command(cli, place, game, (camera, panes), session, caption, &mut gpu);
    }
    if cli.d3d12 {
        let mut gpu = lumel::gpu12::D3d12Renderer::headless(cli.width, cli.height, settings, software)?;
        // `--ray-shadows` traces whatever the scene says; a card without ray queries says why.
        if cli.ray_shadows {
            gpu.set_ray_traced_shadows(true)?;
        }
        return gpu_command(cli, place, game, (camera, panes), session, caption, &mut gpu);
    }
    let mut gpu = lumel::gpu::GpuRenderer::headless(cli.width, cli.height, settings, options)?;
    gpu_command(cli, place, game, (camera, panes), session, caption, &mut gpu)
}

/// `shot`, `soak` or `bench` on either graphics card renderer.
#[cfg(windows)]
fn gpu_command(
    cli: &Cli,
    place: &Place,
    game: &mut Game,
    (camera, panes): (Camera, &[Pane]),
    session: &ui_run::Session,
    caption: Option<&headless::Caption>,
    gpu: &mut impl lumel::gpu12::Card,
) -> Result<(), String> {
    match &cli.command {
        Command::Shot { path } => {
            let aspect = cli.width as f32 / cli.height.max(1) as f32;
            let pins = lumel::ui::pins(&session.ui, game, &camera, aspect);
            let values = lumel::ui::Values { pins, ..lumel::ui::Values::of(game) };
            let ui = session.frame((cli.width, cli.height), &values);
            let panes = &session.fit(panes.to_vec(), (cli.width, cli.height), &values)[..];
            headless::shot_gpu(game.scene(), gpu, (&camera, panes), cli.time, path, &ui, caption)
        }
        Command::Soak => {
            let mut glyphs = lumel::text::Glyphs::default();
            let size = (cli.width, cli.height);
            let named = (place, cli.scene_file.as_deref().unwrap_or(place.name()));
            let steady = soak::run(game, named, session, size, soak_seconds(cli), |scene, panes, time, ui| {
                gpu.render_panes(scene, panes, time)?;
                gpu.draw_ui(ui, &mut glyphs)?;
                gpu.finish().map(|_| ())
            })?;
            soak_result(steady)
        }
        _ => headless::bench_gpu(game, place, gpu, (cli.frames, cli.times.as_deref(), cli.card_alone), session),
    }
}

/// How long `soak` runs: `--seconds`, else a minute.
fn soak_seconds(cli: &Cli) -> f32 {
    cli.seconds.unwrap_or(60.0)
}

/// A soak whose memory or handles kept growing is a failed run (exit 1).
fn soak_result(steady: bool) -> Result<(), String> {
    match steady {
        true => Ok(()),
        false => Err("memory or handles kept growing through the second half (the JSON line has the slopes)".into()),
    }
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn run_gpu(
    _: &Cli,
    _: &Place,
    _: &mut Game,
    _: RenderSettings,
    _: (Camera, &[Pane]),
    _: bool,
    _: &ui_run::Session,
    _: Option<&headless::Caption>,
) -> Result<(), String> {
    Err("drawing on the graphics card needs Windows for now; leave out --gpu".into())
}

/// Shot and inspect in a scene with cameras look through its live camera
/// (or `--camera NAME`, chosen before the world ran) with the world run to
/// `--time` (`player`: the body that stood at the start through it), unless
/// `--camera X,Y,Z`, `--look` or `--frame` choose the view. The view and
/// the live camera's report.
fn scene_camera_view(cli: &Cli, game: &mut Game, player: &Player) -> Result<Option<SceneCameraView>, Failure> {
    let chosen = cli.camera.is_some() || cli.look.is_some() || cli.frame.is_some();
    if !matches!(cli.command, Command::Shot { .. } | Command::Inspect) || chosen || game.cameras().is_none() {
        return match &cli.camera_name {
            Some(name) => Err(Failure::Usage(format!("--camera {name}: this scene has no camera lines"))),
            None => Ok(None),
        };
    }
    let report = game.camera_report(player).expect("the scene has cameras");
    let view = game.view(player);
    let rig = game.cameras().expect("the scene has cameras").live();
    let live = Pane { camera: view, viewport: rig.viewport, hide: rig.hide_bits };
    Ok(Some(SceneCameraView { report, panes: game.panes(player, view, 1.0), live }))
}

/// What shot and inspect see through a scene's cameras ([`scene_camera_view`]).
struct SceneCameraView {
    report: Report,
    /// Every camera the frame draws, in order.
    panes: Vec<Pane>,
    /// The live camera's.
    live: Pane,
}

/// The camera from `--camera`/`--look`, or one pointed at the `--frame` object.
fn start_camera(cli: &Cli, place: &Place, scene: &Scene, threads: usize) -> Result<Camera, Failure> {
    let default = place.default_camera();
    let Some(name) = &cli.frame else {
        return Ok(match (cli.camera, cli.look) {
            (None, None) => default,
            (position, look) => {
                Camera::new(position.unwrap_or(default.position)).looking_at(look.unwrap_or(place.look_at()))
            }
        });
    };
    let index = scene.find(name).ok_or_else(|| {
        let names: Vec<String> = (0..scene.objects.len()).map(|i| format!("{i} {}", scene.label(i))).collect();
        Failure::Usage(format!("--frame: there is no object '{name}'. The objects are: {}", names.join(", ")))
    })?;
    let label = scene.label(index);
    let center = scene
        .object_bounds(index, cli.time)
        .ok_or_else(|| Failure::Runtime(format!("{label} has no triangles, so there is nothing to point at")))?
        .center();
    let hint = cli.camera.unwrap_or(default.position) - center;
    let aspect = cli.width as f32 / cli.height as f32;
    let framed = framing::frame_object(scene, index, cli.time, hint, aspect, threads).expect("the object has a box");
    if framed.blocked > framing::CLEAR_ENOUGH {
        eprintln!(
            "warning: every side of {label} is partly hidden; the clearest view hides {:.0}% of it",
            framed.blocked * 100.0
        );
    }
    Ok(framed.camera)
}
