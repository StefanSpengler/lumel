//! Auto exposure's meter and how it adapts. A 128-bin histogram of the scene
//! light's luminance, binned by the bits of its float32 (exponent and the top
//! two mantissa bits: four bins a stop, from 2^-18 to 2^14), so a value's bin
//! is whole-number maths and the counts don't depend on thread order. The
//! light arrives pre-exposed (`Film::pre_stops` whole stops up); the bins
//! count it moved to [`window_stops`] stops up instead (whole stops, so the
//! same bits as the light moved there exactly), a window the auto range and
//! target pick alone: 0 unless the bins' 32 stops at 0 miss part of the
//! range, so sunlight in real units meters as well as a dim room. The
//! window's stops are added back to the ev. The
//! darkest [`LOW_CUT`] and brightest [`HIGH_CUT`] permille of the pixels are
//! left out; the rest's average log2 luminance is metered, and the ev that
//! brings it to `metertarget` (clamped to min..max) is the target. Each world
//! step (1/60 s) since the view's last frame moves ev towards it by
//! `1 - e^(-speed/60)` of the gap (the up or the down speed). Steps are whole
//! world steps ([`step_of`]: the last one begun by the frame's time), so a
//! window drawing at any rate between steps adapts at the same speed. The
//! first frame (so every `shot`), auto exposure just turned on, time going
//! backwards or more than 10 seconds since the last frame snap straight to
//! the target.
//!
//! The state belongs to a pane's place in the frame's list (the live
//! camera's view keeps its exposure through a camera switch); a list that
//! gets shorter drops the places past its end, and only the first
//! [`METERED_PANES`] panes have auto exposure at all, on both renderers.
//! The meter reads the frame it exposes, so a run that draws fewer frames
//! meters fewer times; the same frames give the same pixels. The card runs
//! the same numbers in `cs_meter` and `cs_adapt`, with the step factors
//! worked out here ([`step_factor`]).

use super::film::Film;
use super::half;
use super::parallel::{self, rows_per_band};

/// 32 stops: the widest auto range (-16 to 16) fits in them.
pub const BINS: usize = 128;
/// The darkest bin's lowest log2 luminance (anything darker counts there).
pub const LOG_MIN: i32 = -18;
/// Bins per stop.
pub const PER_STOP: i32 = 4;
/// Permille of the pixels, darkest first, left out of the meter, and where the brightest left out begin.
pub const LOW_CUT: u64 = 500;
pub const HIGH_CUT: u64 = 950;
/// World steps a second: how often auto exposure adapts.
pub const STEPS_PER_SECOND: f32 = 60.0;
/// More steps than this since the last frame (10 s) snap instead.
pub const MAX_STEPS: u32 = 600;
/// Panes with auto exposure of their own; later ones draw without it.
pub const METERED_PANES: usize = 16;
/// The weights of luminance (Rec. 709).
pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// The histogram bin of luminance `lum` (see the module doc).
pub fn bin(lum: f32) -> usize {
    bin_moved(lum, 0)
}

/// The bin of `lum * 2^stops`: whole stops move only a float's exponent, so
/// that is [`PER_STOP`] bins a stop (`lum` from halves is a normal float).
fn bin_moved(lum: f32, stops: i32) -> usize {
    if lum.is_nan() || lum <= 0.0 {
        return 0; // black, below 0 and NaN: the darkest bin
    }
    let floor = ((127 + LOG_MIN) * PER_STOP) as i64;
    let b = (lum.to_bits() >> 21) as i64 - floor + (stops * PER_STOP) as i64;
    b.clamp(0, BINS as i64 - 1) as usize
}

