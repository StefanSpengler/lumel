//! The mixer, one behaviour per test, then a busy scene pinned by hash.

use super::*;
use crate::audio::mixer::RAMP;
use crate::audio::voice::{Limiter, FADE};

const CEILING: f32 = Limiter::CEILING;
use crate::math::Vec3;

fn bank(sounds: Vec<Sound>) -> Bank {
    let cues = (0..sounds.len() as u32).map(|i| Cue::plain(SoundId(i))).collect();
    Bank { sounds, cues }
}

fn play(time: u64, voice: u32, cue: u32) -> Timed {
    Timed { time, event: Event::Play(Play::new(VoiceId(voice), Source::Cue(CueId(cue)))) }
}

fn mix(bank: &Bank, events: &[Timed], frames: usize) -> Vec<f32> {
    render(bank, &MixerSettings::default(), events, frames)
}

fn left(out: &[f32]) -> Vec<f32> {
    out.iter().step_by(2).copied().collect()
}

#[test]
fn nothing_playing_is_silence() {
    assert!(mix(&bank(vec![]), &[], 5000).iter().all(|&s| s == 0.0));
}

#[test]
fn a_flat_sound_plays_exactly_from_its_frame() {
    let t = tone(440.0, 1000, 0.5);
    let out = mix(&bank(vec![t.clone()]), &[play(123, 0, 0)], 2400);
    let (l, r) = (left(&out), out.iter().skip(1).step_by(2).copied().collect::<Vec<_>>());
    assert_eq!(l, r);
    assert!(l[..123].iter().all(|&s| s == 0.0));
    assert_eq!(&l[123..1123], &t.samples[..]);
    assert!(l[1123..].iter().all(|&s| s == 0.0));
    // Steps line up with game time: step 2, offset 5 is frame 1605.
    let out = mix(&bank(vec![level(0.25, 10)]), &[Timed::at_step(2, 5, play(0, 0, 0).event)], 1700);
    assert_eq!(left(&out).iter().position(|&s| s != 0.0), Some(1605));
}

#[test]
fn same_events_same_bits() {
    let (b, events) = busy_scene();
    let a = render(&b, &MixerSettings { max_voices: 6, seed: 7 }, &events, 48_000);
    assert_eq!(a, render(&b, &MixerSettings { max_voices: 6, seed: 7 }, &events, 48_000));
    assert_ne!(a, render(&b, &MixerSettings { max_voices: 6, seed: 8 }, &events, 48_000));
}

/// Several cues with random picks and pitches, 3D voices circling while the
/// listener turns, loops, a stolen voice, bus and voice volume changes, stops.
fn busy_scene() -> (Bank, Vec<Timed>) {
    let sounds = vec![tone(220.0, 9000, 0.4), tone(660.0, 4000, 0.3), level(0.1, 300), tone(97.0, 48_000, 0.5)];
    let mut b = bank(sounds);
    b.cues.push(Cue { sounds: vec![SoundId(0), SoundId(1)], pitch: (0.8, 1.25), ..Cue::plain(SoundId(0)) });
    let d = Distance { reference: 1.0, max: 30.0, rolloff: 1.0 };
    b.cues.push(Cue { distance: Some(d), looping: true, priority: 200, ..Cue::plain(SoundId(1)) });
    b.cues.push(Cue { bus: Bus::MUSIC, looping: true, volume: 0.5, ..Cue::plain(SoundId(3)) });
    let mut events = vec![play(0, 9, 6)];
    for i in 0..40u64 {
        events.push(play(i * 1100 + 17, 0, 4));
        if i % 7 == 0 {
            let mut p = Play::new(VoiceId(100 + i as u32), Source::Cue(CueId(5)));
            p.position = Some(Vec3::new(i as f32 - 20.0, 0.0, -3.0));
            events.push(Timed { time: i * 900, event: Event::Play(p) });
        }
        let angle = i as f32 * 0.3;
        let listener = Listener { forward: Vec3::new(angle.sin(), 0.0, -angle.cos()), ..Listener::default() };
        events.push(Timed { time: i * 1200, event: Event::SetListener(listener) });
        events
            .push(Timed { time: i * 1150 + 3, event: Event::SetPosition(VoiceId(100), Vec3::new(2.0, 0.0, i as f32)) });
    }
    events.push(Timed { time: 20_000, event: Event::SetBusVolume(Bus::MUSIC, 0.2) });
    events.push(Timed { time: 25_000, event: Event::SetVolume(VoiceId(9), 3.0) });
    events.push(Timed { time: 30_000, event: Event::Stop(VoiceId(107)) });
    events.push(Timed { time: 41_000, event: Event::StopAll });
    events.push(play(41_500, 0, 2));
    (b, events)
}

