//! The example figure `scenes/models/figure.gltf`, made in code so it is
//! free to ship and can be made again: a 1.8 m person of tubes on a
//! 16-node skeleton (hips, spine, head, arms with hands, legs with feet),
//! skinned with smooth weights where tubes meet, three materials, and three
//! clips: `idle` (breathing, LINEAR), `walk` (a 1 s in-place stride, LINEAR)
//! and `wave` (the right arm up and waving, CUBICSPLINE). The test
//! `the_figure_file_is_made_by_this_code` (`rig_tests.rs`) pins the file;
//! `UPDATE_PICTURES=1` writes it again.

use super::writer::{f32_bytes, Writer};

/// (name, parent, head position in the model at rest).
pub const BONES: [(&str, Option<usize>, [f32; 3]); 16] = [
    ("hips", None, [0.0, 0.95, 0.0]),
    ("spine", Some(0), [0.0, 1.2, 0.0]),
    ("head", Some(1), [0.0, 1.55, 0.0]),
    ("upper_arm.L", Some(1), [0.22, 1.47, 0.0]),
    ("lower_arm.L", Some(3), [0.22, 1.17, 0.0]),
    ("hand.L", Some(4), [0.22, 0.9, 0.0]),
    ("upper_arm.R", Some(1), [-0.22, 1.47, 0.0]),
    ("lower_arm.R", Some(6), [-0.22, 1.17, 0.0]),
    ("hand.R", Some(7), [-0.22, 0.9, 0.0]),
    ("upper_leg.L", Some(0), [0.1, 0.92, 0.0]),
    ("lower_leg.L", Some(9), [0.1, 0.5, 0.0]),
    ("foot.L", Some(10), [0.1, 0.08, 0.0]),
    ("upper_leg.R", Some(0), [-0.1, 0.92, 0.0]),
    ("lower_leg.R", Some(12), [-0.1, 0.5, 0.0]),
    ("foot.R", Some(13), [-0.1, 0.08, 0.0]),
    ("tip", Some(2), [0.0, 1.8, 0.0]),
];

/// One tube: its bone, from and to (at rest), the radius at each end, its
/// material, and the bones its two ends blend into.
struct Tube {
    bone: usize,
    a: [f32; 3],
    b: [f32; 3],
    radius: (f32, f32),
    material: usize,
    blend: (Option<usize>, Option<usize>),
}

fn tubes() -> Vec<Tube> {
    let at = |b: usize| BONES[b].2;
    let tube = |bone, a, b, radius, material, blend| Tube { bone, a, b, radius, material, blend };
    let mut out = vec![
        tube(0, [0.0, 0.86, 0.0], at(1), (0.15, 0.14), 1, (None, Some(1))),
        tube(1, at(1), [0.0, 1.5, 0.0], (0.14, 0.17), 1, (Some(0), None)),
        tube(2, [0.0, 1.5, 0.0], at(15), (0.07, 0.11), 0, (Some(1), None)),
    ];
    for (upper, lower, hand) in [(3, 4, 5), (6, 7, 8)] {
        out.push(tube(upper, at(upper), at(lower), (0.055, 0.05), 1, (Some(1), Some(lower))));
        out.push(tube(lower, at(lower), at(hand), (0.05, 0.042), 1, (Some(upper), Some(hand))));
        let h = at(hand);
        out.push(tube(hand, h, [h[0], h[1] - 0.14, h[2]], (0.045, 0.035), 0, (Some(lower), None)));
    }
    for (upper, lower, foot) in [(9, 10, 11), (12, 13, 14)] {
        out.push(tube(upper, at(upper), at(lower), (0.08, 0.065), 2, (Some(0), Some(lower))));
        out.push(tube(lower, at(lower), at(foot), (0.065, 0.05), 2, (Some(upper), Some(foot))));
        let f = at(foot);
        out.push(tube(foot, [f[0], 0.045, -0.05], [f[0], 0.045, 0.2], (0.045, 0.04), 2, (Some(lower), None)));
    }
    out
}

/// Rings along a tube and the sides of each ring.
const RINGS: usize = 7;
const SIDES: usize = 10;

/// One material's vertices (position, normal, joints, weights) and indices.
#[derive(Default)]
struct Piece {
    p: Vec<f32>,
    n: Vec<f32>,
    j: Vec<u8>,
    w: Vec<f32>,
    i: Vec<u16>,
}

