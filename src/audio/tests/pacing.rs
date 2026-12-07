//! The device and the game running side by side for a minute, on one clock:
//! the device wakes every CHUNK frames and takes CHUNK frames, the game
//! runs at some frame rate and commits every whole step it reached, both
//! with a little jitter. Steady play must never skip, a 150 ms stall must
//! be caught up within a second, and whatever plays is the offline render.

use super::*;
use crate::audio::pump::{MAX_LEAD_STEPS, WINDOW};
use std::sync::Arc;

const SECONDS: u64 = 60;

/// One run, the device starting at game frame `start` (the game already
/// there, every event from then on); returns (frames skipped, the worst half second's smallest lead
/// from 1 s after the stall on, the largest lead in the first half). Leads
/// are the game's committed time minus the frame the device plays next,
/// before each fill.
fn run(
    start: u64,
    chunk: usize,
    fps: f64,
    stall: Option<std::ops::Range<f64>>,
    reference: &[f32],
    bank: &Arc<Bank>,
    events: &[Timed],
) -> (u64, u64, u64) {
    let mut pump = Pump::starting_at(bank.clone(), MixerSettings::default(), start);
    events.iter().filter(|e| e.time >= start).for_each(|e| assert!(pump.accept(*e)));
    let mut random = Random(0x5eed ^ chunk as u64 ^ fps.to_bits());
    let jitter = |r: &mut Random| r.next(193) as f64 - 96.0; // +-2 ms in frames
    let end = (SECONDS * RATE as u64) as f64;
    let mut wake = (start as usize + chunk) as f64;
    let mut committed = start;
    let mut buffer = vec![0.0; chunk * 2];
    let (mut worst_after, mut worst_steady) = (0, 0);
    let mut game_frames = (start as f64 * fps / RATE as f64) as u64;
    let mut wakes = start / chunk as u64;
    let mut lowest = u64::MAX;
    while wake < end {
        let game_at = game_frames as f64 * RATE as f64 / fps + jitter(&mut random).abs();
        if game_at <= wake {
            if !stall.as_ref().is_some_and(|s| s.contains(&game_at)) {
                committed = committed.max((game_at as u64 / STEP) * STEP);
            }
            game_frames += 1;
            continue;
        }
        let lead = committed.saturating_sub(pump.playing_at());
        if wake < end / 2.0 {
            worst_steady = worst_steady.max(lead);
        }
        // How late the sound is: the smallest lead in each half second (the
        // largest only shows when the game's commits land, not lateness).
        lowest = lowest.min(lead);
        if (wakes * chunk as u64) % WINDOW < chunk as u64 {
            if stall.as_ref().is_some_and(|s| wake > s.end + RATE as f64) {
                worst_after = worst_after.max(lowest);
            }
            lowest = u64::MAX;
        }
        let gaps = pump.gaps;
        pump.fill(&mut buffer, committed);
        let played = chunk - (pump.gaps - gaps) as usize;
        let at = pump.playing_at() as usize;
        assert_eq!(buffer[..played * 2], reference[(at - played) * 2..at * 2], "{chunk} at {fps} fps, frame {at}");
        wakes += 1;
        wake = (wakes + 1) as f64 * chunk as f64 + jitter(&mut random);
    }
    (pump.skipped, worst_after, worst_steady)
}

#[test]
fn steady_play_never_skips_and_a_stall_is_caught_up() {
    let bank = Arc::new(Bank { sounds: vec![tone(500.0, 30_000, 0.3)], cues: vec![Cue::plain(SoundId(0))] });
    let events: Vec<Timed> = (0..SECONDS * 2)
        .map(|i| Timed { time: i * 24_000, event: Event::Play(Play::new(VoiceId(0), Source::Cue(CueId(0)))) })
        .collect();
    let reference = render(&bank, &MixerSettings::default(), &events, (SECONDS * RATE as u64) as usize + 8192);
    for chunk in [480, 960, 1024] {
        for fps in [30.0, 59.94, 60.0, 144.0] {
            let (skipped, _, steady) = run(0, chunk, fps, None, &reference, &bank, &events);
            assert_eq!(skipped, 0, "{chunk}-frame wakes at {fps} fps skipped (lead up to {steady})");
            // The game stops for 150 ms at 30 s, then runs the missed steps at once.
            let stall = 30.0 * RATE as f64..30.15 * RATE as f64;
            let (skipped, after, _) = run(0, chunk, fps, Some(stall), &reference, &bank, &events);
            let bound = 2 * chunk as u64 + MAX_LEAD_STEPS * STEP;
            println!("{chunk} at {fps}: steady lead up to {steady}; stall: skipped {skipped}, then {after} behind");
            assert!(
                skipped > 0 && after <= bound,
                "{chunk} at {fps} fps: skipped {skipped}, {after} behind (bound {bound})"
            );
        }
    }
}

#[test]
fn a_device_started_late_plays_from_the_game_frame_on_time() {
    let bank = Arc::new(Bank { sounds: vec![tone(500.0, 30_000, 0.3)], cues: vec![Cue::plain(SoundId(0))] });
    let events: Vec<Timed> = (0..SECONDS * 2)
        .map(|i| Timed { time: i * 24_000 + 4_000, event: Event::Play(Play::new(VoiceId(0), Source::Cue(CueId(0)))) })
        .collect();
    // The game is 12.5 s in when its first cue makes the window start the device.
    let start = 600_000;
    let later: Vec<Timed> = events.iter().filter(|e| e.time >= start).copied().collect();
    let reference = render(&bank, &MixerSettings::default(), &later, (SECONDS * RATE as u64) as usize + 8192);
    for chunk in [480, 960, 1024] {
        for fps in [30.0, 60.0, 144.0] {
            // Every fill matches the render at its game frames (checked in run), with nothing skipped.
            let (skipped, _, steady) = run(start, chunk, fps, None, &reference, &bank, &events);
            assert_eq!(skipped, 0, "{chunk} at {fps} fps (lead up to {steady})");
        }
    }
    // A device starting at frame 0 instead is 12.5 s behind: it plays old silence and must skip to catch up.
    let mut old = Pump::new(bank.clone(), MixerSettings::default());
    let mut out = vec![0.0; 960 * 2];
    old.fill(&mut out, start + 1600);
    assert!(old.playing_at() < start / 100, "the first sound would come late");
}
