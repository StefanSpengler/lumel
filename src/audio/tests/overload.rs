//! The device side under stress: a waiting list full of far-future events,
//! a game that stalls and then catches up, and a queue with no room left
//! when a stop arrives. Sound must keep flowing, catch up, and stop.

use super::*;
use crate::audio::pump::{MAX_LEAD, PENDING, RESERVE};
use crate::audio::voice::FADE;
use std::sync::Arc;

fn play(time: u64, voice: u32, cue: u32) -> Timed {
    Timed { time, event: Event::Play(Play::new(VoiceId(voice), Source::Cue(CueId(cue)))) }
}

#[test]
fn far_future_events_never_stall_the_present() {
    let bank = Bank { sounds: vec![level(0.25, 48_000)], cues: vec![Cue::plain(SoundId(0))] };
    let (mut tx, mut rx) = Queue::channel(2 * PENDING);
    let mut events: Vec<Timed> = (0..PENDING).map(|i| play(480_000, i as u32 + 10, 0)).collect();
    // Step 0 plans a lot 10 s ahead; step 1 plays something now.
    events.iter().for_each(|e| tx.send(*e));
    tx.commit(&bank, 800);
    events.push(play(800, 1, 0));
    tx.send(events[PENDING]);
    tx.commit(&bank, 1600);
    let mut pump = Pump::new(Arc::new(bank.clone()), MixerSettings::default());
    let committed = pump.take_from(&mut rx);
    let mut out = vec![0.0; 1600 * 2];
    pump.fill(&mut out, committed);
    assert_eq!(pump.gaps, 0);
    assert_eq!(out[800 * 2], 0.25);
    // The furthest-future start made room; the first 1600 frames are the offline render.
    // (Starts beyond what the stops' reserve leaves were dropped as they came, too.)
    assert_eq!(pump.dropped, 1 + RESERVE as u64);
    assert_eq!(out, render(&bank, &MixerSettings::default(), &events, 1600));
}

#[test]
fn after_a_stall_the_sound_catches_up() {
    let bank = Bank { sounds: vec![tone(500.0, 200_000, 0.3)], cues: vec![Cue::plain(SoundId(0))] };
    let events: Vec<Timed> = (0..12).map(|i| play(i * 8000, 0, 0)).collect();
    let reference = render(&bank, &MixerSettings::default(), &events, 200_000);
    let mut pump = Pump::new(Arc::new(bank), MixerSettings::default());
    events.iter().for_each(|e| assert!(pump.accept(*e)));
    let stall = 24_000..31_200; // the game stops for 150 ms, then runs the missed steps at once
    let mut buffer = vec![0.0; 480 * 2];
    let mut worst_after = 0;
    for tick in 0..300u64 {
        let now = tick * 480; // the device's clock, in frames
        let game = if stall.contains(&now) { stall.start } else { now };
        let committed = (game / STEP + 1) * STEP;
        let gaps = pump.gaps;
        pump.fill(&mut buffer, committed);
        if now < stall.start {
            assert_eq!(pump.skipped, 0, "steady play never skips");
        }
        // Whatever played is the offline render, from the frame it says it is at.
        let played = 480 - (pump.gaps - gaps) as usize;
        let end = pump.playing_at() as usize;
        assert_eq!(buffer[..played * 2], reference[(end - played) * 2..end * 2], "tick {tick}");
        let lead = committed - pump.playing_at();
        if now >= stall.end + 480 {
            worst_after = worst_after.max(lead);
        }
    }
    // At most 3 blocks (50 ms) behind the game once it is running again.
    assert!(worst_after <= 3 * STEP && MAX_LEAD == 3 * STEP, "{worst_after} frames behind the game");
}