#[test]
fn the_busy_scene_is_pinned() {
    // Plain IEEE arithmetic only (no maths library), so this holds on any x86-64 PC.
    // A change to the mix changes it: listen to `audio_renders` (ignored test), then update.
    let (b, events) = busy_scene();
    let out = render(&b, &MixerSettings { max_voices: 6, seed: 7 }, &events, 48_000);
    let (peak, rms) = peak_and_rms(&out);
    assert!(peak <= CEILING && rms > 0.05, "peak {peak}, rms {rms}");
    assert_eq!(hash(&out), 4_751_496_780_758_261_504, "peak {peak}, rms {rms}");
}

#[test]
fn a_tone_keeps_its_level() {
    // -20 dBFS: peak 0.1, RMS 0.1 / sqrt(2).
    let out = mix(&bank(vec![tone(1000.0, 48_000, 0.1)]), &[play(0, 0, 0)], 48_000);
    let (peak, rms) = peak_and_rms(&out);
    assert!((peak - 0.1).abs() < 1e-6 && (rms - 0.070_710_7).abs() < 1e-5, "{peak} {rms}");
}

#[test]
fn over_the_cap_the_lowest_priority_oldest_voice_fades() {
    let mut b = bank(vec![level(0.1, 48_000)]);
    b.cues.push(Cue { priority: 50, ..Cue::plain(SoundId(0)) });
    b.cues.push(Cue { priority: 10, ..Cue::plain(SoundId(0)) });
    let settings = MixerSettings { max_voices: 2, seed: 1 };
    let mut m = Mixer::new(settings);
    let mut out = vec![0.0; BLOCK * 2];
    let ids = |m: &Mixer| m.voices().filter(|v| !v.fading).map(|v| v.voice.0).collect::<Vec<_>>();
    // Voice 2 (priority 50) goes before the older voice 1 (priority 128).
    m.render_block(&b, &[play(0, 1, 0), play(1, 2, 1), play(2, 3, 0)], &mut out);
    assert_eq!(ids(&m), [1, 3]);
    // Equal priorities: the oldest goes.
    m.render_block(&b, &[play(800, 4, 0)], &mut out);
    assert_eq!((ids(&m), m.stats().stolen), (vec![3, 4], 2));
    // A priority 10 start ranks below both: refused.
    m.render_block(&b, &[play(1600, 5, 2)], &mut out);
    assert_eq!((ids(&m), m.stats().refused), (vec![3, 4], 1));
}

#[test]
fn stops_fade_out_without_a_click() {
    let b = bank(vec![level(0.5, 48_000)]);
    let out = left(&mix(&b, &[play(0, 4, 0), Timed { time: 1000, event: Event::Stop(VoiceId(4)) }], 2400));
    assert_eq!(out[999], 0.5);
    let steps: Vec<f32> = out[999..1000 + FADE as usize].windows(2).map(|w| w[0] - w[1]).collect();
    assert!(steps.iter().all(|&d| (0.0..=0.5 / FADE as f32 + 1e-6).contains(&d)), "{steps:?}");
    assert!(out[1000 + FADE as usize..].iter().all(|&s| s == 0.0));
}