/// Stops the meter's window moves the light up: from 0 the least that
/// puts the bins' 32 stops over the whole auto range (the ev that brings
/// light at the bins' bottom, 2^`LOG_MIN`, to `target` is the window's
/// highest), or centred on a range wider than that. From the film alone.
pub fn window_stops(film: &Film) -> i32 {
    let a = &film.auto;
    let t = a.target.log2();
    // Bins over ev from t - top + k to t - LOG_MIN + k: need k >= max - t + LOG_MIN and k <= min - t + top.
    let top = (LOG_MIN + BINS as i32 / PER_STOP) as f32;
    let low = (a.max - t + LOG_MIN as f32).ceil();
    let high = (a.min - t + top).floor();
    let k = if low <= high { 0f32.clamp(low, high) } else { ((low + high) * 0.5).round() };
    // `as` turns NaN into 0; the clamp keeps it far from overflowing.
    k.clamp(-64.0, 64.0) as i32
}

/// The luminance of one pixel of halves.
fn luminance(p: u64) -> f32 {
    let [r, g, b] = half::unpack(p);
    r * LUMA[0] + g * LUMA[1] + b * LUMA[2]
}

/// The histogram of `hdr`'s luminance (`width` pixels a row) moved `stops`
/// up. Counts are whole numbers added up per band, so the result is the
/// same for any thread count.
pub fn histogram(hdr: &[u64], width: usize, stops: i32, threads: usize) -> [u32; BINS] {
    let height = hdr.len() / width.max(1);
    let rows = rows_per_band(height.max(1), threads);
    let bands: Vec<&[u64]> = hdr.chunks(width * rows).collect();
    let counts = parallel::run_each(bands, threads, |band| {
        let mut h = [0u32; BINS];
        for &p in band {
            h[bin_moved(luminance(p), stops)] += 1;
        }
        h
    });
    let mut out = [0u32; BINS];
    for h in counts {
        for (o, c) in out.iter_mut().zip(h) {
            *o += c;
        }
    }
    out
}

/// The ev that brings the metered light, binned `stops` up, to
/// 2^`log_target`, clamped to `min..max` (0 when nothing was counted). The
/// card's `cs_adapt` runs the same steps.
pub fn target_ev(hist: &[u32; BINS], log_target: f32, stops: i32, (min, max): (f32, f32)) -> f32 {
    let total: u64 = hist.iter().map(|&c| c as u64).sum();
    let (lo, hi) = (total * LOW_CUT / 1000, total * HIGH_CUT / 1000);
    let (mut start, mut sum, mut used) = (0u64, 0u64, 0u64);
    for (i, &c) in hist.iter().enumerate() {
        let end = start + c as u64;
        let n = end.min(hi).saturating_sub(start.max(lo));
        // Bin centres in eighths of a stop above LOG_MIN: 2i + 1.
        sum += n * (2 * i as u64 + 1);
        used += n;
        start = end;
    }
    if used == 0 {
        return 0.0f32.clamp(min, max);
    }
    let eighths = (sum / used) as f32 + (sum % used) as f32 / used as f32;
    let metered = LOG_MIN as f32 + eighths / (2 * PER_STOP) as f32;
    ((log_target - metered) + stops as f32).clamp(min, max)
}

/// The share of the gap ev closes in one step at `speed` stops a second.
pub fn step_factor(speed: f32) -> f32 {
    1.0 - (-speed / STEPS_PER_SECOND).exp()
}

/// `ev` after `steps` world steps towards `target`, closing `up` or `down` of the gap each.
pub fn adapt(mut ev: f32, target: f32, steps: u32, up: f32, down: f32) -> f32 {
    for _ in 0..steps {
        let k = if target > ev { up } else { down };
        ev += (target - ev) * k;
    }
    ev
}

/// One view's auto exposure between frames: its ev and the world step of its last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    pub ev: f32,
    pub step: i64,
}

/// The world steps from a view's last frame to one at `time`, or `None` to
/// snap (no last frame, time went back, or more than [`MAX_STEPS`]).
pub fn steps_since(last: Option<Meter>, time: f32) -> Option<u32> {
    let steps = step_of(time) - last?.step;
    (0..=MAX_STEPS as i64).contains(&steps).then_some(steps as u32)
}

