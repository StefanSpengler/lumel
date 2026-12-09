//! `lumel soak`: runs a world for `--seconds` of wall time (stepping it and
//! drawing it with its UI, as bench does, on the processor or with `--gpu`
//! on the card) while it samples this process's private bytes and handles
//! once a second, then fits a line through the second half of the samples
//! (the first half is warm-up: caches fill, the driver settles). A slope
//! above [`MB_PER_MINUTE`] or [`HANDLES_PER_MINUTE`] is a leak: exit code 1.
//! One JSON line with the start and end numbers and both slopes. Opt-in and
//! slow by design; `tests/leaks.rs` is the quick check verify runs.

use crate::headless::{memory_fields, ui_values, Stepper};
use crate::json::JsonLine;
use crate::ui_run::Session;
use crate::Place;
use lumel::game::Game;
use lumel::render::Pane;
use lumel::scene::Scene;
use lumel::ui::Frame;
use std::time::Instant;

/// Private bytes may grow by this much a minute in the second half (allocator noise).
pub const MB_PER_MINUTE: f64 = 1.0;
/// Handles may grow by this many a minute in the second half.
pub const HANDLES_PER_MINUTE: f64 = 2.0;

/// One sample: seconds since the start, private MB, handles, working set MB.
#[derive(Clone, Copy)]
struct Sample(f64, f64, f64, f64);

fn sample(t: f64) -> Option<Sample> {
    #[cfg(windows)]
    {
        let m = lumel::sys::memory::now()?;
        let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
        Some(Sample(t, mb(m.private_bytes), m.handles as f64, mb(m.working_set)))
    }
    #[cfg(not(windows))]
    {
        let _ = t;
        None
    }
}

/// Least-squares slope of `y` against `x`, per minute.
fn per_minute(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    let (mx, my) = points.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + x / n, b + y / n));
    let (num, den) = points.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + (x - mx) * (y - my), b + (x - mx).powi(2)));
    if den > 0.0 {
        num / den * 60.0
    } else {
        0.0
    }
}

/// Runs the world for `seconds`, drawing each frame with `draw`. True if nothing grew.
pub fn run(
    game: &mut Game,
    (place, name): (&Place, &str),
    session: &Session,
    size: (usize, usize),
    seconds: f32,
    mut draw: impl FnMut(&Scene, &[Pane], f32, &Frame) -> Result<(), String>,
) -> Result<bool, String> {
    let mut stepper = Stepper::new(place);
    let start = Instant::now();
    let mut samples = Vec::new();
    let mut next = 0.0;
    let mut frames = 0;
    loop {
        let t = start.elapsed().as_secs_f64();
        if t >= next {
            samples.extend(sample(t));
            next += 1.0;
        }
        if t >= seconds as f64 {
            break;
        }
        let time = stepper.step(game, place, frames);
        let panes = game.panes(&stepper.player, place.orbit_camera(time), 1.0);
        let frame = session.frame(size, &ui_values(game, session, &panes, size));
        draw(game.scene(), &panes, time, &frame)?;
        frames += 1;
    }
    let late = &samples[samples.len() / 2..];
    let slope = |pick: fn(&Sample) -> f64| per_minute(&late.iter().map(|s| (s.0, pick(s))).collect::<Vec<_>>());
    let (private, handles) = (slope(|s| s.1), slope(|s| s.2));
    let steady = late.len() < 3 || (private <= MB_PER_MINUTE && handles <= HANDLES_PER_MINUTE);
    let (first, last) = (samples.first().copied(), samples.last().copied());
    let num = |line: JsonLine, key: &str, v: Option<f64>| match v {
        Some(v) => line.num(key, v),
        None => line.null(key),
    };
    let line = JsonLine::start()
        .str("command", "soak")
        .str("scene", name)
        .num("seconds", start.elapsed().as_secs_f64())
        .int("frames", frames)
        .int("samples", samples.len());
    let line = num(line, "private_mb_start", first.map(|s| s.1));
    let line = num(line, "private_mb_end", last.map(|s| s.1));
    let line = line.num("private_mb_per_minute", private);
    let line = num(line, "handles_start", first.map(|s| s.2));
    let line = num(line, "handles_end", last.map(|s| s.2));
    let line = line.num("handles_per_minute", handles);
    let line = num(line, "working_set_mb_start", first.map(|s| s.3));
    // Too few samples to judge (under about 6 seconds): null, not a pass.
    let line = match late.len() < 3 {
        true => memory_fields(line).null("steady"),
        false => memory_fields(line).bool("steady", steady),
    };
    println!("{}", line.finish());
    Ok(steady)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_slope_is_per_minute_and_flat_is_zero() {
        let rising: Vec<(f64, f64)> = (0..10).map(|s| (s as f64, 100.0 + s as f64 * 0.5)).collect();
        assert!((super::per_minute(&rising) - 30.0).abs() < 1e-9);
        let flat: Vec<(f64, f64)> = (0..10).map(|s| (s as f64, 7.0)).collect();
        assert_eq!(super::per_minute(&flat), 0.0);
    }
}
