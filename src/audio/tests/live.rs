//! Ignored by default: writing sample renders to listen to, the mixer's
//! speed, and a short quiet tone on the real device.
//!
//! `cargo test --release --lib audio_renders -- --ignored --nocapture`
//! (`LUMEL_AUDIO_OUT=DIR` picks the folder; default: the temp folder),
//! `mixer_speed`, and `device_plays_a_tone` (makes a sound: -20 dBFS, 0.5 s).

use super::*;
use crate::math::Vec3;
use std::time::Instant;

fn out_dir() -> std::path::PathBuf {
    std::env::var_os("LUMEL_AUDIO_OUT").map_or_else(std::env::temp_dir, Into::into)
}

fn report(name: &str, samples: &[f32]) {
    let (peak, rms) = peak_and_rms(samples);
    let db = |v: f32| 20.0 * v.max(1e-9).log10();
    println!(
        "{name}: {:.2} s, peak {peak:.4} ({:.1} dBFS), rms {rms:.4} ({:.1} dBFS), hash {:016x}",
        samples.len() as f32 / 2.0 / RATE as f32,
        db(peak),
        db(rms),
        hash(samples)
    );
}

/// A tone moving from far left to far right in front of the listener, then a loop with steals.
fn sweep() -> (Bank, Vec<Timed>) {
    let mut bank = Bank { sounds: vec![tone(440.0, 48_000, 0.5), tone(880.0, 6000, 0.3)], cues: vec![] };
    let d = Distance { reference: 1.0, max: 40.0, rolloff: 1.0 };
    bank.cues.push(Cue { distance: Some(d), looping: true, ..Cue::plain(SoundId(0)) });
    bank.cues.push(Cue { pitch: (0.75, 1.5), max_copies: 3, ..Cue::plain(SoundId(1)) });
    let mut events = vec![Timed {
        time: 0,
        event: Event::Play(Play {
            position: Some(Vec3::new(-20.0, 0.0, -2.0)),
            ..Play::new(VoiceId(1), Source::Cue(CueId(0)))
        }),
    }];
    for step in 0..180u64 {
        let x = -20.0 + 40.0 * step as f32 / 180.0;
        events.push(Timed::at_step(step, 0, Event::SetPosition(VoiceId(1), Vec3::new(x, 0.0, -2.0))));
    }
    events.push(Timed::at_step(180, 0, Event::Stop(VoiceId(1))));
    for i in 0..12 {
        events.push(Timed::at_step(190 + i * 6, 0, Event::Play(Play::new(VoiceId(0), Source::Cue(CueId(1))))));
    }
    (bank, events)
}

#[test]
#[ignore]
fn audio_renders() {
    let dir = out_dir();
    let (bank, events) = sweep();
    let out = render(&bank, &MixerSettings::default(), &events, 48_000 * 5);
    report("sweep.wav", &out);
    write_wav(&dir.join("sweep.wav"), &out).unwrap();
    let t = tone(1000.0, 48_000, 0.1);
    let bank = Bank { sounds: vec![t.clone()], cues: vec![Cue::plain(SoundId(0))] };
    let out = render(
        &bank,
        &MixerSettings::default(),
        &[Timed { time: 0, event: Event::Play(Play::new(VoiceId(0), Source::Cue(CueId(0)))) }],
        48_000,
    );
    report("tone-20dbfs.wav", &out);
    write_wav(&dir.join("tone-20dbfs.wav"), &out).unwrap();
    // The tone through QOA and back.
    let ints: Vec<i16> = tone(1000.0, 48_000, 0.5).samples.iter().map(|&s| (s * 32767.0).round() as i16).collect();
    let qoa = load(&encode_qoa(&ints, 1, 48_000)).unwrap();
    let doubled: Vec<f32> = qoa.samples.iter().flat_map(|&s| [s, s]).collect();
    report("tone-qoa.wav", &doubled);
    write_wav(&dir.join("tone-qoa.wav"), &doubled).unwrap();
    println!("written to {}", dir.display());
}

