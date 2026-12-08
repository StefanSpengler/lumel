//! What a model needs to move: its node tree with each node's rest
//! translation, rotation and scale ([`Rig`]), its animation clips
//! ([`Clip`]), and for each drawn part the bind-space vertices with up to
//! four palette entries and weights each ([`Skin`]). Plain data read from
//! the file (`skin.rs`, `clips.rs`); playing, blending and skinning it is
//! `crate::anim`'s job.
//!
//! A palette entry is a node and an offset matrix: a skin's joint with its
//! inverse bind matrix (glTF 2.0 §3.7.3), or a node whose plain mesh rides
//! it rigidly (offset identity, the mesh's vertices kept in the node's own
//! space). So a sword under a hand node and a skinned body move by the same
//! sum: `vertex = Σ weight · (global(node) · offset) · bind`.

use crate::math::{Mat4, Vec3};
use crate::mesh::Vertex;

/// A node's own translation, rotation (unit quaternion x, y, z, w) and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trs {
    pub t: [f32; 3],
    pub r: [f32; 4],
    pub s: [f32; 3],
}

impl Trs {
    pub const IDENTITY: Trs = Trs { t: [0.0; 3], r: [0.0, 0.0, 0.0, 1.0], s: [1.0; 3] };

    /// `T * R * S` (§3.5.3).
    pub fn matrix(&self) -> Mat4 {
        let [x, y, z, w] = self.r;
        let rotation = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
            [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
            [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
        ];
        let m: [[f32; 4]; 4] = std::array::from_fn(|r| match r {
            3 => [0.0, 0.0, 0.0, 1.0],
            _ => std::array::from_fn(|c| if c == 3 { self.t[r] } else { rotation[r][c] * self.s[c] }),
        });
        Mat4 { m }
    }
}

/// One node of the model's tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Its `name` in the file (bones are found by it), or "node N".
    pub name: String,
    pub parent: Option<u16>,
    /// Its rest pose.
    pub rest: Trs,
    /// A node written as a `matrix` (never animated, §3.11): used instead of `rest`.
    pub fixed: Option<Mat4>,
}

/// How a sampler goes from one key to the next (§3.11, Appendix C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    Step,
    Linear,
    /// Hermite curves: each key holds an in-tangent, the value, an out-tangent.
    Cubic,
}

/// Which part of a node a channel moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Path {
    Translation,
    Rotation,
    Scale,
}

impl Path {
    /// Numbers per value: 3, or 4 for a rotation.
    pub fn width(self) -> usize {
        if self == Path::Rotation {
            4
        } else {
            3
        }
    }
}

/// One node's translation, rotation or scale over time.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub node: u16,
    pub path: Path,
    pub interp: Interp,
    /// Key times in seconds, strictly increasing.
    pub times: Vec<f32>,
    /// `width` numbers per key (three times that for [`Interp::Cubic`]).
    pub values: Vec<f32>,
}

/// One animation of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    /// Its `name`, or "clip N".
    pub name: String,
    /// The last key time of any channel: how long it plays.
    pub length: f32,
    /// Sorted by (node, path); at most one per pair.
    pub channels: Vec<Channel>,
}

/// The node tree, its palette and its clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    pub nodes: Vec<Node>,
    /// Every node, parents before children.
    pub order: Vec<u16>,
    /// Palette entries: a node and the matrix applied before its global transform.
    pub palette: Vec<(u16, Mat4)>,
    pub clips: Vec<Clip>,
}

impl Rig {
    /// Each node's place in the model, for local transforms `local`.
    pub fn globals(&self, local: impl Fn(usize) -> Mat4) -> Vec<Mat4> {
        let mut out = vec![Mat4::IDENTITY; self.nodes.len()];
        for &n in &self.order {
            let n = n as usize;
            let own = local(n);
            out[n] = match self.nodes[n].parent {
                Some(p) => out[p as usize] * own,
                None => own,
            };
        }
        out
    }