impl Piece {
    /// A vertex `f` of the way along `t`. Its end bones take up to half near
    /// the ends, so two tubes meeting at a joint give their touching rings the
    /// same weights in the same order and the seam stays closed when it bends.
    fn vertex(&mut self, t: &Tube, p: [f32; 3], n: [f32; 3], f: f32) -> u16 {
        self.p.extend_from_slice(&p);
        self.n.extend_from_slice(&n);
        let mut ws: Vec<(usize, f32)> = vec![(t.bone, 1.0)];
        if let Some(b) = t.blend.0.filter(|_| f < 0.4) {
            ws.push((b, (0.4 - f) / 0.4));
        }
        if let Some(b) = t.blend.1.filter(|_| f > 0.6) {
            ws.push((b, 1.0 - (1.0 - f) / 0.4)); // exactly 1 at the end
        }
        ws.sort_by_key(|w| w.0);
        let total: f32 = ws.iter().map(|w| w.1).sum();
        for k in 0..4 {
            let (j, w) = ws.get(k).map_or((0, 0.0), |&(j, w)| (j as u8, w / total));
            self.j.push(j);
            self.w.push(w);
        }
        (self.p.len() / 3 - 1) as u16
    }

    fn tube(&mut self, t: &Tube) {
        let axis: [f32; 3] = std::array::from_fn(|k| t.b[k] - t.a[k]);
        let len = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        let d = axis.map(|v| v / len);
        let cross = |u: [f32; 3], v: [f32; 3]| {
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        let side = if d[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let e1 = cross(d, side);
        let l1 = e1.iter().map(|v| v * v).sum::<f32>().sqrt();
        let e1 = e1.map(|v| v / l1);
        let e2 = cross(d, e1); // (e1, e2, d) turn counter-clockwise about d
        let around = |s: usize| {
            let (sn, cs) = (s as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
            std::array::from_fn::<f32, 3, _>(|k| e1[k] * cs + e2[k] * sn)
        };
        let mut rings = Vec::new();
        for r in 0..RINGS {
            let f = r as f32 / (RINGS - 1) as f32;
            // The ends exactly, so touching rings of two tubes match bit for bit.
            let (radius, c) = match r {
                0 => (t.radius.0, t.a),
                _ if r == RINGS - 1 => (t.radius.1, t.b),
                _ => (t.radius.0 + (t.radius.1 - t.radius.0) * f, std::array::from_fn(|k| t.a[k] + axis[k] * f)),
            };
            let first = self.p.len() / 3;
            for s in 0..SIDES {
                let n = around(s);
                self.vertex(t, std::array::from_fn(|k| c[k] + n[k] * radius), n, f);
            }
            rings.push(first as u16);
        }
        for r in 0..RINGS - 1 {
            for s in 0..SIDES as u16 {
                let at = |r: usize, s: u16| rings[r] + s % SIDES as u16;
                let (p, q, u, v) = (at(r, s), at(r, s + 1), at(r + 1, s), at(r + 1, s + 1));
                self.i.extend_from_slice(&[p, q, v, p, v, u]);
            }
        }
        // Flat end caps, wound counter-clockwise seen from outside (along `n`).
        for (end, f, radius, sign) in [(t.a, 0.0, t.radius.0, -1.0), (t.b, 1.0, t.radius.1, 1.0)] {
            let n = d.map(|v| v * sign);
            let centre = self.vertex(t, end, n, f);
            for s in 0..SIDES {
                let o = around(s);
                self.vertex(t, std::array::from_fn(|k| end[k] + o[k] * radius), n, f);
            }
            for s in 0..SIDES as u16 {
                let (p, q) = (centre + 1 + s, centre + 1 + (s + 1) % SIDES as u16);
                self.i.extend_from_slice(&if sign < 0.0 { [centre, q, p] } else { [centre, p, q] });
            }
        }
    }
}

/// A rotation of `degrees` about the unit axis `axis`, as x, y, z, w.
fn turn(axis: [f32; 3], degrees: f32) -> [f32; 4] {
    let (s, c) = (degrees.to_radians() * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

/// A LINEAR channel of rotations about `axis` (degrees at each key time).
fn swing(
    w: &mut Writer,
    samplers: &mut Vec<String>,
    channels: &mut Vec<String>,
    node: usize,
    axis: [f32; 3],
    keys: &[(f32, f32)],
) {
    let times: Vec<f32> = keys.iter().map(|k| k.0).collect();
    let values: Vec<f32> = keys.iter().flat_map(|k| turn(axis, k.1)).collect();
    let (input, output) = (w.floats(&times, "SCALAR"), w.floats(&values, "VEC4"));
    samplers.push(format!(r#"{{"input":{input},"output":{output}}}"#));
    channels.push(format!(r#"{{"sampler":{},"target":{{"node":{node},"path":"rotation"}}}}"#, samplers.len() - 1));
}

/// The figure as a .gltf with its buffer inside.
pub fn figure() -> Vec<u8> {
    let mut w = Writer::default();
    let mut pieces: Vec<Piece> = (0..3).map(|_| Piece::default()).collect();
    for t in tubes() {
        pieces[t.material].tube(&t);
    }
    let mut primitives = Vec::new();
    for (m, piece) in pieces.iter().enumerate() {
        let (pos, normal, weights) =
            (w.floats(&piece.p, "VEC3"), w.floats(&piece.n, "VEC3"), w.floats(&piece.w, "VEC4"));
        let view = w.view(&piece.j, None);
        let joints = w.accessor(&format!(
            r#""bufferView":{view},"componentType":5121,"count":{},"type":"VEC4""#,
            piece.j.len() / 4
        ));
        let indices = w.indices(&piece.i);
        primitives.push(format!(
            r#"{{"attributes":{{"POSITION":{pos},"NORMAL":{normal},"JOINTS_0":{joints},"WEIGHTS_0":{weights}}},"indices":{indices},"material":{m}}}"#
        ));
    }
    let mesh = w.mesh(&primitives);
    for (color, rough) in [([0.86, 0.66, 0.52], 0.6), ([0.2, 0.42, 0.75], 0.8), ([0.16, 0.16, 0.2], 0.9)] {
        w.material(&format!(
            r#""pbrMetallicRoughness":{{"baseColorFactor":[{},{},{},1],"metallicFactor":0,"roughnessFactor":{rough}}}"#,
            color[0], color[1], color[2]
        ));
    }
    // Bones: translations relative to the parent; the inverse binds undo each rest place.
    for (b, (name, parent, at)) in BONES.iter().enumerate() {
        let from = parent.map_or([0.0; 3], |p| BONES[p].2);
        let t: [f32; 3] = std::array::from_fn(|k| at[k] - from[k]);
        let children: Vec<String> =
            (0..BONES.len()).filter(|&c| BONES[c].1 == Some(b)).map(|c| c.to_string()).collect();
        let children =
            if children.is_empty() { String::new() } else { format!(r#","children":[{}]"#, children.join(",")) };
        w.node(&format!(r#""name":"{name}","translation":[{},{},{}]{children}"#, t[0], t[1], t[2]));
    }
    let body = w.node(&format!(r#""name":"body","mesh":{mesh},"skin":0"#));
    let inverse: Vec<f32> = BONES
        .iter()
        .flat_map(|(_, _, at)| {
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -at[0], -at[1], -at[2], 1.0]
        })
        .collect();
    let view = w.view(&f32_bytes(&inverse), None);
    let ibm = w.accessor(&format!(r#""bufferView":{view},"componentType":5126,"count":{},"type":"MAT4""#, BONES.len()));
    let joints: Vec<String> = (0..BONES.len()).map(|j| j.to_string()).collect();
    w.roots = vec![0, body];
    let animations = [idle(&mut w), walk(&mut w), wave(&mut w)].join(",");
    w.extra.push(format!(r#""skins":[{{"joints":[{}],"inverseBindMatrices":{ibm},"skeleton":0}}]"#, joints.join(",")));
    w.extra.push(format!(r#""animations":[{animations}]"#));
    w.gltf_embedded()
}

const X: [f32; 3] = [1.0, 0.0, 0.0];
const Z: [f32; 3] = [0.0, 0.0, 1.0];

/// Breathing: the spine and head sway a little, the arms hang out a touch.
fn idle(w: &mut Writer) -> String {
    let (mut s, mut c) = (Vec::new(), Vec::new());
    swing(w, &mut s, &mut c, 1, X, &[(0.0, 0.0), (1.5, -3.0), (3.0, 0.0)]);
    swing(w, &mut s, &mut c, 2, X, &[(0.0, 0.0), (1.5, 4.0), (3.0, 0.0)]);
    swing(w, &mut s, &mut c, 3, Z, &[(0.0, 6.0), (1.5, 9.0), (3.0, 6.0)]);
    swing(w, &mut s, &mut c, 6, Z, &[(0.0, -6.0), (1.5, -9.0), (3.0, -6.0)]);
    format!(r#"{{"name":"idle","samplers":[{}],"channels":[{}]}}"#, s.join(","), c.join(","))
}

/// A stride in place: legs swing and bend at the knee, arms swing opposite, the hips bob.
fn walk(w: &mut Writer) -> String {
    let (mut s, mut c) = (Vec::new(), Vec::new());
    let keys = |f: &dyn Fn(f32) -> f32| -> Vec<(f32, f32)> {
        (0..=8).map(|k| (k as f32 / 8.0, f(k as f32 / 8.0 * std::f32::consts::TAU))).collect()
    };
    swing(w, &mut s, &mut c, 9, X, &keys(&|a| -30.0 * a.sin()));
    swing(w, &mut s, &mut c, 12, X, &keys(&|a| 30.0 * a.sin()));
    swing(w, &mut s, &mut c, 10, X, &keys(&|a| 35.0 * (a - 0.8).cos().max(0.0)));
    swing(w, &mut s, &mut c, 13, X, &keys(&|a| 35.0 * (a + std::f32::consts::PI - 0.8).cos().max(0.0)));
    swing(w, &mut s, &mut c, 3, X, &keys(&|a| 25.0 * a.sin()));
    swing(w, &mut s, &mut c, 6, X, &keys(&|a| -25.0 * a.sin()));
    swing(w, &mut s, &mut c, 4, X, &keys(&|_| -15.0));
    swing(w, &mut s, &mut c, 7, X, &keys(&|_| -15.0));
    let times: Vec<f32> = (0..=8).map(|k| k as f32 / 8.0).collect();
    let bob: Vec<f32> =
        times.iter().flat_map(|t| [0.0, 0.95 - 0.03 * (t * 2.0 * std::f32::consts::TAU).cos().abs(), 0.0]).collect();
    let (input, output) = (w.floats(&times, "SCALAR"), w.floats(&bob, "VEC3"));
    s.push(format!(r#"{{"input":{input},"output":{output}}}"#));
    c.push(format!(r#"{{"sampler":{},"target":{{"node":0,"path":"translation"}}}}"#, s.len() - 1));
    format!(r#"{{"name":"walk","samplers":[{}],"channels":[{}]}}"#, s.join(","), c.join(","))
}

/// The right arm up and waving, on Hermite curves with flat tangents.
fn wave(w: &mut Writer) -> String {
    let (mut s, mut c) = (Vec::new(), Vec::new());
    let cubic = |w: &mut Writer, s: &mut Vec<String>, c: &mut Vec<String>, node: usize, keys: &[(f32, [f32; 4])]| {
        let times: Vec<f32> = keys.iter().map(|k| k.0).collect();
        let values: Vec<f32> = keys.iter().flat_map(|k| [[0.0; 4], k.1, [0.0; 4]].concat()).collect();
        let (input, output) = (w.floats(&times, "SCALAR"), w.floats(&values, "VEC4"));
        s.push(format!(r#"{{"input":{input},"output":{output},"interpolation":"CUBICSPLINE"}}"#));
        c.push(format!(r#"{{"sampler":{},"target":{{"node":{node},"path":"rotation"}}}}"#, s.len() - 1));
    };
    // Up beside the head (about Z, out to the side), the forearm waving about Z.
    cubic(w, &mut s, &mut c, 6, &[(0.0, turn(Z, -150.0)), (1.0, turn(Z, -150.0))]);
    let wag = [(0.0, -20.0), (0.25, 25.0), (0.5, -20.0), (0.75, 25.0), (1.0, -20.0)];
    let keys: Vec<(f32, [f32; 4])> = wag.iter().map(|&(t, d)| (t, turn(Z, d))).collect();
    cubic(w, &mut s, &mut c, 7, &keys);
    format!(r#"{{"name":"wave","samplers":[{}],"channels":[{}]}}"#, s.join(","), c.join(","))
}
