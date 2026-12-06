//! The headless commands. Each prints exactly one JSON line on stdout; the
//! key order of every line is pinned by `tests/cli.rs`.

use crate::json::{self, JsonLine};
use rust3d::camera::Camera;
use rust3d::demo;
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
    let line = describe(JsonLine::start().str("command", "shot").str("file", path), renderer)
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
    let mut line = describe(JsonLine::start().str("command", "inspect"), renderer)
        .num("time", time as f64)
        .nums("camera", &xyz(camera.position))
        .nums("looking", &xyz(camera.forward()))
        .raw("objects", &json::array(report.objects.iter().map(object_json)));
    if let Some((x, y)) = pixel {
        line = line.raw("pixel", &pixel_json(&report, scene, x, y));
    }
    println!("{}", line.finish());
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

fn xyz(v: Vec3) -> [f64; 3] {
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
