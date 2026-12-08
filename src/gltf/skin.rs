//! Reading a model's rig (glTF 2.0 §3.5, §3.7.3): every node with its name,
//! parent and rest translation, rotation and scale, and the palette that
//! moves the vertices. Only a file with `skins` or `animations` gets a rig;
//! any other keeps its node transforms baked in (`primitives.rs`), exactly
//! as before rigs existed.
//!
//! The palette holds, in order, each skin's joints with their inverse bind
//! matrices (identity when the skin has none), then one entry per mesh node
//! without a skin, so its plain mesh rides its node rigidly. The skinned
//! mesh node's own transform is ignored (§3.7.3: only the joints place a
//! skinned mesh). Hostile files: at most [`MAX_NODES`] nodes and
//! [`MAX_PALETTE`] entries, every index checked, a node loop never walked
//! (nodes outside the trees from parentless nodes stay at the origin).

use super::accessor::Allow;
use super::data::Data;
use super::fields::{index, list, numbers, string, uint};
use super::json::Json;
use super::rig::{Node, Rig, Trs};
use crate::math::Mat4;
use std::rc::Rc;

/// The most nodes a rigged model may have.
pub const MAX_NODES: usize = 1 << 15;
/// The most palette entries (joints of every skin, then rigid mesh nodes).
pub const MAX_PALETTE: usize = 1 << 15;

/// How a mesh node's vertices are bound to the palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Binding {
    /// Rides palette entry `.0` with weight 1.
    Rigid(u16),
    /// Skinned: `JOINTS_0` index `j` is palette entry `base + j`, `j < count`.
    Skinned { base: u16, count: u16 },
}

/// Whether the file moves (has skins or animations), so it gets a rig.
pub fn rigged(root: &Json) -> Result<bool, String> {
    Ok(!list(root, "skins")?.is_empty() || !list(root, "animations")?.is_empty())
}

/// The rig (without clips) and each node's binding (`None`: no mesh).
pub fn rig(root: &Json, data: &Data) -> Result<(Rig, Vec<Option<Binding>>), String> {
    let nodes = list(root, "nodes")?;
    if nodes.len() > MAX_NODES {
        return Err(format!("nodes: {} is more than the {MAX_NODES} a moving model may have", nodes.len()));
    }
    let mut parent: Vec<Option<u16>> = vec![None; nodes.len()];
    for (n, node) in nodes.iter().enumerate() {
        // `nodes::placed` has checked these: indices in range, one parent each.
        for c in node.get("children").and_then(Json::items).unwrap_or(&[]) {
            if let Json::Num(c) = c {
                parent[*c as usize] = Some(n as u16);
            }
        }
    }
    let mut rig_nodes = Vec::with_capacity(nodes.len());
    for (n, node) in nodes.iter().enumerate() {
        let path = format!("nodes[{n}]");
        let name = string(node, "name", &path)?.map_or_else(|| format!("node {n}"), str::to_string);
        let fixed = numbers::<16>(node, "matrix", &path)?
            .map(|m| Mat4 { m: std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r] as f32)) });
        rig_nodes.push(Node { name, parent: parent[n], rest: trs(node, &path)?, fixed });
    }
    // Parents before children: a walk down from every parentless node.
    let mut order: Vec<u16> = (0..nodes.len() as u16).filter(|&n| parent[n as usize].is_none()).collect();
    let mut i = 0;
    while i < order.len() {
        let n = order[i] as usize;
        for c in nodes[n].get("children").and_then(Json::items).unwrap_or(&[]) {
            if let Json::Num(c) = c {
                order.push(*c as u16);
            }
        }
        i += 1;
    }
    let mut palette: Vec<(u16, Mat4)> = Vec::new();
    let mut skins: Vec<(u16, u16)> = Vec::new();
    let mut reads = super::accessor::Reads::new(root, data);
    for (s, skin) in list(root, "skins")?.iter().enumerate() {
        let path = format!("skins[{s}]");
        let joints = joint_list(skin, &path, nodes.len())?;
        if palette.len() + joints.len() > MAX_PALETTE {
            return Err(format!("{path}.joints: the model has more than {MAX_PALETTE} joints"));
        }
        let accessors = list(root, "accessors")?.len();
        let inverse = match index(skin, "inverseBindMatrices", &path, accessors, "accessor")? {
            Some(a) => {
                let count = uint(&list(root, "accessors")?[a], "count", &format!("accessors[{a}]"))?;
                if count.is_some_and(|c| c > MAX_PALETTE as u64) {
                    return Err(format!(
                        "accessors[{a}].count: an inverseBindMatrices accessor holds at most {MAX_PALETTE}"
                    ));
                }
                // Through `reads`: skins sharing one accessor decode it once, and it counts to the cap.
                let m = reads.get(a, &[("MAT4", 16)], Allow::Float)?;
                if m.len() / 16 < joints.len() {
                    return Err(format!("{path}.inverseBindMatrices: has fewer matrices than the skin has joints"));
                }
                m.chunks_exact(16)
                    .take(joints.len())
                    .map(|m| Mat4 { m: std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r])) })
                    .collect()
            }
            None => vec![Mat4::IDENTITY; joints.len()],
        };
        skins.push((palette.len() as u16, joints.len() as u16));
        palette.extend(joints.iter().zip(inverse).map(|(&j, m)| (j as u16, m)));
    }
    let mut bindings = vec![None; nodes.len()];
    for (n, node) in nodes.iter().enumerate() {
        if node.get("mesh").is_none() {
            continue;
        }
        let path = format!("nodes[{n}]");
        bindings[n] = Some(match index(node, "skin", &path, skins.len(), "skin")? {
            Some(s) => Binding::Skinned { base: skins[s].0, count: skins[s].1 },
            None => {
                if palette.len() >= MAX_PALETTE {
                    return Err(format!("{path}: the model has more than {MAX_PALETTE} moving parts"));
                }
                palette.push((n as u16, Mat4::IDENTITY));
                Binding::Rigid(palette.len() as u16 - 1)
            }
        });
    }
    Ok((Rig { nodes: rig_nodes, order, palette, clips: Vec::new() }, bindings))
}

