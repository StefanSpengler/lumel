//! The rust3d app: a window to fly around the demo world, plus the headless
//! `shot` and `bench` commands. Headless commands print exactly one JSON line
//! on stdout, so scripts and other tools can read the result. Exit codes:
//! 0 = ok, 1 = runtime error (e.g. unreadable file), 2 = bad arguments.

mod cli;
mod json;
mod window;

use cli::{Cli, Command};
use json::JsonLine;
use rust3d::camera::Camera;
use rust3d::demo;
use rust3d::mesh::Mesh;
use rust3d::png;
use rust3d::render::{PassTimes, RenderSettings, Renderer};
use rust3d::scene::Scene;
use std::time::Instant;

fn main() {
    let cli = match cli::parse_os(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("error: {e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    if let Err(e) = run(&cli) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: &Cli) -> Result<(), String> {
    if cli.command == Command::Help {
        println!("{}", cli::USAGE);
        return Ok(());
    }
    let extra = cli.obj.as_deref().map(Mesh::load_obj).transpose()?;
    let scene = demo::build_scene(extra);
    let settings = RenderSettings {
        shadows: cli.shadows,
        antialias: cli.antialias,
        threads: cli.threads.unwrap_or_else(|| RenderSettings::default().threads),
        view: cli.view,
        boxes: cli.boxes,
    };
    let mut renderer = Renderer::with_settings(cli.width, cli.height, settings);
    let camera = start_camera(cli);
    match &cli.command {
        Command::Window => window::run(&scene, &mut renderer, camera),
        Command::Shot { path } => shot(&scene, &mut renderer, &camera, cli.time, path),
        Command::Bench => {
            bench(&scene, &mut renderer, cli.frames);
            Ok(())
        }
        Command::Help => unreachable!("handled above"),
    }
}

fn start_camera(cli: &Cli) -> Camera {
    let default = demo::default_camera();
    match (cli.camera, cli.look) {
        (None, None) => default,
        (position, look) => Camera::new(position.unwrap_or(default.position)).looking_at(look.unwrap_or(demo::LOOK_AT)),
    }
}

fn shot(scene: &Scene, renderer: &mut Renderer, camera: &Camera, time: f32, path: &str) -> Result<(), String> {
    let start = Instant::now();
    let stats = renderer.render(scene, camera, time);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    png::save(path, renderer.width(), renderer.height(), renderer.pixels())?;
    let line = describe(JsonLine::start().str("command", "shot").str("file", path), renderer)
        .int("triangles", stats.triangles)
        .int("on_screen", stats.on_screen)
        .int("pixels_shaded", stats.pixels_shaded)
        .num("ms", ms);
    println!("{}", pass_times(line, stats.ms).finish());
    Ok(())
}

/// Renders `frames` frames with the demo's orbit camera and prints the average speed.
fn bench(scene: &Scene, renderer: &mut Renderer, frames: usize) {
    let start = Instant::now();
    let (mut triangles, mut total) = (0, PassTimes::default());
    for i in 0..frames {
        let time = i as f32 / 60.0;
        let stats = renderer.render(scene, &demo::orbit_camera(time), time);
        triangles = stats.triangles;
        total += stats.ms;
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let line = describe(JsonLine::start().str("command", "bench").int("frames", frames), renderer)
        .int("triangles", triangles)
        .num("ms_per_frame", ms)
        .num("fps", 1000.0 / ms);
    println!("{}", pass_times(line, total.divided(frames as f32)).finish());
}

/// Adds the image size and render settings.
fn describe(line: JsonLine, renderer: &Renderer) -> JsonLine {
    line.int("width", renderer.width())
        .int("height", renderer.height())
        .int("threads", renderer.settings.threads)
        .bool("shadows", renderer.settings.shadows)
        .bool("antialias", renderer.settings.antialias)
        .str("view", renderer.settings.view.name())
        .bool("boxes", renderer.settings.boxes)
}

/// Adds the time of each render step.
fn pass_times(line: JsonLine, ms: PassTimes) -> JsonLine {
    line.num("ms_shadow", ms.shadow as f64)
        .num("ms_geometry", ms.geometry as f64)
        .num("ms_pixels", ms.pixels as f64)
        .num("ms_post", ms.post as f64)
}
