//! The headless commands. Each prints exactly one JSON line on stdout; the
//! key order of every line is pinned by `tests/cli.rs`.

use crate::json::{self, JsonLine};
use rust3d::camera::Camera;
use rust3d::compare;
use rust3d::demo;
use rust3d::doctor::{self, Warning};
use rust3d::math::Vec3;
use rust3d::png;
use rust3d::render::{Inspection, ObjectReport, PassTimes, Renderer};
use rust3d::scene::Scene;
use std::time::Instant;

pub fn shot(scene: &Scene, renderer: &mut Renderer, camera: &Camera, time: f32, path: &str) -> Result<(), String> {
    let start = Instant::now();
    let stats = renderer.render(scene, camera, time);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    png::save(path, renderer.width(), renderer.height(), renderer.pixels())?;
    let line = describe(JsonLine::start().str("command", "shot").str("file", path), renderer);
    let line = viewpoint(line, scene, camera, time)
        .int("triangles", stats.triangles)
        .int("on_screen", stats.on_screen)
        .int("pixels_shaded", stats.pixels_shaded)
        .num("ms", ms);
    println!("{}", pass_times(line, stats.ms).finish());
    Ok(())
}

/// Renders `frames` frames with the demo's orbit camera and prints the average speed.
pub fn bench(scene: &Scene, renderer: &mut Renderer, frames: usize) {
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

/// Prints what the camera sees of every object, and of one pixel if asked.
pub fn inspect(scene: &Scene, renderer: &mut Renderer, camera: &Camera, time: f32, pixel: Option<(usize, usize)>) {
    let report = renderer.inspect(scene, camera, time);
    let line = describe(JsonLine::start().str("command", "inspect"), renderer);
    let mut line =
        viewpoint(line, scene, camera, time).raw("objects", &json::array(report.objects.iter().map(object_json)));
    if let Some((x, y)) = pixel {
        line = line.raw("pixel", &pixel_json(&report, scene, x, y));
    }
    println!("{}", line.finish());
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

/// Prints every doctor warning for the scene and camera.
pub fn doctor(scene: &Scene, camera: &Camera, time: f32) {
    let warnings = doctor::check(scene, Some(camera), time);
    let line = JsonLine::start()
        .str("command", "doctor")
        .num("time", time as f64)
        .nums("camera", &xyz(camera.position))
        .int("objects", scene.objects.len())
        .int("problems", warnings.len())
        .raw("warnings", &json::array(warnings.iter().map(|w| warning_json(scene, w))));
    println!("{}", line.finish());
}

/// Adds where the camera is and looks, and how many doctor warnings the
/// scene has; each warning also goes to stderr so a person sees it.
fn viewpoint(line: JsonLine, scene: &Scene, camera: &Camera, time: f32) -> JsonLine {
    let warnings = doctor::check(scene, Some(camera), time);
    for w in &warnings {
        eprintln!("warning: {} (fix: {}; run `rust3d doctor` for all of them as JSON)", w.problem, w.fix);
    }
    line.num("time", time as f64)
        .nums("camera", &xyz(camera.position))
        .nums("looking", &xyz(camera.forward()))
        .int("warnings", warnings.len())
}

fn warning_json(scene: &Scene, w: &Warning) -> String {
    let line = JsonLine::start().str("kind", w.kind);
    let line = match w.object {
        Some(i) => line.int("object", i).str("name", &scene.label(i)),
        None => line.null("object").null("name"),
    };
    line.str("problem", &w.problem).str("fix", &w.fix).finish()
}

fn object_json(o: &ObjectReport) -> String {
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
    match o.bounds {
        Some(b) => line.nums("center", &xyz(b.center())).nums("size", &xyz(b.size())),
        None => line.null("center").null("size"),
    }
    .finish()
}

fn pixel_json(report: &Inspection, scene: &Scene, x: usize, y: usize) -> String {
    let line = JsonLine::start().int("x", x).int("y", y);
    match report.at(x, y) {
        Some(p) => line
            .int("object", p.object)
            .str("name", &scene.label(p.object))
            .num("distance", p.distance as f64)
            .nums("point", &xyz(p.point))
            .bool("sunlit", p.sunlit),
        None => line.null("object"),
    }
    .finish()
}

pub fn xyz(v: Vec3) -> [f64; 3] {
    [v.x as f64, v.y as f64, v.z as f64]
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
