//! The shared `sound` line: every option read and written back the same,
//! every mistake named; and a bank that grows while voices play.

use super::*;
use crate::audio::cues::{read_cue, CueLine};
use std::sync::Arc;

fn read(line: &str) -> Result<CueLine, &'static str> {
    let words: Vec<&str> = line.split_whitespace().collect();
    read_cue(&words).map_err(|(kind, ..)| kind)
}

#[test]
fn every_option_reads_and_writes_back() {
    let line = "coin a.wav B.QOA volume 0.5 pitch 0.9 1.1 priority 200 copies 3 bus ui 3d 2 30 loop";
    let cue = read(line).unwrap();
    assert_eq!(cue.files, ["a.wav", "B.QOA"]);
    let c = &cue.cue;
    assert_eq!((c.volume, c.pitch, c.priority, c.max_copies, c.bus), (0.5, (0.9, 1.1), 200, 3, Bus::UI));
    assert_eq!(cue.bus.as_deref(), Some("ui"));
    // A game's own bus is kept by name (placed when the game loads).
    assert_eq!(read("x a.wav bus Voice").unwrap().bus.as_deref(), Some("voice"));
    assert_eq!(read("x a.wav bus Voice").unwrap().text(), "x a.wav bus voice");
    assert_eq!((c.distance.map(|d| (d.reference, d.max)), c.looping), (Some((2.0, 30.0)), true));
    assert_eq!(cue.text(), line);
    // Only what differs from the defaults is written; options in any order and case.
    assert_eq!(read("hum a.wav LOOP 3d pitch 2 volume 1").unwrap().text(), "hum a.wav pitch 2 3d loop");
    assert_eq!(read("x a.wav 3d 1 50 pitch 1").unwrap().text(), "x a.wav 3d");
    assert_eq!(read("x a.wav").unwrap().cue, Cue { sounds: vec![], ..Cue::plain(SoundId(0)) });
}

#[test]
fn the_help_lists_every_option_the_line_reads() {
    let keys: Vec<&str> = crate::audio::cues::HELP.lines.iter().map(|l| l.key).collect();
    crate::help::same_words("sound options", &keys, &crate::help::arms(include_str!("../cues.rs"), "read_cue"));
    for l in crate::audio::cues::HELP.lines {
        let words: Vec<&str> = l.example.split_whitespace().collect();
        assert_eq!(words[0], "sound", "{}", l.example);
        assert!(words.iter().any(|w| w.eq_ignore_ascii_case(l.key)), "{} shows {}", l.example, l.key);
        assert!(read_cue(&words[1..]).is_ok(), "{}", l.example);
    }
}

#[test]
fn every_mistake_is_named() {
    for (line, kind) in [
        ("", "syntax"),
        ("a.wav", "syntax"),
        ("coin", "syntax"),
        ("coin coin.mp3", "syntax"),
        ("coin a.wav volume", "syntax"),
        ("coin a.wav volume loud", "syntax"),
        ("coin a.wav volume 5", "out_of_range"),
        ("coin a.wav pitch 2 1", "out_of_range"),
        ("coin a.wav pitch 0.1", "out_of_range"),
        ("coin a.wav priority 256", "out_of_range"),
        ("coin a.wav copies 65", "out_of_range"),
        ("coin a.wav bus volume", "syntax"),
        ("coin a.wav bus a.b", "syntax"),
        ("coin a.wav 3d 5", "syntax"),
        ("coin a.wav 3d 5 2", "out_of_range"),
        ("coin a.wav loop loop", "duplicate_property"),
        ("coin a.wav fast", "syntax"),
    ] {
        assert_eq!(read(line), Err(kind), "{line}");
    }
}

