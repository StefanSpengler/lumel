//! The agent's ears: `lumel listen` renders a run's sound offline to a WAV
//! file and prints how loud it is; `inspect` and `play` list the voices
//! playing; `play` checks `expect sound CUE [within N]` and `expect silent`.
//! All of it from the same steps the window runs ([`GameSound`]), mixed
//! here instead of on the device. (binary only)

use crate::cli::Cli;
use crate::headless::xyz;
use crate::json::{self, JsonLine};
use crate::play;
use crate::ui_run::Session;
use lumel::camera::Camera;
use lumel::control::expect::Expect;
use lumel::control::script::Script;
use lumel::control::{Input, STEPS_PER_SECOND};
use lumel::game::Game;
use lumel::render::RenderSettings;
use lumel::sound::GameSound;

/// Steps `listen` runs without a script (5 seconds standing still).
pub const DEFAULT_STEPS: usize = 5 * STEPS_PER_SECOND as usize;

/// Runs `script` (or 5 s of no input) in `game` and writes its sound to `out`.
#[allow(clippy::too_many_arguments)]
pub fn run(
    mut game: Game,
    cli: &Cli,
    script: Option<&Script>,
    camera: Camera,
    settings: RenderSettings,
    session: &mut Session,
    out: &str,
) -> Result<(), String> {
    let idle = Script::default();
    let s = script.unwrap_or(&idle);
    let mut player = play::start_player(s, &game, camera, cli.time);
    let mut settings = settings;
    s.settings.apply(&mut settings);
    let steps: Vec<Input> = match script {
        Some(s) => s.steps.clone(),
        None => vec![Input::default(); DEFAULT_STEPS],
    };
    session.sound.follow(true);
    play::replay(&mut game, &mut player, &mut settings, session, (&steps, &s.clicks), |_, _, _, _, _, _| {})?;
    let sound = &session.sound;
    let samples = sound.recording.as_deref().unwrap_or_default();
    lumel::audio::write_wav(std::path::Path::new(out), samples)?;
    let line = JsonLine::start()
        .str("command", "listen")
        .opt_str("level", cli.level.as_deref())
        .opt_str("script", cli.script.as_deref())
        .str("out", out)
        .int("steps", steps.len())
        .append(loudness(samples))
        .int("started", sound.started.len())
        .raw("voices", &voices_json(sound));
    println!("{}", line.finish());
    Ok(())
}

/// Frames, seconds, peak and RMS (as dBFS, -inf printed as null) and the
/// hash of the samples' bits (64-bit FNV-1a), for a render.
pub fn loudness(samples: &[f32]) -> JsonLine {
    let (peak, rms) = lumel::audio::peak_and_rms(samples);
    let db = |v: f32| 20.0 * (v as f64).log10();
    let hash = samples
        .iter()
        .flat_map(|s| s.to_bits().to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    let line = JsonLine::start()
        .int("frames", samples.len() / 2)
        .num("seconds", samples.len() as f64 / 2.0 / lumel::audio::RATE as f64);
    let line = if peak > 0.0 {
        line.num("peak_dbfs", db(peak)).num("rms_dbfs", db(rms))
    } else {
        line.null("peak_dbfs").null("rms_dbfs")
    };
    line.str("hash", &format!("{hash:016x}"))
}

/// The voices the following mixer plays now: cue, bus, gains (left, right)
/// and position (null: flat).
pub fn voices_json(sound: &GameSound) -> String {
    let Some(mixer) = sound.mixer() else { return "[]".into() };
    json::array(mixer.voices().map(|v| {
        let cue = match v.source {
            lumel::audio::Source::Cue(c) => sound.cue_name(c).unwrap_or("?"),
            lumel::audio::Source::Sound(_) => "?",
        };
        let line = JsonLine::start()
            .str("cue", cue)
            .str("bus", v.bus.name())
            .nums("gains", &[v.gains[0] as f64, v.gains[1] as f64])
            .bool("fading", v.fading);
        match v.position {
            Some(p) => line.nums("position", &xyz(p)),
            None => line.null("position"),
        }
        .finish()
    }))
}

/// What differs from a sound `expect` at play frame `frame` (1 after the
/// first step), `Some(None)` if it holds; `None` for another kind.
pub fn differs(expect: &Expect, sound: &GameSound, frame: usize) -> Option<Option<String>> {
    let last = frame as u64; // the steps so far are 0..frame
    Some(match expect {
        Expect::Sound(cue, within) => {
            let from = last.saturating_sub((*within).max(1) as u64);
            let hit = sound.started.iter().any(|(s, name)| (from..last).contains(s) && name.eq_ignore_ascii_case(cue));
            let when = if *within <= 1 { "this step".to_string() } else { format!("in the last {within} steps") };
            (!hit).then(|| match sound.started.iter().rev().find(|(_, n)| n.eq_ignore_ascii_case(cue)) {
                Some((s, _)) => format!("'{cue}' did not start {when} (last at step {})", s + 1),
                None => format!("'{cue}' did not start {when} (never so far)"),
            })
        }
        Expect::Silent => {
            let playing: Vec<String> = sound
                .mixer()
                .map(|m| {
                    m.voices()
                        .filter_map(|v| match v.source {
                            lumel::audio::Source::Cue(c) => Some(sound.cue_name(c).unwrap_or("?").to_string()),
                            lumel::audio::Source::Sound(_) => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            (!playing.is_empty()).then(|| format!("these play: {}", playing.join(", ")))
        }
        _ => return None,
    })
}