#[test]
fn volume_changes_ramp_over_a_block() {
    let b = bank(vec![level(0.5, 48_000)]);
    let set = Timed { time: 800, event: Event::SetVolume(VoiceId(1), 0.0) };
    let out = left(&mix(&b, &[play(0, 1, 0), set], 3200));
    assert_eq!(out[799], 0.5);
    let ramp = &out[800..800 + RAMP as usize];
    assert!(ramp.windows(2).all(|w| w[1] < w[0]), "goes down every frame");
    assert!((out[1199] - 0.25).abs() < 0.002, "{}", out[1199]);
    assert!(out[800 + RAMP as usize..].iter().all(|&s| s == 0.0));
}

#[test]
fn buses_scale_their_own_voices() {
    let mut b = bank(vec![level(0.4, 48_000)]);
    b.cues.push(Cue { bus: Bus::MUSIC, ..Cue::plain(SoundId(0)) });
    b.cues.push(Cue { bus: Bus::UI, ..Cue::plain(SoundId(0)) });
    let bus = |bus, v, t| Timed { time: t, event: Event::SetBusVolume(bus, v) };
    let start = [bus(Bus::MUSIC, 0.5, 0), bus(Bus::MASTER, 0.5, 0)];
    let only = |cue| left(&mix(&b, &[start[0], start[1], play(0, 1, cue)], 1600))[1000];
    assert_eq!(only(1), 0.4 * 0.5 * 0.5); // music
    assert_eq!(only(0), 0.4 * 0.5); // effects
    assert_eq!(only(2), 0.4 * 0.5); // ui
}

#[test]
fn a_bus_is_heard_through_every_bus_above_it() {
    // master > music > voice > radio, and an effects voice beside them.
    let mut b = bank(vec![level(0.4, 48_000)]);
    b.cues.push(Cue { bus: Bus(5), ..Cue::plain(SoundId(0)) });
    let bus = |bus, v| Timed { time: 0, event: Event::SetBusVolume(bus, v) };
    let under = |bus, parent| Timed { time: 0, event: Event::SetBusParent(bus, parent) };
    let start = [
        under(Bus(4), Bus::MUSIC),
        under(Bus(5), Bus(4)),
        under(Bus(4), Bus(5)),      // a loop: ignored
        under(Bus::MASTER, Bus(5)), // the master has no parent: ignored
        bus(Bus::MASTER, 0.5),
        bus(Bus::MUSIC, 0.5),
        bus(Bus(4), 0.5),
        bus(Bus(5), 0.5),
    ];
    let only = |b: &Bank, cue| {
        let mut events = start.to_vec();
        events.push(play(0, 1, cue));
        left(&mix(b, &events, 1600))[1000]
    };
    assert_eq!(only(&b, 1), 0.4 * 0.5 * 0.5 * 0.5 * 0.5, "radio: its own, voice, music and master");
    assert_eq!(only(&b, 0), 0.4 * 0.5, "effects: its own and master");
    // A voice on the master itself is heard at the master's volume once.
    b.cues[0].bus = Bus::MASTER;
    assert_eq!(only(&b, 0), 0.4 * 0.5);
}

#[test]
fn the_limiter_keeps_loud_mixes_under_the_ceiling() {
    let sounds = (0..6).map(|i| tone(200.0 + 50.0 * i as f64, 48_000, 0.9)).collect();
    let events: Vec<Timed> = (0..6).map(|i| play(0, i + 1, i)).collect();
    let out = mix(&bank(sounds), &events, 48_000);
    let (peak, rms) = peak_and_rms(&out);
    assert!(peak <= CEILING, "{peak}");
    assert!(rms > 0.1, "still loud: {rms}");
}