/// A skin's `joints`: distinct node indices, at least one.
fn joint_list(skin: &Json, path: &str, nodes: usize) -> Result<Vec<usize>, String> {
    let items = skin.get("joints").and_then(Json::items).filter(|j| !j.is_empty());
    let items = items.ok_or(format!("{path}.joints: must be a non-empty array of node indices"))?;
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        match item {
            Json::Num(n) if *n >= 0.0 && n.fract() == 0.0 && (*n as usize) < nodes => out.push(*n as usize),
            _ => return Err(format!("{path}.joints[{i}]: must be the index of one of the {nodes} nodes")),
        }
    }
    Ok(out)
}

/// A node's rest translation, rotation (made unit) and scale.
fn trs(node: &Json, path: &str) -> Result<Trs, String> {
    let f = |v: [f64; 3]| v.map(|x| x as f32);
    let t = numbers::<3>(node, "translation", path)?.map_or([0.0; 3], f);
    let s = numbers::<3>(node, "scale", path)?.map_or([1.0; 3], f);
    let q = numbers::<4>(node, "rotation", path)?.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    // `nodes::placed` has checked the length is within 1% of 1.
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(f64::MIN_POSITIVE);
    Ok(Trs { t, r: q.map(|v| (v / length) as f32), s })
}

/// Decodes accessor `i` (`accessor::Reads`, which caps the total).
pub type Read<'a> = dyn FnMut(usize, &[(&str, usize)], Allow) -> Result<Rc<Vec<f32>>, String> + 'a;

/// Each vertex's four palette entries and their weights.
pub type Weights = (Vec<[u16; 4]>, Vec<[f32; 4]>);

/// One primitive's `JOINTS_0` and `WEIGHTS_0` as palette entries and weights
/// summing to 1 (all four zero: the first joint, whole). `count` vertices.
pub fn weights(
    accessors: usize,
    read: &mut Read,
    attributes: &Json,
    path: &str,
    count: usize,
    (base, joints): (u16, u16),
) -> Result<Weights, String> {
    let attr = |name: &str| {
        index(attributes, name, path, accessors, "accessor")?
            .ok_or(format!("{path}.{name}: is missing (a skinned mesh needs JOINTS_0 and WEIGHTS_0)"))
    };
    let j = read(attr("JOINTS_0")?, &[("VEC4", 4)], Allow::Any)?;
    let w = read(attr("WEIGHTS_0")?, &[("VEC4", 4)], Allow::FloatOrUnorm)?;
    if j.len() / 4 != count || w.len() / 4 != count {
        return Err(format!("{path}: JOINTS_0 and WEIGHTS_0 must have one element per vertex ({count})"));
    }
    let mut out_j = Vec::with_capacity(count);
    let mut out_w = Vec::with_capacity(count);
    for (v, (j, w)) in j.chunks_exact(4).zip(w.chunks_exact(4)).enumerate() {
        let mut jj = [base; 4];
        for k in 0..4 {
            if j[k] < 0.0 || j[k].fract() != 0.0 || j[k] >= joints as f32 {
                return Err(format!("{path}.JOINTS_0: vertex {v} names joint {}, the skin has {joints}", j[k]));
            }
            jj[k] = base + j[k] as u16;
        }
        let sum: f32 = w.iter().map(|x| x.max(0.0)).sum();
        let ww: [f32; 4] = match sum > 0.0 {
            true => std::array::from_fn(|k| w[k].max(0.0) / sum),
            false => [1.0, 0.0, 0.0, 0.0],
        };
        out_j.push(jj);
        out_w.push(ww);
    }
    Ok((out_j, out_w))
}

/// Whether a primitive has more than four influences (a second set), which Lumel leaves out.
pub fn extra_sets(attributes: &Json) -> bool {
    attributes.get("JOINTS_1").is_some() || attributes.get("WEIGHTS_1").is_some()
}
