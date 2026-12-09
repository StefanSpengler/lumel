//! Clip values, read and set by name (`get_clip`, `set_clip`, `clip` lines):
//! `weight` 0 to 1 and `speed` -100 to 100 blend over seconds with an ease,
//! `time` (0 to the clip's length) and `loop` switch at once, `length` is
//! read-only. Every mistake names what there is instead.

use super::{Game, ObjectId};
use crate::anim::ClipState;
use crate::control::command::Ease;

/// A clip value by its script and scene-file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipValue {
    Weight,
    Speed,
    Time,
    Loop,
    Length,
}

impl ClipValue {
    pub const ALL: [ClipValue; 5] =
        [ClipValue::Weight, ClipValue::Speed, ClipValue::Time, ClipValue::Loop, ClipValue::Length];

    pub fn name(self) -> &'static str {
        match self {
            ClipValue::Weight => "weight",
            ClipValue::Speed => "speed",
            ClipValue::Time => "time",
            ClipValue::Loop => "loop",
            ClipValue::Length => "length",
        }
    }

    pub fn from_name(name: &str) -> Option<ClipValue> {
        ClipValue::ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(name))
    }
}

impl Game {
    /// The clip called `clip` on `rig`, or an error naming the ones there are.
    fn clip_index(rig: &crate::gltf::Rig, clip: &str, object: &str) -> Result<usize, String> {
        rig.clip(clip).ok_or_else(|| {
            let names: Vec<&str> = rig.clips.iter().map(|c| c.name.as_str()).collect();
            format!(
                "'{object}' has no clip '{clip}'; it has: {}",
                if names.is_empty() { "none".into() } else { names.join(", ") }
            )
        })
    }

    /// Clip value `which` of clip `clip` on `id` now (`loop`: 1 on, 0 off).
    pub fn clip_value(&self, id: ObjectId, clip: &str, which: ClipValue) -> Result<f32, String> {
        let rig = self.rig(id)?;
        let t = self.get(id).expect("found by rig");
        let i = Game::clip_index(&rig, clip, &t.name)?;
        let state = t.anim.as_ref().map_or(ClipState::default(), |a| a.player.clips[i].clone());
        Ok(match which {
            ClipValue::Weight => state.weight,
            ClipValue::Speed => state.speed,
            ClipValue::Time => state.time,
            ClipValue::Loop => state.looping as u8 as f32,
            ClipValue::Length => rig.clips[i].length,
        })
    }

    /// Sets clip value `which` of `clip` on `id`, over `seconds` with `ease` for weight and speed.
    pub fn set_clip(
        &mut self,
        id: ObjectId,
        clip: &str,
        which: ClipValue,
        value: f32,
        seconds: f32,
        ease: Ease,
    ) -> Result<(), String> {
        let name = self.get(id).map(|t| t.name.clone()).unwrap_or_default();
        let (a, rig) = self.player_of(id)?;
        let i = Game::clip_index(&rig, clip, &name)?;
        let length = rig.clips[i].length;
        let steps = (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64;
        let range = |lo: f32, hi: f32| match value.is_finite() && (lo..=hi).contains(&value) {
            true => Ok(()),
            false => Err(format!("clip {} must be from {lo} to {hi}, not {value}", which.name())),
        };
        let instant = |what: &str| match steps {
            0 => Ok(()),
            _ => Err(format!("clip {what} changes at once, so it takes no seconds")),
        };
        match which {
            ClipValue::Weight | ClipValue::Speed => {
                let (blended, (lo, hi)) = match which {
                    ClipValue::Weight => (0, (0.0, 1.0)),
                    _ => (1, (-100.0, 100.0)),
                };
                range(lo, hi)?;
                let state = &mut a.player.clips[i];
                let number = if blended == 0 { &mut state.weight } else { &mut state.speed };
                let from = *number;
                if !self.clip_ramp((id, i, blended), (from, value), seconds, ease) {
                    // Set now: `clip_ramp` ended any blend of it first.
                    let (a, _) = self.player_of(id)?;
                    let state = &mut a.player.clips[i];
                    *(if blended == 0 { &mut state.weight } else { &mut state.speed }) = value;
                }
            }
            ClipValue::Time => {
                range(0.0, length)?;
                instant("time")?;
                a.player.clips[i].time = value;
            }
            ClipValue::Loop => {
                instant("loop")?;
                a.player.clips[i].looping = value != 0.0;
            }
            ClipValue::Length => return Err("clip length is read-only (it is how long the clip is)".into()),
        }
        Ok(())
    }
}

/// The clip value a script calls `value`, or the message listing them.
fn clip_value_named(value: &str) -> Result<ClipValue, String> {
    ClipValue::from_name(value).ok_or_else(|| {
        let names: Vec<&str> = ClipValue::ALL.iter().map(|v| v.name()).collect();
        format!("clips have no value {value} (values: {})", names.join(", "))
    })
}

/// `get_clip(OBJECT, CLIP, VALUE)`: `loop` as a bool, the rest numbers.
pub(super) fn script_clip(game: &Game, id: ObjectId, clip: &str, value: &str) -> Result<crate::script::Value, String> {
    let which = clip_value_named(value)?;
    let v = game.clip_value(id, clip, which)?;
    Ok(match which {
        ClipValue::Loop => crate::script::Value::Bool(v != 0.0),
        _ => crate::script::Value::Num(v as f64),
    })
}

/// `set_clip(OBJECT, CLIP, VALUE, X, SECONDS, EASE)`.
pub(super) fn script_set_clip(
    game: &mut Game,
    id: ObjectId,
    clip: &str,
    value: &str,
    to: &crate::script::Value,
    seconds: f64,
    ease: &str,
) -> Result<(), String> {
    use crate::script::Value as V;
    let which = clip_value_named(value)?;
    let e = Ease::from_name(ease).ok_or_else(|| format!("no ease called {ease} (eases: linear, in, out, in-out)"))?;
    let x = match (which, to) {
        (ClipValue::Loop, V::Bool(on)) => *on as u8 as f32,
        (ClipValue::Loop, v) => return Err(format!("clip loop takes a bool, not a {}", v.ty().name())),
        (_, V::Num(n)) => *n as f32,
        (_, v) => return Err(format!("clip {} takes a number, not a {}", which.name(), v.ty().name())),
    };
    game.set_clip(id, clip, which, x, seconds as f32, e)
}