#[test]
fn loops_and_pitch() {
    let mut b = bank(vec![tone(480.0, 100, 0.5)]);
    b.cues.push(Cue { looping: true, ..Cue::plain(SoundId(0)) });
    let out = left(&mix(&b, &[play(0, 1, 1)], 1000));
    assert_eq!(&out[..100], &out[100..200]);
    assert_eq!(&out[..100], &out[900..1000]);
    // Twice the rate: half as long, every other sample.
    let mut fast = Play::new(VoiceId(0), Source::Cue(CueId(0)));
    fast.pitch = 2.0;
    let out = left(&mix(&b, &[Timed { time: 0, event: Event::Play(fast) }], 200));
    assert_eq!(out.iter().rposition(|&s| s != 0.0), Some(49));
    assert_eq!(out[10], b.sounds[0].samples[20]);
}

#[test]
fn copies_past_the_limit_replace_the_oldest() {
    let mut b = bank(vec![level(0.1, 48_000)]);
    b.cues.push(Cue { max_copies: 2, ..Cue::plain(SoundId(0)) });
    let mut m = Mixer::new(MixerSettings::default());
    let mut out = vec![0.0; BLOCK * 2];
    m.render_block(&b, &[play(0, 1, 1), play(0, 2, 1), play(0, 3, 1)], &mut out);
    let live: Vec<u32> = m.voices().filter(|v| !v.fading).map(|v| v.voice.0).collect();
    assert_eq!(live, [2, 3]);
}

#[test]
fn three_d_sounds_pan_and_fade_with_distance() {
    let mut b = bank(vec![level(0.5, 48_000)]);
    let d = Distance { reference: 1.0, max: 100.0, rolloff: 1.0 };
    b.cues.push(Cue { distance: Some(d), ..Cue::plain(SoundId(0)) });
    let at = |p: Vec3| {
        let mut e = Play::new(VoiceId(1), Source::Cue(CueId(1)));
        e.position = Some(p);
        let out = mix(&b, &[Timed { time: 0, event: Event::Play(e) }], 100);
        (out[100], out[101])
    };
    let (l, r) = at(Vec3::new(4.0, 0.0, 0.0)); // 4 m to the right: 1/4 volume, right ear only
    assert!(l.abs() < 1e-8 && (r - 0.125).abs() < 1e-6, "{l} {r}");
    let (l, r) = at(Vec3::new(0.0, 0.0, -2.0)); // 2 m ahead: half, -3 dB each side
    assert!((l - r).abs() < 1e-7 && (l - 0.25 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6, "{l} {r}");
    // A cue that isn't 3D ignores the position.
    let mut flat = Play::new(VoiceId(1), Source::Cue(CueId(0)));
    flat.position = Some(Vec3::new(50.0, 0.0, 0.0));
    let out = mix(&b, &[Timed { time: 0, event: Event::Play(flat) }], 10);
    assert_eq!((out[0], out[1]), (0.5, 0.5));
}

#[test]
fn bad_names_and_values_are_refused_or_tamed() {
    let b = bank(vec![level(0.5, 100), Sound { channels: 1, samples: vec![].into() }]);
    let mut m = Mixer::new(MixerSettings::default());
    let mut out = vec![0.0; BLOCK * 2];
    let mut wild = Play::new(VoiceId(1), Source::Cue(CueId(0)));
    (wild.volume, wild.pitch, wild.position) = (f32::NAN, f32::INFINITY, Some(Vec3::splat(f32::NAN)));
    let events = [
        play(0, 1, 99),
        Timed { time: 0, event: Event::Play(Play::new(VoiceId(1), Source::Sound(SoundId(7)))) },
        play(0, 1, 1),
        Timed { time: 0, event: Event::Play(wild) },
        Timed { time: 0, event: Event::SetBusVolume(Bus::EFFECTS, f32::NAN) },
    ];
    m.render_block(&b, &events, &mut out);
    assert_eq!(m.stats().refused, 3);
    assert!(out.iter().all(|s| s.is_finite()));
}
