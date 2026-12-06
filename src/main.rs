//! The rust3d app: a window to fly around the demo world, plus headless
//! commands (`headless.rs`) that print exactly one JSON line on stdout, so
//! scripts and other tools can read the result. Exit codes: 0 = ok,
//! 1 = runtime error (e.g. unreadable file), 2 = bad arguments.

mod cli;
mod headless;
mod json;
mod window;

use cli::{Cli, Command};
use rust3d::camera::Camera;
use rust3d::demo;
use rust3d::mesh::Mesh;
use rust3d::render::{RenderSettings, Renderer};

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
        Command::Shot { path } => headless::shot(&scene, &mut renderer, &camera, cli.time, path),
        Command::Bench => {
            headless::bench(&scene, &mut renderer, cli.frames);
            Ok(())
        }
        Command::Inspect => {
            headless::inspect(&scene, &mut renderer, &camera, cli.time, cli.pixel);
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
