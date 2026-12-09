//! Sound: loading sound files, mixing them, and playing the mix.
//!
//! Everything runs at one rate, [`RATE`] (48 kHz), in stereo float. Audio
//! time is game time: one 60 Hz step is [`STEP`] (800) sample frames, and an
//! event at step `s` happens at frame `s * 800 + offset`. The mix is a pure
//! function of the loaded sounds and the list of timed events
//! ([`render`]), so the same events always give the same bits, and the live
//! device ([`Output`], Windows) plays exactly the blocks [`render`] makes.
//!
//! - `wav`, `qoa`: reading sound files (and writing WAV and QOA)
//! - `shared`: each sound file decoded once per run, shared by its bytes
//! - `resample`: every sound is brought to 48 kHz once, at load
//! - `maths`: sine without the platform's maths library, so results match on any PC
//! - `cues`: the `sound NAME FILE...` line scene and UI files share
//! - `event`: what the game says to the mixer ([`Event`], [`Timed`]), cues and the [`Bank`]
//! - `spatial`: distance falloff and stereo pan from the listener
//! - `mixer`: voices, buses, stealing; one block at a time
//! - `voice`: one playing voice (position, gains, fade) and the master limiter
//! - `pump`: the device side: events in, blocks out, in any chunk size
//! - `queue`: the fixed-size one-way queue from the game thread
//! - `output`: the live device thread (WASAPI) or a silent device
//!
//! In more detail, by file: `mod.rs` ([`RATE`] 48 kHz, [`STEP`] 800, `BLOCK`
//! 800, `Sound`, `load`: WAV or QOA -> 48 kHz, [`render`]: events -> stereo,
//! the reference, `render_to_wav`, `peak_and_rms`); `shared.rs` (`load_shared`:
//! each file decoded once per process, by its bytes); `cues.rs` (`CueLine`,
//! `read_cue`, the help table for the line's options); `wav.rs` (`decode_wav`:
//! 8/16/24-bit PCM, float, extensible; `encode_wav`/`write_wav`: float
//! stereo); `qoa.rs` (`decode_qoa`, `encode_qoa`: the QOA spec, integer
//! maths); `resample.rs` (windowed sinc, exact integer stepping); `maths.rs`
//! (sin, cos from plain arithmetic: the same bits on any PC); `event.rs`
//! (Bank, Cue, Event, Timed, Play, Source, Listener, Bus, Distance, ids);
//! `spatial.rs` (falloff, spatial: pan + distance; doppler's slot); `voice.rs`
//! (Voice: position, ramps, fade, mix_into; Limiter); `mixer.rs` (Mixer:
//! render_block, cap, steal, buses, seeded picks; MixerSettings, VoiceInfo);
//! `queue.rs` (`Queue::channel` -> Sender: send, commit / Receiver: pop,
//! peek); `pump.rs` (Pump, the device side: blocks in any chunk size, gaps,
//! the lag rule, the waiting list with its stop reserve, set_bank,
//! starting_at); `output.rs` (Output: the live device thread, silent
//! fallback, set_bank); `tests/`: files, broken (fuzz), mixing (pinned hash),
//! device (pump == render), overload (full queues and waiting lists), pacing
//! (a minute of device and game clocks), cues (the sound line, a growing
//! bank), live (ignored: renders, speed, the real device).
//!
//! # How it keeps time
//!
//! Files load whole (WAV or QOA, resampled once to 48 kHz by a
//! Blackman-windowed sinc). Step `s` is frames `s*800 .. s*800+800`, and an
//! event is `Timed::at_step(s, offset, Event)`. The game names a voice when
//! it plays it (`VoiceId`, 0 = no name) so stop, volume and position events
//! find it with nothing coming back. `render(bank, settings, events, frames)`
//! is the mix as a pure function (the only randomness is the seeded cue
//! picks), and the live device plays exactly its blocks:
//! `Output::start(bank, settings)`, then per step `send` events and
//! `commit(bank, (step + 1) * 800)`.
//!
//! - The device thread only mixes a block once the game has committed past
//!   it (silence until then: `gaps`). The lag rule (`pump.rs` doc): over each
//!   half second of device time it keeps the smallest lead it saw and the
//!   biggest fill; only if even the smallest lead was above 2 x fill + 3
//!   steps is the surplus mixed and thrown away (`skipped`), down to fill + 2
//!   steps. Steady play never skips (`tests/pacing.rs`: 480/960/1024-frame
//!   wakes at 30/59.94/60/144 fps with jitter), a 150 ms stall is caught up
//!   in 0.5 s.
//! - The queue never loses a stop: when full it drops starts (lowest
//!   priority, newest first), then settings a later one replaces, then
//!   repeated stops; what still doesn't fit waits in the game (`held`, at
//!   most 4 queues) and holds `committed` back to its time, so the device
//!   never mixes past it. The device's waiting list (4096) keeps its last 256
//!   places for stops.
//! - Banks only grow: `Output::set_bank(bank, from)` swaps in a bigger one
//!   with every old sound and cue at the same place (a reloaded file's sound
//!   may hold new samples; an empty one ends its voices) at game frame `from`
//!   (`Pump::set_bank_at`, up to 8 waiting), so the device hears it from the
//!   same step as the game's own mix (`GameSound::bank_from`); send it before
//!   the events that use it. The device takes it after reading those events.
//!   `Sound.samples` is an `Arc<[f32]>`, so a bigger bank copies no samples.
//! - `load_shared(bytes)` decodes a file once per process (keyed by a hash of
//!   its bytes, up to 64M samples kept): `check`, the scene and the UI share it.
//! - A device opened mid-game starts at the game's frame
//!   (`OutputSettings.start`, `Pump::starting_at`), not at frame 0.
//! - It reopens the stream on a new default output or a lost device, and
//!   falls back to a silent device (no device, failure, `mute`,
//!   `LUMEL_MUTE=1`) that still mixes on pace. Gains ramp over one block,
//!   stops and steals fade over 5 ms, the limiter never goes above -1 dBFS.
//!   No maths library (`maths.rs`), so `the_busy_scene_is_pinned` holds on
//!   any x86-64 PC.
//!
//! # How to check it
//!
//! - Sample renders as WAV files:
//!   `LUMEL_AUDIO_OUT=DIR cargo test --release --lib audio_renders -- --ignored --nocapture`
//! - Mixer speed with 1, 16 and 64 voices:
//!   `cargo test --release --lib mixer_speed -- --ignored --nocapture`
//! - The real sound device (plays a quiet 0.5 s tone):
//!   `cargo test --release --lib device_plays_a_tone -- --ignored --nocapture`
//! - The example sounds in `scenes/sounds/` are written by
//!   `UPDATE_PICTURES=1 cargo test --release --test sound_files`.

