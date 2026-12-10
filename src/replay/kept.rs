//! What a check keeps, and comparing a replay with it. A check `NAME.txt`
//! keeps, in the folder `NAME` beside it: `state.txt` (the state's fields
//! after each frame, only those that changed since the frame before, and
//! each frame's picture hash) and `frame-N.png` every [`KEEP_EVERY`] frames
//! and at the last. Pictures are drawn on the processor (exact on every
//! machine) at [`SIZE`]: the hash names the first frame that looks
//! different; the kept picture at or after it gives the red difference.
//!
//! state.txt, one line each: `size W H`, `frame N`, then `FIELD<tab>VALUE`
//! for each field that changed (`-<tab>FIELD` for one gone), and at the end
//! `pictures FRAME HEX...` from frame 0, 60 a line.

use super::{changed_json, look, Run};
use crate::json::JsonLine;
use lumel::render::{RenderSettings, Renderer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The size a check's pictures are drawn at.
pub const SIZE: (usize, usize) = (320, 180);
/// A kept picture every this many frames (and at the last frame).
pub const KEEP_EVERY: usize = 120;
const STATE_FILE: &str = "state.txt";
/// Changed fields a failed check lists at most.
const MOST_FIELDS: usize = 20;

/// The folder a check keeps its state and pictures in: its path without the extension.
pub fn folder(path: &str) -> PathBuf {
    Path::new(path).with_extension("")
}

fn picture_name(frame: usize) -> String {
    format!("frame-{frame:05}.png")
}

/// A picture's hash (the colour channels only).
fn picture_hash(pixels: &[u32]) -> u32 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in pixels {
        h = (h ^ (p & 0xff_ffff) as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (h ^ (h >> 32)) as u32
}

/// What a check kept, read back.
struct Kept {
    /// Each frame's changed fields: (field, the new value or `None` when it went).
    frames: Vec<Vec<(String, Option<String>)>>,
    pictures: Vec<u32>,
}

fn read(dir: &Path) -> Result<Kept, String> {
    let path = dir.join(STATE_FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("can't read {} ({e}): keep it with lumel replay FILE --accept", path.display()))?;
    let mut kept = Kept { frames: Vec::new(), pictures: Vec::new() };
    let bad = |n: usize| format!("{} line {}: not a line a check keeps", path.display(), n + 1);
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.starts_with("size ") || line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("frame ") {
            if rest.parse::<usize>().ok() != Some(kept.frames.len()) {
                return Err(bad(n));
            }
            kept.frames.push(Vec::new());
        } else if let Some(rest) = line.strip_prefix("pictures ") {
            let mut words = rest.split(' ');
            if words.next().and_then(|w| w.parse::<usize>().ok()) != Some(kept.pictures.len()) {
                return Err(bad(n));
            }
            for w in words {
                kept.pictures.push(u32::from_str_radix(w, 16).map_err(|_| bad(n))?);
            }
        } else {
            let (field, value) = line.split_once('\t').ok_or_else(|| bad(n))?;
            let change = match field {
                "-" => (value.to_string(), None),
                _ => (field.to_string(), Some(value.to_string())),
            };
            kept.frames.last_mut().ok_or_else(|| bad(n))?.push(change);
        }
    }
    Ok(kept)
}

/// A picture that first differs: the frame and its new picture, and at the
/// first kept frame from there that differs too, the difference.
struct PictureDiff {
    frame: usize,
    now: String,
    /// (kept frame, pixels that differ, the new picture, the red difference).
    shown: Option<(usize, usize, String, String)>,
}

/// Where a check's new and difference pictures go: the temp folder, never beside the check.
fn out_dir(dir: &Path) -> Result<PathBuf, String> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let out = std::env::temp_dir().join("lumel-checks").join(name);
    std::fs::create_dir_all(&out).map_err(|e| format!("can't make {}: {e}", out.display()))?;
    Ok(out)
}

enum Mode {
    /// Keeping what this run shows (`--accept`).
    Keep { text: String, keep: Vec<(usize, Vec<u32>)> },
    /// Comparing with what was kept.
    Compare { dir: PathBuf, kept: Kept, state: Option<super::FirstDiff>, picture: Option<PictureDiff> },
}