/// The world step a frame at `time` seconds is in: the last one begun
/// (a hair of slack, so `n / 60` in float32 is step `n`).
pub fn step_of(time: f32) -> i64 {
    (time as f64 * STEPS_PER_SECOND as f64 + 1e-3).floor() as i64
}

/// `film` as the frame's pane number `pane` draws with it: past the first
/// [`METERED_PANES`], without auto exposure (both renderers).
pub fn film_of(film: &Film, pane: usize) -> Film {
    let mut film = *film;
    film.auto.on &= pane < METERED_PANES;
    film
}

/// The auto exposure of one view for a frame at `time` drawn into `hdr`
/// (`width` pixels a row): what to keep for the next frame, its `ev` the
/// one to draw with (`None` when auto exposure is off).
pub fn meter(film: &Film, last: Option<Meter>, time: f32, hdr: &[u64], width: usize, threads: usize) -> Option<Meter> {
    if !film.auto.on {
        return None;
    }
    let a = &film.auto;
    let window = window_stops(film);
    let hist = histogram(hdr, width, window - film.pre_stops(), threads);
    let target = target_ev(&hist, a.target.log2(), window, (a.min, a.max));
    let ev = match (steps_since(last, time), last) {
        (Some(steps), Some(last)) => adapt(last.ev, target, steps, step_factor(a.up), step_factor(a.down)),
        _ => target,
    };
    Some(Meter { ev: ev.clamp(a.min, a.max), step: step_of(time) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::render::film::Auto;
    use crate::render::lanes::Vec3x4;

    fn pixel(v: f32) -> u64 {
        half::pack4(Vec3x4::splat(Vec3::splat(v)))[0]
    }

    #[test]
    fn a_second_is_sixty_steps_at_any_frame_rate() {
        // The window draws at its own rate, between world steps.
        for fps in [30, 50, 60, 100, 120, 144, 240] {
            let film = Film { auto: Auto { on: true, ..Auto::default() }, ..Film::default() };
            let hdr = vec![pixel(0.72); 16];
            let mut last = meter(&film, None, 0.0, &hdr, 4, 1);
            let mut steps = 0;
            for frame in 1..=fps {
                let time = frame as f32 / fps as f32;
                steps += steps_since(last, time).expect("a frame later");
                last = meter(&film, last, time, &hdr, 4, 1);
            }
            assert_eq!(steps, 60, "{fps} frames a second");
        }
    }

    #[test]
    fn only_the_first_panes_have_auto_exposure() {
        let film = Film { exposure: 1.0, auto: Auto { on: true, ..Auto::default() }, ..Film::default() };
        assert_eq!(film_of(&film, METERED_PANES - 1), film);
        assert_eq!(film_of(&film, METERED_PANES), Film { auto: Auto { on: false, ..film.auto }, ..film });
    }

    #[test]
    fn bins_are_quarter_stops() {
        assert_eq!(bin(0.0), 0);
        assert_eq!(bin(-1.0), 0);
        assert_eq!(bin(f32::NAN), 0);
        assert_eq!(bin(2f32.powi(LOG_MIN - 2)), 0, "darker than the range: the first bin");
        assert_eq!(bin(2f32.powi(LOG_MIN)), 0);
        let one = (-LOG_MIN * PER_STOP) as usize;
        assert_eq!(bin(1.0), one);
        assert_eq!(bin(1.2), one);
        assert_eq!(bin(1.19), one);
        assert_eq!(bin(1.25), one + 1, "1.25 starts the second quarter of the stop above 1");
        assert_eq!(bin(1e9), BINS - 1);
        assert_eq!((BINS as i32 / PER_STOP, LOG_MIN), (32, -18), "32 stops: any auto range fits");
    }

    #[test]
    fn the_meter_brings_the_middle_of_the_picture_to_the_target() {
        // All pixels at luminance 0.72: two stops above 0.18, so about ev -2.
        let mut hist = [0u32; BINS];
        hist[bin(0.72)] = 1000;
        let range = (-6.0, 6.0);
        let ev = target_ev(&hist, 0.18f32.log2(), 0, range);
        assert!((ev + 2.0).abs() < 0.2, "{ev}");
        assert_eq!(target_ev(&hist, 0.18f32.log2(), 0, (-1.0, 6.0)), -1.0, "kept within min and max");
        assert_eq!(target_ev(&[0; BINS], 0.18f32.log2(), 0, range), 0.0, "an empty picture");
        // The brightest 5% (a sun) and the darkest half don't move it.
        let mut with_sun = hist;
        with_sun[BINS - 1] = 40;
        with_sun[0] = 900;
        let ev2 = target_ev(&with_sun, 0.18f32.log2(), 0, range);
        assert_eq!(ev2, ev);
    }

    #[test]
    fn the_histogram_is_the_same_for_any_thread_count() {
        let hdr: Vec<u64> = (0..97 * 31).map(|i| pixel((i % 211) as f32 * 0.01)).collect();
        let one = histogram(&hdr, 97, 0, 1);
        assert_eq!(one.iter().sum::<u32>(), 97 * 31);
        for threads in [2, 5, 16] {
            assert_eq!(histogram(&hdr, 97, 0, threads), one);
        }
        // Moved a whole stop: the same counts four bins over (black stays in the first).
        let lit: Vec<u64> = (0..97 * 31).map(|i| pixel((i % 211 + 1) as f32 * 0.01)).collect();
        let (one, up) = (histogram(&lit, 97, 0, 3), histogram(&lit, 97, 1, 3));
        assert_eq!(up[PER_STOP as usize..], one[..BINS - PER_STOP as usize]);
    }

    #[test]
    fn light_stored_stops_down_meters_stops_down() {
        // A sunlit picture 2^8 times brighter than `plain`, past what halves
        // hold, stored 9 stops down: the ev 8 stops lower than plain's.
        let light = |i: usize| (i % 211) as f32 * 0.01 + (i % 7) as f32 * 3.0;
        let plain: Vec<u64> = (0..64 * 16).map(|i| pixel(light(i))).collect();
        let wide = (-30.0, 30.0);
        let ev = target_ev(&histogram(&plain, 64, 0, 3), 0.18f32.log2(), 0, wide);
        let sunlit = Film { auto: Auto { on: true, min: -16.0, max: -2.0, ..Auto::default() }, ..Film::default() };
        assert_eq!((sunlit.pre_stops(), window_stops(&sunlit)), (-9, 0));
        let stored: Vec<u64> = (0..64 * 16).map(|i| pixel(light(i) * 0.5)).collect();
        let m = meter(&sunlit, None, 0.0, &stored, 64, 3).unwrap();
        assert!((-16.0..-2.0).contains(&(ev - 8.0)), "{ev}");
        assert!((m.ev - (ev - 8.0)).abs() < 1e-5, "{} vs {ev} - 8", m.ev);
    }

    /// The meter before pre-exposure: `light` binned as it is, window at 0.
    fn unexposed_ev(film: &Film, light: &[u64]) -> f32 {
        let a = &film.auto;
        target_ev(&histogram(light, 64, 0, 1), a.target.log2(), 0, (a.min, a.max))
    }

    #[test]
    fn a_range_the_old_window_held_meters_as_before() {
        // Range -16..4 pre-exposes 6 stops down; dim light that wants ev 3.15
        // must still land in its own bin, not the darkest one.
        let film = Film { auto: Auto { on: true, min: -16.0, max: 4.0, ..Auto::default() }, ..Film::default() };
        assert_eq!((film.pre_stops(), window_stops(&film)), (-6, 0));
        let light: Vec<u64> = (0..64 * 4).map(|_| pixel(0.02)).collect();
        let stored: Vec<u64> = (0..64 * 4).map(|_| pixel(0.02 / 64.0)).collect();
        let want = unexposed_ev(&film, &light);
        assert!((want - 3.15).abs() < 0.2, "{want}");
        assert_eq!(meter(&film, None, 0.0, &stored, 64, 2).unwrap().ev, want);
        // Mid gray: window 0 for any range up to 15.5 stops bright.
        for (min, max) in [(-16.0, 15.0), (-6.0, 6.0), (-16.0, 4.0), (8.0, 9.0), (-16.0, -15.0)] {
            let f = Film { auto: Auto { on: true, min, max, ..Auto::default() }, ..Film::default() };
            assert_eq!(window_stops(&f), 0, "{min}..{max}");
        }
        // Past it, the window follows: a bright target moves it down, the darkest range up.
        let auto =
            |min, max, target| Film { auto: Auto { on: true, min, max, target, ..Auto::default() }, ..Film::default() };
        assert_eq!(window_stops(&auto(-16.0, -10.0, 1.0)), -2);
        assert_eq!(window_stops(&auto(2.0, 16.0, 0.18)), 1);
        // Too wide to fit (needs 32.5 stops): centred, the half rounded up.
        assert_eq!(window_stops(&auto(-16.0, 16.0, 0.18)), 1);
        // The light those ranges meter lands inside the bins (not in an end one).
        for film in [auto(-16.0, -10.0, 1.0), auto(2.0, 16.0, 0.18)] {
            for ev in [film.auto.min + 0.5, film.auto.max - 0.5] {
                let lum = film.auto.target * 2f32.powf(-ev) * film.pre_scale();
                let b = bin_moved(lum, window_stops(&film) - film.pre_stops());
                assert!((1..BINS - 1).contains(&b), "ev {ev}: bin {b}");
            }
        }
    }

    #[test]
    fn adapting_moves_part_of_the_way_each_step_and_steps_add_up() {
        let (up, down) = (step_factor(3.0), step_factor(1.0));
        let one_second = adapt(0.0, 4.0, 60, up, down);
        // Exponential: after 1 s at 3 stops a second, 1 - e^-3 of the gap.
        assert!((one_second - 4.0 * (1.0 - (-3.0f32).exp())).abs() < 1e-3, "{one_second}");
        let in_two = adapt(adapt(0.0, 4.0, 25, up, down), 4.0, 35, up, down);
        assert_eq!(in_two, one_second, "25 steps then 35 are 60 steps");
        assert!(adapt(0.0, -4.0, 60, up, down) > -4.0 * (1.0 - (-1.5f32).exp()), "darkening is slower");
        assert_eq!(adapt(1.5, 3.0, 0, up, down), 1.5, "no step, no change");
    }

    #[test]
    fn the_first_frame_and_jumps_snap() {
        assert_eq!(steps_since(None, 3.0), None);
        let last = Some(Meter { ev: 1.0, step: 120 });
        assert_eq!(steps_since(last, 2.5), Some(30));
        assert_eq!(steps_since(last, 1.0), None, "time went back");
        assert_eq!(steps_since(last, 20.0), None, "too long ago");
        let film = Film { auto: Auto { on: true, ..Auto::default() }, ..Film::default() };
        let hdr = vec![pixel(0.72); 64];
        let first = meter(&film, None, 0.0, &hdr, 8, 2).unwrap();
        let later = meter(&film, Some(Meter { ev: 3.0, step: 0 }), 1.0 / 60.0, &hdr, 8, 2).unwrap();
        assert!((first.ev + 2.0).abs() < 0.2, "snapped to the target: {}", first.ev);
        assert!(later.ev < 3.0 && later.ev > first.ev, "one step down from 3: {}", later.ev);
        assert_eq!(meter(&Film::default(), None, 0.0, &hdr, 8, 2), None, "off: nothing kept");
    }
}