mod cues;
mod event;
mod maths;
mod mixer;
mod pump;
mod qoa;
mod queue;
mod resample;
mod shared;
mod spatial;
mod voice;
mod wav;

#[cfg(windows)]
mod output;
#[cfg(test)]
mod tests;

pub use cues::{
    bus_name, is_sound_file, read_bus, read_cue, read_emitter, BusLine, CueBad, CueLine, EmitterLine, HELP as CUE_HELP,
};
pub use event::{Bank, Bus, Cue, CueId, Distance, Event, Listener, Play, SoundId, Source, Timed, VoiceId, MAX_BUSES};
pub use mixer::{Mixer, MixerSettings, MixerStats, VoiceInfo};
#[cfg(windows)]
pub use output::{Output, OutputSettings, OutputStats};
pub use pump::Pump;
pub use qoa::{decode_qoa, encode_qoa};
pub use queue::{Queue, Sender};
pub use resample::resample;
pub use shared::load_shared;
pub use wav::{decode_wav, encode_wav, write_wav};

/// The one sample rate of the mixer and of every loaded sound.
pub const RATE: u32 = 48_000;
/// Sample frames per 60 Hz game step: audio time is game time.
pub const STEP: u64 = 800;
/// Sample frames the mixer makes at once: one game step.
pub const BLOCK: usize = 800;

/// A sound ready to play: 48 kHz, one or two channels, samples interleaved
/// (left, right) in -1..1. The samples are shared: copying a sound (or a
/// bank of them) copies no samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub channels: u8,
    pub samples: std::sync::Arc<[f32]>,
}

impl Sound {
    /// How many sample frames (one per channel) it lasts.
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }
}

/// Reads a WAV or QOA file (told apart by its first bytes) and brings it to 48 kHz.
pub fn load(bytes: &[u8]) -> Result<Sound, String> {
    let (rate, channels, samples) = if bytes.starts_with(b"qoaf") { decode_qoa(bytes)? } else { decode_wav(bytes)? };
    Ok(Sound { channels, samples: resample(&samples, channels, rate)?.into() })
}

/// Renders a whole event list offline: `frames` sample frames of stereo,
/// interleaved. Events apply in time order, ties in list order. This is the
/// reference the live device matches block for block.
pub fn render(bank: &Bank, settings: &MixerSettings, events: &[Timed], frames: usize) -> Vec<f32> {
    let mut sorted = events.to_vec();
    sorted.sort_by_key(|e| e.time); // stable: ties keep list order
    let mut mixer = Mixer::new(settings.clone());
    let mut out = vec![0.0; frames.div_ceil(BLOCK) * BLOCK * 2];
    let mut next = 0;
    for block in out.chunks_exact_mut(BLOCK * 2) {
        let end = mixer.time() + BLOCK as u64;
        let take = sorted[next..].iter().take_while(|e| e.time < end).count();
        mixer.render_block(bank, &sorted[next..next + take], block);
        next += take;
    }
    out.truncate(frames * 2);
    out
}

/// [`render`] straight into a 32-bit float WAV file.
pub fn render_to_wav(
    path: &std::path::Path,
    bank: &Bank,
    settings: &MixerSettings,
    events: &[Timed],
    frames: usize,
) -> Result<(), String> {
    write_wav(path, &render(bank, settings, events, frames))
}

/// Loudest sample and RMS level of interleaved samples, for checks and reports.
pub fn peak_and_rms(samples: &[f32]) -> (f32, f32) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sum: f64 = samples.iter().map(|&s| s as f64 * s as f64).sum();
    (peak, (sum / samples.len().max(1) as f64).sqrt() as f32)
}
