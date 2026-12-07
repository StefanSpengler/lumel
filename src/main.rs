//! The lumel app: a window to fly around the demo world, plus headless
//! commands (`headless.rs`, `play.rs`) that print exactly one JSON line on stdout, so
//! scripts and other tools can read the result. Exit codes: 0 = ok,
//! 1 = runtime error (e.g. unreadable file), 2 = bad arguments.

mod cli;
mod headless;
mod json;
#[cfg(windows)]
mod os_window;
mod play;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
mod window {
    pub fn run(
        _: &lumel::scene::Scene,
        _: lumel::render::Renderer,
        _: lumel::camera::Camera,
        _: &crate::cli::Cli,
    ) -> Result<(), String> {
        Err("the window needs Windows for now; every headless command works here".into())
    }
}

use cli::{Backend, Cli, Command};
use lumel::camera::Camera;
use lumel::demo::World;
use lumel::framing;
use lumel::mesh::Mesh;
use lumel::render::{RenderSettings, Renderer};
use lumel::scene::Scene;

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

fn main() {
    let cli = match cli::parse_os(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("error: {e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    match run(&cli) {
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
        Command::Help => {
            println!("{}", cli::USAGE);
            return Ok(());
        }
        Command::Diff { a, b } => {
            let tolerance = cli.tolerance.unwrap_or(cli::DEFAULT_TOLERANCE);
            return Ok(headless::diff(a, b, cli.out.as_deref(), tolerance)?);
        }
        _ => {}
    }
    // A script names the world it was recorded in; play replays it there.
    let script = match &cli.command {
        Command::Play { script } => Some(play::read(script)?),
        _ => None,
    };
    let with_world;
    let cli = match &script {
        Some(s) if s.world.is_some() => {
            let world = World::from_tag(s.world);
            if cli.world != World::Demo && cli.world != world {
                return Err(Failure::Usage(format!(
                    "--scene {} doesn't match the script, which was made in the {} world",
                    cli.world.name(),
                    world.name()
                )));
            }
            with_world = Cli { world, ..cli.clone() };
            &with_world
        }
        _ => cli,
    };
    let extra = cli.obj.as_deref().map(Mesh::load_obj).transpose()?;
    let scene = cli.world.build(extra);
    let settings = RenderSettings {
        shadows: cli.shadows,
        antialias: cli.antialias,
        threads: cli.threads.unwrap_or_else(|| RenderSettings::default().threads),
        view: cli.view,
        boxes: cli.boxes,
    };
    let camera = start_camera(cli, &scene, settings.threads)?;
    if let (Backend::Gpu { software }, Command::Shot { .. } | Command::Bench) = (cli.backend(), &cli.command) {
        return Ok(run_gpu(cli, &scene, settings, camera, software)?);
    }
    let mut renderer = Renderer::with_settings(cli.width, cli.height, settings);
    match &cli.command {
        Command::Window => window::run(&scene, renderer, camera, cli)?,
        Command::Play { script: path } => {
            let script = script.expect("read above");
            play::run(&scene, cli, path, script, camera, renderer.settings)?
        }
        Command::Shot { path } => headless::shot(&scene, &mut renderer, &camera, cli.time, path)?,
        Command::Bench => headless::bench(&scene, cli.world, &mut renderer, cli.frames),
        Command::Inspect => headless::inspect(&scene, &mut renderer, &camera, cli.time, cli.pixel),
        Command::Doctor => headless::doctor(&scene, &camera, cli.time),
        Command::Help | Command::Diff { .. } => unreachable!("handled above"),
    }
    Ok(())
}

/// `shot --gpu` and `bench --gpu`.
#[cfg(windows)]
fn run_gpu(cli: &Cli, scene: &Scene, settings: RenderSettings, camera: Camera, software: bool) -> Result<(), String> {
    let options = lumel::gpu::GpuOptions { software, debug: std::env::var_os("LUMEL_GPU_DEBUG").is_some() };
    let mut gpu = lumel::gpu::GpuRenderer::headless(cli.width, cli.height, settings, options)?;
    match &cli.command {
        Command::Shot { path } => headless::shot_gpu(scene, &mut gpu, &camera, cli.time, path),
        _ => headless::bench_gpu(scene, cli.world, &mut gpu, cli.frames),
    }
}

#[cfg(not(windows))]
fn run_gpu(_: &Cli, _: &Scene, _: RenderSettings, _: Camera, _: bool) -> Result<(), String> {
    Err("drawing on the graphics card needs Windows for now; leave out --gpu".into())
}

/// The camera from `--camera`/`--look`, or one pointed at the `--frame` object.
fn start_camera(cli: &Cli, scene: &Scene, threads: usize) -> Result<Camera, Failure> {
    let default = cli.world.default_camera();
    let Some(name) = &cli.frame else {
        return Ok(match (cli.camera, cli.look) {
            (None, None) => default,
            (position, look) => {
                Camera::new(position.unwrap_or(default.position)).looking_at(look.unwrap_or(cli.world.look_at()))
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