/// One replay of a check, keeping or comparing frame by frame.
pub struct Check {
    mode: Mode,
    end: usize,
    renderer: Renderer,
    glyphs: lumel::text::Glyphs,
    /// The fields after the last frame looked at (comparing: what was kept).
    last: HashMap<String, String>,
    pictures: Vec<u32>,
}

impl Check {
    fn new(mode: Mode, end: usize) -> Check {
        let renderer = Renderer::with_settings(SIZE.0, SIZE.1, RenderSettings::default());
        Check { mode, end, renderer, glyphs: Default::default(), last: HashMap::new(), pictures: Vec::new() }
    }

    /// Keeps what a run of `end` frames shows.
    pub fn keep(end: usize) -> Check {
        Check::new(Mode::Keep { text: String::new(), keep: Vec::new() }, end)
    }

    /// Compares a run with what the check at `path` kept.
    pub fn compare(path: &str, end: usize) -> Result<Check, String> {
        let dir = folder(path);
        let kept = read(&dir)?;
        Ok(Check::new(Mode::Compare { dir, kept, state: None, picture: None }, end))
    }

    /// Looks at the frame `run` is at (call it for frame 0, then after every step).
    pub fn look(&mut self, run: &Run) -> Result<(), String> {
        let frame = run.frame;
        let fields = run.fields();
        match &mut self.mode {
            Mode::Keep { text, keep } => {
                *text += &format!("frame {frame}\n");
                for (k, v) in &fields {
                    if self.last.get(k) != Some(v) {
                        *text += &format!("{k}\t{v}\n");
                    }
                }
                let now: HashMap<&str, ()> = fields.iter().map(|(k, _)| (k.as_str(), ())).collect();
                let mut gone: Vec<&String> = self.last.keys().filter(|k| !now.contains_key(k.as_str())).collect();
                gone.sort();
                for k in gone {
                    *text += &format!("-\t{k}\n");
                }
                self.last = fields.iter().cloned().collect();
                let pixels = look::pixels(run, &mut self.renderer, &mut self.glyphs);
                self.pictures.push(picture_hash(&pixels));
                if frame % KEEP_EVERY == 0 || frame == self.end {
                    keep.push((frame, pixels));
                }
            }
            Mode::Compare { dir, kept, state, picture } => {
                for (k, v) in kept.frames.get(frame).into_iter().flatten() {
                    match v {
                        Some(v) => self.last.insert(k.clone(), v.clone()),
                        None => self.last.remove(k),
                    };
                }
                if state.is_none() {
                    // (A map has no order: the fields are sorted by name below.)
                    let was: Vec<(String, String)> = self.last.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    let mut diff = super::changed(&was, &fields);
                    if frame >= kept.frames.len() {
                        let kept_frames = format!("{frame} (the check kept {} frames)", kept.frames.len());
                        diff = vec![("frame".into(), "-".into(), kept_frames)];
                    }
                    if !diff.is_empty() {
                        diff.sort_by(|a, b| a.0.cmp(&b.0));
                        *state = Some((frame, diff));
                    }
                }
                if picture.as_ref().is_some_and(|p| p.shown.is_some()) {
                    return Ok(());
                }
                let pixels = look::pixels(run, &mut self.renderer, &mut self.glyphs);
                let differs = kept.pictures.get(frame) != Some(&picture_hash(&pixels));
                if picture.is_none() && differs {
                    let now = out_dir(dir)?.join(format!("now-{frame:05}.png")).to_string_lossy().into_owned();
                    lumel::png::save(&now, SIZE.0, SIZE.1, &pixels)?;
                    *picture = Some(PictureDiff { frame, now, shown: None });
                }
                // The red difference: at the first kept picture from there that differs too.
                let file = dir.join(picture_name(frame));
                if let (Some(p), true) = (picture.as_mut(), differs && file.exists()) {
                    p.shown = Some(show(dir, &file, frame, &pixels)?);
                }
            }
        }
        Ok(())
    }