#[test]
#[ignore]
fn mixer_speed() {
    let bank = Bank {
        sounds: vec![tone(440.0, 48_000, 0.3)],
        cues: vec![Cue { distance: Some(Distance::default()), looping: true, ..Cue::plain(SoundId(0)) }],
    };
    for voices in [1usize, 16, 64] {
        let mut run_means = Vec::new();
        let mut blocks_us = Vec::new();
        for _ in 0..15 {
            let mut m = Mixer::new(MixerSettings { max_voices: 64, seed: 1 });
            let mut out = vec![0.0; BLOCK * 2];
            let starts: Vec<Timed> = (0..voices)
                .map(|i| {
                    let p = Play {
                        position: Some(Vec3::new(i as f32 - 32.0, 0.0, -3.0)),
                        ..Play::new(VoiceId(i as u32 + 1), Source::Cue(CueId(0)))
                    };
                    Timed { time: 0, event: Event::Play(p) }
                })
                .collect();
            m.render_block(&bank, &starts, &mut out);
            let start = Instant::now();
            for b in 1..600u64 {
                // The listener turns every block, so every voice's gains ramp every block.
                let a = b as f32 * 0.01;
                let l = Listener { forward: Vec3::new(a.sin(), 0.0, -a.cos()), ..Listener::default() };
                let t = Instant::now();
                m.render_block(&bank, &[Timed { time: b * BLOCK as u64, event: Event::SetListener(l) }], &mut out);
                blocks_us.push(t.elapsed().as_secs_f64() * 1e6);
            }
            run_means.push(start.elapsed().as_secs_f64() * 1e6 / 599.0);
            assert_eq!(m.voices().count(), voices);
        }
        run_means.sort_by(f64::total_cmp);
        blocks_us.sort_by(f64::total_cmp);
        let p = |v: &[f64], q: f64| v[((v.len() - 1) as f64 * q) as usize];
        println!(
            "{voices} voices (3D): {:.1} us per block median of 15 runs (runs {:.1}-{:.1}); single blocks p10 {:.1}, p50 {:.1}, p99 {:.1} us; block budget 16667 us",
            p(&run_means, 0.5), run_means[0], run_means[14], p(&blocks_us, 0.1), p(&blocks_us, 0.5), p(&blocks_us, 0.99)
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore]
fn device_plays_a_tone() {
    use std::sync::Arc;
    let bank = Arc::new(Bank { sounds: vec![tone(440.0, 24_000, 0.1)], cues: vec![Cue::plain(SoundId(0))] });
    let mut out = Output::start(bank.clone(), OutputSettings::default());
    out.send(Timed { time: 0, event: Event::Play(Play::new(VoiceId(1), Source::Cue(CueId(0)))) });
    let start = Instant::now();
    // Commit like a game at 60 steps a second, for 0.8 s; halfway, the default output "changes".
    for step in 1..=48u64 {
        out.commit(&bank, step * STEP);
        if step == 15 {
            out.pretend_default_changed();
        }
        let due = std::time::Duration::from_micros(step * 16_667);
        std::thread::sleep(due.saturating_sub(start.elapsed()));
    }
    let stats = out.stats();
    drop(out);
    println!("{stats:?}");
    if stats.device.is_some() {
        assert!(stats.played >= 24_000 && stats.reopened == 1, "{stats:?}");
    }
}

#[cfg(windows)]
#[test]
fn a_muted_output_is_silent_and_keeps_pace() {
    use std::sync::Arc;
    let bank = Arc::new(Bank { sounds: vec![level(0.1, 100)], cues: vec![Cue::plain(SoundId(0))] });
    let mut out = Output::start(bank.clone(), OutputSettings { mute: true, ..OutputSettings::default() });
    for step in 0..30u64 {
        out.send(Timed::at_step(step, 0, Event::Play(Play::new(VoiceId(0), Source::Cue(CueId(0))))));
        assert_eq!(out.commit(&bank, (step + 1) * STEP), 0);
    }
    // Time the stop, not the thread's start-up: until it has registered for
    // audio priority it runs at normal priority, and on a machine busy with
    // builds that start alone could take longer than the limit.
    let ready = Instant::now();
    while out.stats().silent_because.is_none() && ready.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let stats = out.stats();
    assert_eq!(stats.silent_because.as_deref(), Some("muted"), "the thread started");
    let start = Instant::now();
    drop(out);
    assert!(start.elapsed().as_millis() < 500, "stops at once");
    assert_eq!((stats.device, stats.played, stats.dropped), (None, 0, 0));
}

/// A new default output reopens the stream with the same mixer: the bus
/// tree, volumes and mutes a game set are kept, with no events sent again.
#[cfg(windows)]
#[test]
fn a_reopened_output_keeps_the_bus_tree() {
    use std::sync::Arc;
    let bank = Arc::new(Bank { sounds: vec![level(0.1, 100)], cues: vec![Cue::plain(SoundId(0))] });
    let mut out = Output::start(bank.clone(), OutputSettings { mute: true, ..OutputSettings::default() });
    let (machines, world) = (Bus(4), Bus(5));
    for event in [
        Event::SetBusParent(world, Bus::EFFECTS),
        Event::SetBusParent(machines, world),
        Event::SetBusVolume(Bus::EFFECTS, 0.5),
        Event::SetBusVolume(machines, 0.5),
        Event::SetBusVolume(Bus::MUSIC, 0.0),
    ] {
        out.send(Timed { time: 0, event });
    }
    let wait = |out: &Output, what: &dyn Fn(&Output) -> bool| {
        let start = Instant::now();
        while !what(out) && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    let mix = |out: &Output| out.heard().get(..6).map(|h| (h[4], h[5], h[1]));
    let mut step = 1;
    out.commit(&bank, step * STEP);
    wait(&out, &|o| mix(o) == Some((0.25, 0.5, 0.0)));
    assert_eq!(mix(&out), Some((0.25, 0.5, 0.0)), "the tree is in the device's mixer");
    out.pretend_default_changed();
    wait(&out, &|o| o.stats().reopened == 1);
    for _ in 0..10 {
        step += 1;
        out.commit(&bank, step * STEP);
    }
    wait(&out, &|o| o.stats().reopened == 1 && mix(o).is_some());
    std::thread::sleep(std::time::Duration::from_millis(50));
    let stats = out.stats();
    assert_eq!(stats.reopened, 1, "{stats:?}");
    assert_eq!(mix(&out), Some((0.25, 0.5, 0.0)), "kept through the reopen");
}

#[cfg(windows)]
#[test]
fn the_stats_count_what_the_device_side_dropped() {
    use crate::audio::pump::{PENDING, RESERVE};
    use std::sync::Arc;
    let bank = Arc::new(Bank { sounds: vec![level(0.1, 100)], cues: vec![Cue::plain(SoundId(0))] });
    // A queue that holds both rounds, so none are dropped on the game's side
    // however late the device thread reads them.
    let settings = OutputSettings { mute: true, queue: 2 * PENDING, ..OutputSettings::default() };
    let mut out = Output::start(bank.clone(), settings);
    // More far-future starts than the device's waiting list holds, in two commits.
    for round in 0..2u64 {
        for i in 0..PENDING / 2 + 100 {
            out.send(Timed { time: 480_000, event: Event::Play(Play::new(VoiceId(i as u32), Source::Cue(CueId(0)))) });
        }
        out.commit(&bank, (round + 1) * STEP);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let start = Instant::now();
    while out.stats().waiting_dropped == 0 && start.elapsed().as_secs() < 3 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let stats = out.stats();
    // Starts may use all but the stops' reserve.
    let over = 2 * (PENDING / 2 + 100) - (PENDING - RESERVE);
    assert_eq!((stats.waiting_dropped, stats.dropped, stats.held), (over as u64, 0, 0), "{stats:?}");
}