    /// The rest pose's globals.
    pub fn rest_globals(&self) -> Vec<Mat4> {
        self.globals(|n| self.nodes[n].fixed.unwrap_or_else(|| self.nodes[n].rest.matrix()))
    }

    /// The node called `name` (exact, then any case).
    pub fn node(&self, name: &str) -> Option<usize> {
        let exact = self.nodes.iter().position(|n| n.name == name);
        exact.or_else(|| self.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)))
    }

    /// The clip called `name` (exact, then any case).
    pub fn clip(&self, name: &str) -> Option<usize> {
        let exact = self.clips.iter().position(|c| c.name == name);
        exact.or_else(|| self.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name)))
    }
}

/// One part's vertices in bind space, with their palette entries and weights.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    pub bind: Vec<Vertex>,
    pub joints: Vec<[u16; 4]>,
    /// Each vertex's four weights, summing to 1.
    pub weights: Vec<[f32; 4]>,
}

impl Skin {
    /// The vertices placed by palette matrices `palette` (linear blend
    /// skinning, §3.7.3): positions by the weighted matrix, normals by its
    /// 3x3 part, made unit again. `out` must hold as many vertices.
    pub fn place(&self, palette: &[Mat4], out: &mut [Vertex]) {
        assert_eq!(out.len(), self.bind.len(), "one output vertex per bind vertex");
        for (((v, j), w), o) in self.bind.iter().zip(&self.joints).zip(&self.weights).zip(out.iter_mut()) {
            let mut m = [[0.0f32; 4]; 3];
            for k in 0..4 {
                if w[k] == 0.0 {
                    continue;
                }
                let p = &palette[j[k] as usize].m;
                for (row, prow) in m.iter_mut().zip(p) {
                    for c in 0..4 {
                        row[c] += w[k] * prow[c];
                    }
                }
            }
            let (p, n) = (v.pos, v.normal);
            let at = |r: &[f32; 4]| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3];
            let turn = |r: &[f32; 4]| r[0] * n.x + r[1] * n.y + r[2] * n.z;
            let normal = Vec3::new(turn(&m[0]), turn(&m[1]), turn(&m[2])).normalize();
            o.pos = Vec3::new(at(&m[0]), at(&m[1]), at(&m[2]));
            o.normal = if normal.x.is_finite() && normal != Vec3::ZERO { normal } else { n };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trs_turns_then_scales_then_moves_and_globals_chain_parents() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let trs = Trs { t: [1.0, 0.0, 0.0], r: [0.0, half, 0.0, half], s: [2.0; 3] };
        let p = trs.matrix().transform_point(Vec3::new(1.0, 0.0, 0.0));
        assert!((p - Vec3::new(1.0, 0.0, -2.0)).length() < 1e-5, "{p:?}");
        let node = |parent, x| Node {
            name: String::new(),
            parent,
            rest: Trs { t: [x, 0.0, 0.0], ..Trs::IDENTITY },
            fixed: None,
        };
        let rig =
            Rig { nodes: vec![node(None, 1.0), node(Some(0), 2.0)], order: vec![0, 1], palette: vec![], clips: vec![] };
        assert_eq!(rig.rest_globals()[1].transform_point(Vec3::ZERO), Vec3::new(3.0, 0.0, 0.0));
    }

    #[test]
    fn a_vertex_moves_by_its_weighted_joints() {
        let v = Vertex { pos: Vec3::new(0.0, 1.0, 0.0), normal: Vec3::UP };
        let skin = Skin { bind: vec![v], joints: vec![[0, 1, 0, 0]], weights: vec![[0.25, 0.75, 0.0, 0.0]] };
        let palette = [Mat4::IDENTITY, Mat4::translation(Vec3::new(4.0, 0.0, 0.0))];
        let mut out = [v];
        skin.place(&palette, &mut out);
        assert_eq!(out[0].pos, Vec3::new(3.0, 1.0, 0.0));
        assert_eq!(out[0].normal, Vec3::UP);
    }
}
