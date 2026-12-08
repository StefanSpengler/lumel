//! Sampling every interpolation, blending, looping and ramps, on rigs made in code.

use super::*;
use crate::gltf::{Channel, Clip, Interp, Node};

fn node(parent: Option<u16>) -> Node {
    Node { name: String::new(), parent, rest: Trs::IDENTITY, fixed: None }
}

fn channel(node: u16, path: ChannelPath, interp: Interp, times: &[f32], values: &[f32]) -> Channel {
    Channel { node, path, interp, times: times.to_vec(), values: values.to_vec() }
}

/// Two nodes; clip 0 moves node 0 from x 0 to x 2 over 1 s, clip 1 turns node 1.
fn rig() -> Rig {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let walk = Clip {
        name: "walk".into(),
        length: 1.0,
        channels: vec![channel(
            0,
            ChannelPath::Translation,
            Interp::Linear,
            &[0.0, 1.0],
            &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0],
        )],
    };
    let wave = Clip {
        name: "wave".into(),
        length: 2.0,
        channels: vec![channel(
            1,
            ChannelPath::Rotation,
            Interp::Linear,
            &[0.0, 2.0],
            &[0.0, 0.0, 0.0, 1.0, 0.0, half, 0.0, half],
        )],
    };
    Rig {
        nodes: vec![node(None), node(Some(0))],
        order: vec![0, 1],
        palette: vec![(1, Mat4::IDENTITY)],
        clips: vec![walk, wave],
    }
}

#[test]
fn step_linear_and_cubic_keys_sample_as_the_spec_says() {
    let mut out = [0.0; 3];
    let step = channel(0, ChannelPath::Scale, Interp::Step, &[1.0, 2.0], &[1.0, 1.0, 1.0, 3.0, 3.0, 3.0]);
    for (t, want) in [(0.0, 1.0), (1.5, 1.0), (2.0, 3.0), (9.0, 3.0)] {
        sample(&step, t, &mut out);
        assert_eq!(out[0], want, "step at {t}");
    }
    let line = channel(0, ChannelPath::Translation, Interp::Linear, &[1.0, 3.0], &[0.0, 0.0, 0.0, 4.0, 0.0, 0.0]);
    sample(&line, 2.5, &mut out);
    assert_eq!(out[0], 3.0);
    // Cubic: in-tangent, value, out-tangent per key; flat tangents ease in and out.
    let flat = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let curve = channel(0, ChannelPath::Translation, Interp::Cubic, &[0.0, 2.0], &flat);
    for (t, want) in [(0.0, 0.0), (1.0, 2.0), (0.5, 4.0 * (3.0 * 0.0625 - 2.0 * 0.015625)), (2.0, 4.0)] {
        sample(&curve, t, &mut out);
        assert!((out[0] - want).abs() < 1e-6, "cubic at {t}: {}", out[0]);
    }
    // A slope of 2 per second as both tangents makes the straight line.
    let mut sloped = flat;
    (sloped[2 * 3], sloped[3 * 3], sloped[5 * 3]) = (2.0, 2.0, 2.0);
    let curve = channel(0, ChannelPath::Translation, Interp::Cubic, &[0.0, 2.0], &sloped);
    sample(&curve, 0.5, &mut out);
    assert!((out[0] - 1.0).abs() < 1e-6, "{}", out[0]);
}

#[test]
fn slerp_turns_at_an_even_rate_the_shorter_way() {
    let mut q = [0.0; 4];
    // Identity to 90 degrees about Y, half way: 45 degrees.
    let (s, c) = (std::f32::consts::FRAC_PI_4.sin(), std::f32::consts::FRAC_PI_4.cos());
    slerp(&[0.0, 0.0, 0.0, 1.0], &[0.0, s, 0.0, c], 0.5, &mut q);
    let want = (std::f32::consts::FRAC_PI_8.sin(), std::f32::consts::FRAC_PI_8.cos());
    assert!((q[1] - want.0).abs() < 1e-6 && (q[3] - want.1).abs() < 1e-6, "{q:?}");
    // The same end written as -q: still the short way, the same result.
    let mut r = [0.0; 4];
    slerp(&[0.0, 0.0, 0.0, 1.0], &[0.0, -s, 0.0, -c], 0.5, &mut r);
    assert!((0..4).all(|i| (q[i] - r[i]).abs() < 1e-6), "{q:?} {r:?}");
}

