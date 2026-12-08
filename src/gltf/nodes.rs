//! The node tree (glTF 2.0 §3.5): which scene to draw, and each mesh node's
//! transform from the model's origin. A node's local transform is its
//! column-major `matrix` or `T * R * S` from `translation`, `rotation` (a unit
//! quaternion x, y, z, w) and `scale` (§3.5.3), and a child's is its parent's
//! times its own. Hostile graphs are refused before walking: a node with two
//! parents, a scene root that has a parent, or a node that is its own
//! ancestor (§3.5.2 asks for disjoint strict trees), so the walk is a plain
//! loop over trees, no recursion, and visits each node once.

use super::fields::{list, numbers, Notes};
use super::json::Json;
use crate::math::Mat4;

/// One mesh to draw: its index in `meshes` and where it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub mesh: usize,
    pub node: usize,
    pub transform: Mat4,
}

/// Every mesh of the scene to draw, in depth-first order (children in file order).
pub fn placed(root: &Json, notes: &mut Notes) -> Result<Vec<Placed>, String> {
    let nodes = list(root, "nodes")?;
    let meshes = list(root, "meshes")?.len();
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut children: Vec<Vec<usize>> = Vec::with_capacity(nodes.len());
    for (n, node) in nodes.iter().enumerate() {
        let path = format!("nodes[{n}]");
        let mine = indices(node, "children", &path, nodes.len(), "node")?;
        for &c in &mine {
            if c == n || parent[c].is_some() {
                return Err(format!(
                    "{path}.children: node {c} already has a parent or is this node (§3.5.2: nodes form trees)"
                ));
            }
            parent[c] = Some(n);
        }
        children.push(mine);
    }
    let roots = scene_roots(root, nodes.len(), &parent, notes)?;
    // Every node has at most one parent and every root none, so a loop of
    // nodes can't be reached from a root: each walk is a tree.
    let mut out = Vec::new();
    let mut stack: Vec<(usize, Mat4)> = roots.iter().rev().map(|&r| (r, Mat4::IDENTITY)).collect();
    while let Some((n, above)) = stack.pop() {
        let path = format!("nodes[{n}]");
        let node = &nodes[n];
        let transform = above * local(node, &path)?;
        if let Some(mesh) = super::fields::index(node, "mesh", &path, meshes, "mesh")? {
            out.push(Placed { mesh, node: n, transform });
        }
        if node.get("skin").is_some() {
            notes.add("skins: skinned meshes are drawn in their rest pose".into());
        }
        if node.get("camera").is_some() {
            notes.add("cameras".into());
        }
        if node.get("weights").is_some() {
            notes.add("morph targets".into());
        }
        stack.extend(children[n].iter().rev().map(|&c| (c, transform)));
    }
    Ok(out)
}

/// The scene's root nodes: `scene`, else the first of `scenes`, else every
/// node without a parent.
fn scene_roots(root: &Json, count: usize, parent: &[Option<usize>], notes: &mut Notes) -> Result<Vec<usize>, String> {
    let scenes = list(root, "scenes")?;
    let chosen = match super::fields::index(root, "scene", "", scenes.len(), "scene")? {
        Some(s) => Some(s),
        None if scenes.is_empty() => None,
        None => {
            notes.add("no default scene: drew scene 0".into());
            Some(0)
        }
    };
    let Some(s) = chosen else {
        return Ok((0..count).filter(|&n| parent[n].is_none()).collect());
    };
    let path = format!("scenes[{s}]");
    let roots = indices(&scenes[s], "nodes", &path, count, "node")?;
    if let Some(&r) = roots.iter().find(|&&r| parent[r].is_some()) {
        return Err(format!("{path}.nodes: node {r} is a child of another node, not a root (§3.5.2)"));
    }
    Ok(roots)
}

/// A list of distinct indices under `key`.
fn indices(v: &Json, key: &str, path: &str, len: usize, what: &str) -> Result<Vec<usize>, String> {
    let Some(value) = v.get(key) else { return Ok(Vec::new()) };
    let items = value.items().ok_or(format!("{path}.{key}: must be an array"))?;
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let n = match item {
            Json::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n < len as f64 => *n as usize,
            _ => return Err(format!("{path}.{key}[{i}]: must be the index of one of the {len} {what}s")),
        };
        out.push(n);
    }
    // The schema's "uniqueItems": checked on a sorted copy (a long list stays fast).
    let mut sorted = out.clone();
    sorted.sort_unstable();
    if let Some(pair) = sorted.windows(2).find(|p| p[0] == p[1]) {
        return Err(format!("{path}.{key}: {what} {} is listed twice", pair[0]));
    }
    Ok(out)
}

/// A node's own transform (§3.5.3).
fn local(node: &Json, path: &str) -> Result<Mat4, String> {
    let trs = ["translation", "rotation", "scale"].iter().any(|k| node.get(k).is_some());
    if let Some(m) = numbers::<16>(node, "matrix", path)? {
        if trs {
            return Err(format!("{path}: has a matrix and translation, rotation or scale; only one way is allowed"));
        }
        // Column-major: element (row r, column c) is m[c * 4 + r].
        let rows: [[f32; 4]; 4] = std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r] as f32));
        let affine = rows[3] == [0.0, 0.0, 0.0, 1.0];
        if !affine || rows.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("{path}.matrix: must be finite with a last row of 0 0 0 1 (decomposable to TRS)"));
        }
        return Ok(Mat4 { m: rows });
    }
    let t = numbers::<3>(node, "translation", path)?.unwrap_or([0.0; 3]);
    let q = numbers::<4>(node, "rotation", path)?.unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let s = numbers::<3>(node, "scale", path)?.unwrap_or([1.0; 3]);
    let length = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if (length - 1.0).abs() > 0.01 {
        return Err(format!("{path}.rotation: must be a unit quaternion (its length is {length:.4})"));
    }
    let [x, y, z, w] = q.map(|v| (v / length) as f32);
    let [sx, sy, sz] = s.map(|v| v as f32);
    let rotation = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let scale = [sx, sy, sz];
    let m: [[f32; 4]; 4] = std::array::from_fn(|r| match r {
        3 => [0.0, 0.0, 0.0, 1.0],
        _ => std::array::from_fn(|c| if c == 3 { t[r] as f32 } else { rotation[r][c] * scale[c] }),
    });
    if m.iter().flatten().any(|v| !v.is_finite()) {
        return Err(format!("{path}: translation, rotation or scale is too big"));
    }
    Ok(Mat4 { m })
}