    /// Writes what was kept, or says what differs: (the check's JSON, why it failed).
    pub fn finish(self, path: &str) -> Result<(String, Option<String>), String> {
        match self.mode {
            Mode::Keep { text, keep } => {
                let dir = folder(path);
                std::fs::create_dir_all(&dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
                for old in std::fs::read_dir(&dir).map_err(|e| format!("can't read {}: {e}", dir.display()))? {
                    let old = old.map_err(|e| e.to_string())?.path();
                    let name = old.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if name.starts_with("frame-") && name.ends_with(".png") {
                        std::fs::remove_file(&old).map_err(|e| format!("can't remove {}: {e}", old.display()))?;
                    }
                }
                let mut out = String::from(
                    "# What this check showed: each frame's state fields that changed, and each frame's picture hash.\n\
                     # lumel replay FILE --accept (or lumel checks --accept) rewrites it.\n",
                );
                out += &format!("size {} {}\n{text}", SIZE.0, SIZE.1);
                for (row, chunk) in self.pictures.chunks(60).enumerate() {
                    let words: Vec<String> = chunk.iter().map(|h| format!("{h:08x}")).collect();
                    out += &format!("pictures {} {}\n", row * 60, words.join(" "));
                }
                let state = dir.join(STATE_FILE);
                std::fs::write(&state, &out).map_err(|e| format!("can't write {}: {e}", state.display()))?;
                for (frame, pixels) in &keep {
                    let file = dir.join(picture_name(*frame));
                    lumel::png::save(&file.to_string_lossy(), SIZE.0, SIZE.1, pixels)?;
                }
                let json = JsonLine::start()
                    .str("kept", &dir.to_string_lossy())
                    .int("state_bytes", out.len())
                    .int("pictures", keep.len())
                    .finish();
                Ok((json, None))
            }
            Mode::Compare { state, picture, .. } => {
                let mut line = JsonLine::start();
                let mut why = Vec::new();
                line = match &state {
                    Some((frame, fields)) => {
                        let names: Vec<&str> = fields.iter().take(5).map(|f| f.0.as_str()).collect();
                        why.push(format!("the state differs from frame {frame} on ({})", names.join(", ")));
                        line.raw(
                            "state",
                            &JsonLine::start()
                                .int("frame", *frame)
                                .raw("fields", &changed_json(fields, MOST_FIELDS))
                                .finish(),
                        )
                    }
                    None => line.null("state"),
                };
                line = match &picture {
                    Some(p) => {
                        why.push(format!("the picture differs from frame {} on", p.frame));
                        let mut d = JsonLine::start().int("frame", p.frame).str("picture", &p.now);
                        d = match &p.shown {
                            Some((kept, changed, now, diff)) => d
                                .int("kept_frame", *kept)
                                .int("changed_pixels", *changed)
                                .str("kept_now", now)
                                .str("diff", diff),
                            // Looks the same again at every kept frame after it.
                            None => d.null("kept_frame"),
                        };
                        line.raw("picture", &d.finish())
                    }
                    None => line.null("picture"),
                };
                let failed = (!why.is_empty()).then(|| format!("check: {}", why.join("; ")));
                Ok((line.finish(), failed))
            }
        }
    }
}

/// Saves the new picture at `frame` and its red difference from the kept one
/// (in the temp folder): (frame, pixels that differ, new, difference).
fn show(dir: &Path, kept: &Path, frame: usize, pixels: &[u32]) -> Result<(usize, usize, String, String), String> {
    let was = lumel::png::load(&kept.to_string_lossy())?;
    if (was.width, was.height) != SIZE {
        return Err(format!(
            "{} is {}x{}, a check's pictures are {}x{}",
            kept.display(),
            was.width,
            was.height,
            SIZE.0,
            SIZE.1
        ));
    }
    let out = out_dir(dir)?;
    let now = out.join(format!("now-{frame:05}.png")).to_string_lossy().into_owned();
    let diff = out.join(format!("diff-{frame:05}.png")).to_string_lossy().into_owned();
    lumel::png::save(&now, SIZE.0, SIZE.1, pixels)?;
    lumel::png::save(&diff, SIZE.0, SIZE.1, &lumel::compare::highlight(&was.pixels, pixels, 0))?;
    let changed = lumel::compare::compare(&was.pixels, pixels, SIZE.0, 0).different;
    Ok((frame, changed, now, diff))
}