#[test]
fn one_clip_at_weight_one_is_exact_half_weight_is_half_way_to_rest() {
    let rig = rig();
    let mut p = Player::new(&rig);
    p.clips[0].weight = 1.0;
    p.clips[0].time = 0.25;
    assert_eq!(p.locals(&rig)[0].t, [0.5, 0.0, 0.0]);
    p.clips[0].weight = 0.5;
    assert_eq!(p.locals(&rig)[0].t, [0.25, 0.0, 0.0], "rest fills the other half");
    p.clips[0].weight = 0.0;
    assert_eq!(p.locals(&rig)[0], Trs::IDENTITY);
    assert!(!p.playing());
}

#[test]
fn clips_on_different_nodes_layer_and_the_order_never_matters() {
    let rig = rig();
    let mut p = Player::new(&rig);
    (p.clips[0].weight, p.clips[0].time) = (1.0, 0.5);
    (p.clips[1].weight, p.clips[1].time) = (1.0, 2.0);
    let locals = p.locals(&rig);
    assert_eq!(locals[0].t, [1.0, 0.0, 0.0], "walk alone on node 0");
    assert!((locals[1].r[1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6, "wave alone on node 1");
    let palette = p.pose(&rig);
    let elbow = palette[0].transform_point(crate::math::Vec3::new(1.0, 0.0, 0.0));
    assert!((elbow - crate::math::Vec3::new(1.0, 0.0, -1.0)).length() < 1e-5, "{elbow:?}");
}

#[test]
fn time_loops_or_stops_and_runs_backwards() {
    let rig = rig();
    let mut p = Player::new(&rig);
    for _ in 0..90 {
        p.advance(&rig, 0, 1.0 / 60.0);
    }
    assert!((p.clips[0].time - 0.5).abs() < 1e-4, "walk wrapped after 1.5 s: {}", p.clips[0].time);
    p.clips[0].looping = false;
    p.clips[0].speed = -1.0;
    for _ in 0..60 {
        p.advance(&rig, 0, 1.0 / 60.0);
    }
    assert_eq!(p.clips[0].time, 0.0, "stops at its start going backwards");
}

#[test]
fn a_weight_ramp_ends_exactly_on_its_value_and_replays_bit_for_bit() {
    let rig = rig();
    let run = || {
        let mut p = Player::new(&rig);
        p.blend(0, Blended::Weight, 1.0, 0, 18, Ease::InOut);
        let mut seen = Vec::new();
        for step in 1..=20 {
            p.advance(&rig, step, 1.0 / 60.0);
            seen.push(p.clips[0].weight.to_bits());
        }
        (p, seen)
    };
    let (p, seen) = run();
    assert_eq!(p.clips[0].weight, 1.0);
    assert!(!p.clips[0].blending(Blended::Weight));
    assert!(f32::from_bits(seen[8]) > 0.3 && f32::from_bits(seen[8]) < 0.7, "half way at the middle");
    assert_eq!(seen, run().1);
}

#[test]
fn the_figure_stays_closed_where_its_tubes_meet_in_every_clip() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/models/figure.gltf");
    let model = crate::gltf::read(&std::fs::read(path).unwrap(), None).unwrap();
    let rig = model.rig.unwrap();
    for clip in 0..rig.clips.len() {
        let mut p = Player::new(&rig);
        p.clips[clip].weight = 1.0;
        for time in [0.2, 0.45, 0.8, 1.7] {
            p.clips[clip].time = time;
            let palette = p.pose(&rig);
            for part in &model.parts {
                let skin = part.skin.as_ref().unwrap();
                let mut out = skin.bind.clone();
                skin.place(&palette, &mut out);
                // Vertices that start in the same place stay together, bit for bit.
                for (a, va) in skin.bind.iter().enumerate() {
                    for (b, vb) in skin.bind.iter().enumerate().skip(a + 1) {
                        if va.pos == vb.pos {
                            assert_eq!(
                                out[a].pos,
                                out[b].pos,
                                "{} at {time}: {:?} {:?}{:?} {:?}{:?}",
                                rig.clips[clip].name,
                                va.pos,
                                skin.joints[a],
                                skin.weights[a],
                                skin.joints[b],
                                skin.weights[b]
                            );
                        }
                    }
                }
            }
        }
    }
}