#[test]
fn a_bus_line_reads_writes_back_and_names_its_mistakes() {
    use crate::audio::cues::read_bus;
    let bus = |line: &str| read_bus(&line.split_whitespace().collect::<Vec<_>>());
    let b = bus("Voice music volume 0.5 muted").unwrap();
    assert_eq!((b.name.as_str(), b.parent.as_deref(), b.volume, b.muted), ("voice", Some("music"), 0.5, true));
    assert_eq!(b.text(), "voice music volume 0.5 muted");
    assert_eq!(bus("radio master volume 1").unwrap().text(), "radio", "only what differs is written");
    assert_eq!(bus("master volume 0.8").unwrap().parent, None);
    for (line, kind) in [
        ("", "syntax"),
        ("voice voice", "syntax"),
        ("master music", "syntax"),
        ("voice volume", "syntax"),
        ("voice volume 2", "out_of_range"),
        ("voice muted muted", "duplicate_property"),
        ("voice music loud", "syntax"),
        ("vo.ice", "syntax"),
    ] {
        assert_eq!(bus(line).map_err(|e| e.0), Err(kind), "{line}");
    }
}

#[test]
fn a_bank_that_grows_mid_play_mixes_like_the_whole_bank() {
    let small =
        Bank { sounds: vec![tone(440.0, 6000, 0.3)], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let mut whole = small.clone();
    whole.sounds.push(tone(880.0, 3000, 0.3));
    whole.cues.push(Cue::plain(SoundId(1)));
    let events = [
        Timed::at_step(0, 0, Event::Play(Play::new(VoiceId(1), Source::Cue(CueId(0))))),
        Timed::at_step(3, 0, Event::Play(Play::new(VoiceId(2), Source::Cue(CueId(1))))),
    ];
    let reference = render(&whole, &MixerSettings::default(), &events, 8000);
    let mut pump = Pump::new(Arc::new(small), MixerSettings::default());
    pump.accept(events[0]);
    let mut out = vec![0.0; 8000 * 2];
    pump.fill(&mut out[..1600 * 2], 2400);
    // The game sends the bigger bank, then the event that needs it.
    pump.set_bank(Arc::new(whole));
    pump.accept(events[1]);
    pump.fill(&mut out[1600 * 2..], 8000);
    assert_eq!(hash(&out), hash(&reference));
}

#[test]
fn a_reloaded_sound_is_heard_from_its_step_however_early_the_device_gets_it() {
    let looped = |sound| Bank { sounds: vec![sound], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let (old, new) = (Arc::new(looped(tone(440.0, 6000, 0.3))), Arc::new(looped(tone(660.0, 6000, 0.3))));
    let play = Timed::at_step(0, 0, Event::Play(Play::new(VoiceId(1), Source::Cue(CueId(0)))));
    // As the game mixes it (listen): the new sound from step 5 on.
    let mut mixer = Mixer::new(MixerSettings::default());
    let mut reference = vec![0.0; 8 * 800 * 2];
    for (s, block) in reference.chunks_exact_mut(1600).enumerate() {
        let events = if s == 0 { &[play][..] } else { &[] };
        mixer.render_block(if s < 5 { &old } else { &new }, events, block);
    }
    // The device is behind: it gets the new bank while it still plays step 1.
    let mut pump = Pump::new(old, MixerSettings::default());
    pump.accept(play);
    let mut out = vec![0.0; 8 * 800 * 2];
    pump.fill(&mut out[..1600], 6 * 800);
    pump.set_bank_at(new, 5 * 800);
    pump.fill(&mut out[1600..], 8 * 800);
    assert_eq!(hash(&out), hash(&reference));
}

#[test]
fn a_looping_voice_whose_sound_is_reloaded_empty_just_ends() {
    let looped = |sound| Bank { sounds: vec![sound], cues: vec![Cue { looping: true, ..Cue::plain(SoundId(0)) }] };
    let mut pump = Pump::new(Arc::new(looped(level(0.25, 100))), MixerSettings::default());
    pump.accept(Timed::at_step(0, 0, Event::Play(Play::new(VoiceId(1), Source::Cue(CueId(0))))));
    let mut out = vec![0.0; 800 * 2];
    pump.fill(&mut out, 800);
    // The file is saved with no samples in it: its place in the bank holds none now.
    pump.set_bank(Arc::new(looped(Sound { channels: 1, samples: vec![].into() })));
    pump.fill(&mut out, 1600);
    assert!(out.iter().all(|&s| s == 0.0) && pump.mixer.voices().count() == 0);
}