#[test]
fn a_full_queue_never_loses_a_stop() {
    let bank = Bank { sounds: vec![level(0.25, 100)], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let (mut tx, mut rx) = Queue::channel(4);
    let mut pump = Pump::new(Arc::new(bank.clone()), MixerSettings::default());
    let mut out = vec![0.0; 1600 * 2];
    tx.send(play(0, 1, 0));
    tx.commit(&bank, 800);
    let c = pump.take_from(&mut rx);
    pump.fill(&mut out[..1600], c); // frames 0..800
                                    // The device is slow: the queue fills up, then the stop comes.
    for i in 0..4 {
        tx.send(Timed { time: 800, event: Event::SetVolume(VoiceId(9 + i), 1.0) });
    }
    tx.commit(&bank, 1600);
    tx.send(Timed { time: 1600, event: Event::Stop(VoiceId(1)) });
    assert_eq!(tx.commit(&bank, 2400), 0);
    let c = pump.take_from(&mut rx);
    pump.fill(&mut out[..1600], c); // frames 800..1600
    assert_eq!(out[1599], 0.25);
    tx.commit(&bank, 3200); // room again: the held stop goes now
    let c = pump.take_from(&mut rx);
    pump.fill(&mut out, c); // frames 1600..3200
    assert_eq!(out[0], 0.25);
    assert!(out[FADE as usize * 2..].iter().all(|&s| s == 0.0), "the loop stopped");
    assert_eq!((tx.queue().dropped(), pump.gaps), (0, 0));
}

#[test]
fn repeated_stops_go_first_once_starts_and_replaced_settings_are_gone() {
    let bank = Bank::default();
    let (mut tx, mut rx) = Queue::channel(2);
    let stops = [Event::Stop(VoiceId(1)), Event::Stop(VoiceId(1)), Event::Stop(VoiceId(0)), Event::Stop(VoiceId(1))];
    stops.iter().enumerate().for_each(|(i, e)| tx.send(Timed { time: i as u64, event: *e }));
    // Later stops of voice 1 do nothing more, and a stop of no name does nothing at all: the newest two go.
    assert_eq!((tx.commit(&bank, 800), tx.held()), (2, 0));
    let sent: Vec<u64> = std::iter::from_fn(|| rx.pop()).map(|e| e.time).collect();
    assert_eq!(sent, [0, 1]);
    // A stop after the voice was started again is not a repeat.
    let again = [Event::Stop(VoiceId(1)), play(0, 1, 0).event, Event::Stop(VoiceId(1)), Event::StopAll, Event::StopAll];
    again.iter().enumerate().for_each(|(i, e)| tx.send(Timed { time: 800 + i as u64, event: *e }));
    tx.commit(&bank, 1600);
    let kept: Vec<u64> = std::iter::from_fn(|| rx.pop()).map(|e| e.time).chain(std::iter::once(0)).collect();
    // Room for 2 of 5: the start goes (a start is dropped first), then the repeated StopAll.
    assert_eq!((kept, tx.held()), (vec![800, 802, 0], 1));
}

#[test]
fn the_game_side_never_holds_more_than_four_queues_of_events() {
    let bank = Bank::default();
    let (mut tx, _rx) = Queue::channel(4); // the device never reads (its thread is gone)
    for round in 0..10u32 {
        for i in 0..100 {
            tx.send(Timed { time: 0, event: Event::Stop(VoiceId(1 + round * 100 + i)) });
        }
        tx.commit(&bank, 800);
        assert!(tx.held() <= 16, "{}", tx.held());
    }
}

#[test]
fn making_room_takes_time_in_proportion_to_the_events() {
    let bank = Bank::default();
    let (mut tx, _rx) = Queue::channel(4);
    for i in 0..200_000u32 {
        tx.send(Timed { time: 0, event: Event::SetVolume(VoiceId(i), 1.0) });
    }
    let start = std::time::Instant::now();
    tx.commit(&bank, 800);
    assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
}

#[test]
fn a_waiting_list_full_of_settings_still_takes_a_stop() {
    let bank = Bank { sounds: vec![level(0.25, 100)], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let mut pump = Pump::new(Arc::new(bank), MixerSettings::default());
    assert!(pump.accept(play(0, 1, 0)));
    let mut out = vec![0.0; 800 * 2];
    pump.fill(&mut out, 800);
    for i in 0..PENDING as u32 {
        pump.accept(Timed { time: 800, event: Event::SetVolume(VoiceId(100 + i), 1.0) });
    }
    assert!(pump.accept(Timed { time: 900, event: Event::Stop(VoiceId(1)) }), "a stop is always taken");
    let mut out = vec![0.0; 1600 * 2];
    pump.fill(&mut out, 2400);
    assert!(out[(100 + FADE as usize) * 2..].iter().all(|&s| s == 0.0), "the loop stopped");
}

/// Fills `frames` and checks that what played is the offline render at the frames it says.
fn fill_checked(pump: &mut Pump, frames: usize, committed: u64, reference: &[f32]) {
    let mut out = vec![0.0; frames * 2];
    let gaps = pump.gaps;
    pump.fill(&mut out, committed);
    let played = frames - (pump.gaps - gaps) as usize;
    let end = pump.playing_at() as usize;
    assert_eq!(out[..played * 2], reference[(end - played) * 2..end * 2], "frames {}..{end}", end - played);
}

#[test]
fn an_event_held_in_the_game_holds_the_device_back() {
    let bank = Bank { sounds: vec![level(0.25, 100)], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let mut events = vec![play(0, 1, 0)];
    events.extend((0..4).map(|i| Timed { time: 800, event: Event::SetVolume(VoiceId(9 + i), 1.0) }));
    events.push(Timed { time: 1600, event: Event::Stop(VoiceId(1)) });
    events.push(play(2400, 1, 0)); // the same voice name, started again
    let reference = render(&bank, &MixerSettings::default(), &events, 4000);
    let (mut tx, mut rx) = Queue::channel(4);
    let mut pump = Pump::new(Arc::new(bank.clone()), MixerSettings::default());
    tx.send(events[0]);
    tx.commit(&bank, 800);
    let c = pump.take_from(&mut rx);
    fill_checked(&mut pump, 800, c, &reference);
    events[1..5].iter().for_each(|e| tx.send(*e));
    tx.commit(&bank, 1600);
    tx.send(events[5]);
    tx.commit(&bank, 2400); // no room: the stop waits in the game
    let c = pump.take_from(&mut rx);
    fill_checked(&mut pump, 1600, c, &reference);
    tx.send(events[6]);
    tx.commit(&bank, 3200);
    let c = pump.take_from(&mut rx);
    fill_checked(&mut pump, 1600, c, &reference);
    assert_eq!(pump.playing_at(), 3200, "it caught up once the stop came");
}

#[test]
fn a_full_queue_drops_settings_that_a_later_one_replaces() {
    let bank = Bank { sounds: vec![level(0.25, 100)], cues: vec![] };
    let (mut tx, mut rx) = Queue::channel(3);
    for (i, v) in [0.5, 0.4, 0.3].into_iter().enumerate() {
        tx.send(Timed { time: i as u64, event: Event::SetVolume(VoiceId(1), v) });
    }
    tx.send(Timed { time: 5, event: Event::Stop(VoiceId(1)) });
    assert_eq!(tx.commit(&bank, 800), 1);
    let got: Vec<Event> = std::iter::from_fn(|| rx.pop()).map(|e| e.event).collect();
    assert_eq!(got, [Event::SetVolume(VoiceId(1), 0.5), Event::SetVolume(VoiceId(1), 0.3), Event::Stop(VoiceId(1))]);
}
