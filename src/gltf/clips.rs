//! Animations (glTF 2.0 §3.11) into [`Clip`]s: each channel's node and
//! path, and its sampler's key times and values. Checked as the spec asks:
//! times are floats, at least one, strictly increasing and not negative;
//! a sampler holds one value per key (three for CUBICSPLINE: in-tangent,
//! value, out-tangent); a node is moved by at most one channel per path in
//! one animation, and never one written as a `matrix`. Rotations are made
//! unit as they are read. `weights` (morph targets) and channels without a
//! node are read past with a note. Every number goes through one
//! [`super::accessor::Reads`], so all clips together stay under its cap.

use super::accessor::{Allow, Reads};
use super::fields::{index, list, object, string, Notes};
use super::json::Json;
use super::rig::{Channel, Clip, Interp, Path, Rig};

/// The most channels all clips of a model may have together.
pub const MAX_CHANNELS: usize = 1 << 16;
/// The most key times and values all clips may hold together (256 MiB of floats).
pub const MAX_NUMBERS: usize = 1 << 26;

/// Every animation of the file as a clip of `rig`'s nodes.
pub fn clips(root: &Json, reads: &mut Reads, rig: &Rig, notes: &mut Notes) -> Result<Vec<Clip>, String> {
    let animations = list(root, "animations")?;
    let accessors = list(root, "accessors")?.len();
    let mut out = Vec::with_capacity(animations.len());
    let (mut total, mut numbers) = (0usize, 0f64);
    for (a, animation) in animations.iter().enumerate() {
        let path = format!("animations[{a}]");
        let name = string(animation, "name", &path)?.map_or_else(|| format!("clip {a}"), str::to_string);
        let samplers = animation.get("samplers").and_then(Json::items).unwrap_or(&[]);
        let channels = animation.get("channels").and_then(Json::items).unwrap_or(&[]);
        total = total.saturating_add(channels.len());
        if total > MAX_CHANNELS {
            return Err(format!("{path}.channels: the model has more than {MAX_CHANNELS} animation channels"));
        }
        let mut clip = Clip { name, length: 0.0, channels: Vec::with_capacity(channels.len()) };
        for (c, channel) in channels.iter().enumerate() {
            let cpath = format!("{path}.channels[{c}]");
            let target = object(channel, "target", &cpath)?.ok_or(format!("{cpath}.target: is missing"))?;
            let tpath = format!("{cpath}.target");
            let Some(node) = index(target, "node", &tpath, rig.nodes.len(), "node")? else {
                notes.add("animation channels without a node".into());
                continue;
            };
            let p = match string(target, "path", &tpath)? {
                Some("translation") => Path::Translation,
                Some("rotation") => Path::Rotation,
                Some("scale") => Path::Scale,
                Some("weights") => {
                    notes.add("morph target animation".into());
                    continue;
                }
                Some(other) => return Err(format!("{tpath}.path: '{other}' is not a glTF animation path")),
                None => return Err(format!("{tpath}.path: is missing")),
            };
            if rig.nodes[node].fixed.is_some() {
                return Err(format!(
                    "{tpath}.node: node {node} is written as a matrix, which can't be animated (§3.11)"
                ));
            }
            let s = index(channel, "sampler", &cpath, samplers.len(), "sampler")?
                .ok_or(format!("{cpath}.sampler: is missing"))?;
            let spath = format!("{path}.samplers[{s}]");
            let sampler = &samplers[s];
            let interp = match string(sampler, "interpolation", &spath)?.unwrap_or("LINEAR") {
                "LINEAR" => Interp::Linear,
                "STEP" => Interp::Step,
                "CUBICSPLINE" => Interp::Cubic,
                other => return Err(format!("{spath}.interpolation: '{other}' is not LINEAR, STEP or CUBICSPLINE")),
            };
            let input =
                index(sampler, "input", &spath, accessors, "accessor")?.ok_or(format!("{spath}.input: is missing"))?;
            let output = index(sampler, "output", &spath, accessors, "accessor")?
                .ok_or(format!("{spath}.output: is missing"))?;
            let times = reads.get(input, &[("SCALAR", 1)], Allow::Float)?;
            if times.first().is_some_and(|&t| t < 0.0) {
                return Err(format!("accessors[{input}]: key times must not be negative"));
            }
            if let Some(k) = times.windows(2).position(|w| w[1] <= w[0]) {
                return Err(format!("accessors[{input}]: key time {} is not above the one before it", k + 1));
            }
            let width = p.width();
            // Accessors are decoded once, but each channel keeps its own copy: count those too.
            let count = |a: usize| match list(root, "accessors").ok().and_then(|l| l[a].get("count")) {
                Some(Json::Num(n)) => Some(*n),
                _ => None,
            };
            let copied = count(input).unwrap_or(0.0) + count(output).unwrap_or(0.0) * width as f64;
            numbers += copied;
            if numbers > MAX_NUMBERS as f64 {
                return Err(format!("{cpath}: the model's clips hold more than {MAX_NUMBERS} numbers"));
            }
            let shape = if width == 4 { ("VEC4", 4) } else { ("VEC3", 3) };
            let mut values = reads.get(output, &[shape], Allow::Any)?.to_vec();
            let per_key = if interp == Interp::Cubic { 3 } else { 1 };
            if values.len() != times.len() * width * per_key {
                return Err(format!(
                    "{spath}.output: has {} values, {interp:?} with {} keys needs {}",
                    values.len() / width,
                    times.len(),
                    times.len() * per_key
                ));
            }
            if p == Path::Rotation {
                // Values, not tangents, are turns (the middle of each cubic triple).
                for (k, q) in values.chunks_exact_mut(4).enumerate() {
                    if per_key == 3 && k % 3 != 1 {
                        continue;
                    }
                    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                    if len.is_nan() || len <= 1e-6 {
                        return Err(format!("accessors[{output}]: rotation {k} is all zeros, not a turn"));
                    }
                    q.iter_mut().for_each(|v| *v /= len);
                }
            }
            if clip.channels.iter().any(|ch| (ch.node as usize, ch.path) == (node, p)) {
                return Err(format!("{cpath}: node {node}'s {p:?} already has a channel in this animation (§3.11)"));
            }
            clip.length = clip.length.max(*times.last().expect("an accessor has at least one element"));
            clip.channels.push(Channel { node: node as u16, path: p, interp, times: times.to_vec(), values });
        }
        clip.channels.sort_by_key(|ch| (ch.node, ch.path));
        out.push(clip);
    }
    Ok(out)
}
