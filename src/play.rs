//! The `play` command: runs an input script through the same steps as the
//! window, checks the camera path with the motion check, prints one JSON
//! line, and can write a trace (one JSON line per frame) and a filmstrip.

use crate::cli::Cli;
use crate::headless::xyz;
use crate::json::{self, JsonLine};
use lumel::camera::Camera;
use lumel::canvas::{Canvas, LABEL_PLATE};
use lumel::control::motion::{self, Flag, Sample};
use lumel::control::script::Script;
use lumel::control::{Input, Key, Player, Toggle, STEPS_PER_SECOND};
use lumel::png;
use lumel::render::{RenderSettings, Renderer};
use lumel::scene::Scene;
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

/// Runs `script` (read from `script_path`) from `camera` with `settings`, as
/// `lumel play` does. `scene` is the world the script names.
pub fn run(
    scene: &Scene,
    cli: &Cli,
    script_path: &str,
    script: Script,
    camera: Camera,
    settings: RenderSettings,
) -> Result<(), String> {
    let mut player = Player::new(script.camera.unwrap_or(camera), script.time.unwrap_or(cli.time), script.paused);
    let mut settings = settings;
    script.settings.apply(&mut settings);
    let mut frames = vec![(Sample { camera: player.camera, time: player.time() }, settings)];
    for input in &script.steps {
        player.advance(input, &mut settings);
        frames.push((Sample { camera: player.camera, time: player.time() }, settings));
    }
    let samples: Vec<Sample> = frames.iter().map(|f| f.0).collect();
    let flags = motion::check(scene, &samples);
    if let Some(path) = &cli.trace {
        write_trace(path, &samples, &script.steps)?;
    }
    if let Some(path) = &cli.film {
        film(scene, &frames, &flags, (cli.width, cli.height), path)?;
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
        .raw("flags", &json::array(flags.iter().map(|f| flag_json(scene, f))));
    println!("{}", line.finish());
    Ok(())
}

fn flag_json(scene: &Scene, f: &Flag) -> String {
    let line = JsonLine::start().int("frame", f.frame).int("last_frame", f.last).str("kind", f.kind);
    let line = match f.object {
        Some(i) => line.int("object", i).str("name", &scene.label(i)),
        None => line.null("object").null("name"),
    };
    line.str("detail", &f.detail).finish()
}

/// One JSON line per frame: the camera, and what was held and pressed to get there.
fn write_trace(path: &str, samples: &[Sample], steps: &[Input]) -> Result<(), String> {
    let error = |e: std::io::Error| format!("can't write {path}: {e}");
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).map_err(error)?);
    for (frame, s) in samples.iter().enumerate() {
        let input = frame.checked_sub(1).map(|i| steps[i]).unwrap_or_default();
        let keys: Vec<&str> = input.held_keys().map(Key::name).collect();
        let pressed: Vec<&str> = input.pressed_toggles().map(Toggle::key_name).collect();
        let line = JsonLine::start()
            .int("frame", frame)
            .num("time", s.time as f64)
            .nums("camera", &xyz(s.camera.position))
            .nums("looking", &xyz(s.camera.forward()))
            .num("yaw", s.camera.yaw.to_degrees() as f64)
            .num("pitch", s.camera.pitch.to_degrees() as f64)
            .strs("keys", &keys)
            .strs("pressed", &pressed)
            .finish();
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

/// Saves the filmstrip: the chosen frames, each a quarter of `size`, labelled
/// with its frame number, with a red border when a flag happened since the frame before.
fn film(
    scene: &Scene,
    frames: &[(Sample, RenderSettings)],
    flags: &[Flag],
    size: (usize, usize),
    path: &str,
) -> Result<(), String> {
    let (cell_w, cell_h) = (size.0 / 4, size.1 / 4);
    let picks = film_frames(frames.len());
    let (columns, rows) = (picks.len().min(FILM_COLUMNS), picks.len().div_ceil(FILM_COLUMNS));
    let (width, height) = (columns * (cell_w + FILM_GAP) + FILM_GAP, rows * (cell_h + FILM_GAP) + FILM_GAP);
    let mut pixels = vec![LABEL_PLATE; width * height];
    let mut renderer = Renderer::with_settings(cell_w, cell_h, frames[0].1);
    let scale = (cell_w / 160).max(1);
    for (k, &frame) in picks.iter().enumerate() {
        let (sample, settings) = frames[frame];
        renderer.settings = settings;
        renderer.render(scene, &sample.camera, sample.time);
        let (x, y) =
            (FILM_GAP + (k % FILM_COLUMNS) * (cell_w + FILM_GAP), FILM_GAP + (k / FILM_COLUMNS) * (cell_h + FILM_GAP));
        let mut canvas = Canvas::new(&mut pixels, width, height);
        canvas.paste(renderer.pixels(), cell_w, x, y);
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
}
