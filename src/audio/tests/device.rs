//! The device side: whatever chunk sizes the device asks for, and whatever
//! order a step's events arrive in, the pump hands out exactly the offline
//! render, with silence only where it waited for the game, and skips when
//! far behind. The queue drops the least important starts first when full.

use super::*;
use crate::math::Vec3;
use std::sync::Arc;

fn scene() -> (Bank, Vec<Timed>) {
    let mut bank = Bank { sounds: vec![tone(330.0, 20_000, 0.5), tone(1500.0, 3000, 0.2)], cues: vec![] };
    let d = Distance { reference: 1.0, max: 20.0, rolloff: 1.0 };
    bank.cues.push(Cue { sounds: vec![SoundId(0), SoundId(1)], pitch: (0.9, 1.1), ..Cue::plain(SoundId(0)) });
    bank.cues.push(Cue { distance: Some(d), looping: true, ..Cue::plain(SoundId(1)) });
    let mut events = Vec::new();
    for step in 0..60u64 {
        // Within a step, offsets arrive out of order; ties keep their order.
        for offset in [700, 5, 5, 300] {
            if (step + offset as u64) % 4 == 0 {
                let mut p = Play::new(VoiceId(step as u32 % 3), Source::Cue(CueId(step as u32 % 2)));
                p.position = Some(Vec3::new(step as f32 * 0.5 - 15.0, 0.0, -2.0));
                events.push(Timed::at_step(step, offset, Event::Play(p)));
            }
        }
        if step % 9 == 4 {
            events.push(Timed::at_step(step, 400, Event::Stop(VoiceId(1))));
        }
    }
    (bank, events)
}

/// Runs the pump with the game's committed time `committed(fill, frames
/// taken)`, in the given chunk sizes; returns the frames that weren't gaps.
fn pumped(committed: impl Fn(usize, u64) -> u64, chunks: &[usize], frames: usize) -> (Vec<f32>, Pump) {
    let (bank, events) = scene();
    let mut pump = Pump::new(Arc::new(bank), MixerSettings::default());
    for e in &events {
        assert!(pump.accept(*e));
    }
    let mut kept = Vec::new();
    let mut taken = 0u64;
    let mut buffer = vec![0.0; 4096];
    for i in 0.. {
        if kept.len() >= frames * 2 {
            break;
        }
        let n = chunks[i % chunks.len()];
        let gaps = pump.gaps;
        pump.fill(&mut buffer[..n * 2], committed(i, taken));
        let gap = (pump.gaps - gaps) as usize;
        kept.extend_from_slice(&buffer[..(n - gap) * 2]);
        taken += n as u64;
    }
    kept.truncate(frames * 2);
    (kept, pump)
}

#[test]
fn the_device_plays_exactly_the_offline_render() {
    let (bank, events) = scene();
    let reference = render(&bank, &MixerSettings::default(), &events, 48_000);
    // The game a little more than the largest chunk ahead: never a gap or skip.
    let (out, pump) = pumped(|_, taken| taken + 3000, &[1, 441, 480, 1000, 7, 2048], 48_000);
    assert_eq!(hash(&out), hash(&reference));
    assert_eq!((pump.gaps, pump.skipped), (0, 0));
    // Two steps per game frame (30 fps) with 2048-frame fills: gaps maybe, never a skip.
    let (out, pump) = pumped(|_, taken| (taken + 3000) / 1600 * 1600, &[2048], 48_000);
    assert_eq!(hash(&out), hash(&reference));
    assert_eq!(pump.skipped, 0);
    // A game that is sometimes late: gaps of silence, then the same stream continues.
    let (out, pump) = pumped(|i, taken| if i % 5 == 0 { taken } else { taken + 900 }, &[480, 333], 48_000);
    assert!(pump.gaps > 0);
    assert_eq!(hash(&out), hash(&reference));
}

#[test]
fn a_device_far_behind_skips_down_to_a_fill_and_two_steps() {
    let (bank, events) = scene();
    let reference = render(&bank, &MixerSettings::default(), &events, 48_000);
    let mut pump = Pump::new(Arc::new(bank), MixerSettings::default());
    events.iter().for_each(|e| assert!(pump.accept(*e)));
    let mut out = vec![0.0; 480 * 2];
    // The game stays 20 blocks ahead: after half a second the surplus goes at once.
    for _ in 0..60 {
        let committed = pump.playing_at() + 20 * BLOCK as u64;
        let gaps = pump.gaps;
        pump.fill(&mut out, committed);
        assert_eq!(pump.gaps, gaps);
        let at = pump.playing_at() as usize;
        assert_eq!(out, reference[(at - 480) * 2..at * 2]);
    }
    assert_eq!(pump.skipped, 20 * BLOCK as u64 - (480 + 2 * STEP));
}

#[test]
fn a_full_queue_drops_the_least_important_starts() {
    let mut bank = Bank { sounds: vec![level(0.1, 10)], cues: vec![] };
    for priority in [10, 200, 10] {
        bank.cues.push(Cue { priority, ..Cue::plain(SoundId(0)) });
    }
    let (mut tx, mut rx) = Queue::channel(5);
    let play = |cue| Event::Play(Play::new(VoiceId(cue), Source::Cue(CueId(cue))));
    let sent = [play(0), Event::Stop(VoiceId(3)), play(1), play(2), play(1), Event::StopAll, play(0)];
    for (i, e) in sent.iter().enumerate() {
        tx.send(Timed { time: i as u64, event: *e });
    }
    // 7 events, room for 5: the two newest priority-10 starts go (times 6 and 3).
    assert_eq!(tx.commit(&bank, 800), 2);
    assert_eq!((tx.queue().dropped(), rx.queue().committed()), (2, 800));
    let got: Vec<u64> = std::iter::from_fn(|| rx.pop()).map(|e| e.time).collect();
    assert_eq!(got, [0, 1, 2, 4, 5]);
    // Read out, the room is back.
    tx.send(Timed { time: 9, event: play(0) });
    assert_eq!(tx.commit(&bank, 1600), 0);
    assert_eq!(rx.pop().map(|e| e.time), Some(9));
    assert_eq!(rx.pop(), None);
}
