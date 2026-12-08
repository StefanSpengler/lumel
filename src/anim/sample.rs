//! One channel's value at a time (glTF 2.0 §3.11, Appendix C): before the
//! first key its first value, after the last its last; STEP holds a key's
//! value until the next; LINEAR goes straight between keys, rotations by
//! spherical interpolation (slerp, the shorter way round); CUBICSPLINE
//! follows the Hermite curve of the two values and their tangents scaled by
//! the time between the keys, rotations then made unit. The slerp's sine and
//! arc tangent are the script module's own (`script::math`), so a pose has
//! the same bits on every machine.

use crate::gltf::{Channel, Interp};
use crate::script::math;

/// `ch`'s value at `time` seconds into its clip, written into `out` (3 or 4 numbers).
pub fn sample(ch: &Channel, time: f32, out: &mut [f32]) {
    let w = out.len();
    let per_key = if ch.interp == Interp::Cubic { 3 } else { 1 };
    let value = |k: usize| &ch.values[(k * per_key + per_key / 2) * w..][..w];
    let next = ch.times.partition_point(|&t| t <= time);
    if next == 0 || next == ch.times.len() {
        out.copy_from_slice(value(next.saturating_sub(1)));
        return;
    }
    let k = next - 1;
    let (t0, t1) = (ch.times[k], ch.times[next]);
    let u = (time - t0) / (t1 - t0);
    match ch.interp {
        Interp::Step => out.copy_from_slice(value(k)),
        Interp::Linear if w == 4 => slerp(value(k), value(next), u, out),
        Interp::Linear => {
            let (a, b) = (value(k), value(next));
            for i in 0..w {
                out[i] = a[i] + (b[i] - a[i]) * u;
            }
        }
        Interp::Cubic => {
            let d = t1 - t0;
            let out_tangent = &ch.values[(k * 3 + 2) * w..][..w];
            let in_tangent = &ch.values[(next * 3) * w..][..w];
            let (u2, u3) = (u * u, u * u * u);
            let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, -2.0 * u3 + 3.0 * u2, u3 - u2);
            let (a, b) = (value(k), value(next));
            for i in 0..w {
                out[i] = h00 * a[i] + h10 * d * out_tangent[i] + h01 * b[i] + h11 * d * in_tangent[i];
            }
            if w == 4 {
                normalize(out);
            }
        }
    }
}

/// The turn `u` of the way from unit quaternion `a` to `b`, the shorter way.
pub fn slerp(a: &[f32], b: &[f32], u: f32, out: &mut [f32]) {
    let mut d: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    let sign = if d < 0.0 { -1.0 } else { 1.0 };
    d *= sign;
    if d > 0.9995 {
        // Nearly the same turn: a straight line is as good and has no 0 / 0.
        for i in 0..4 {
            out[i] = a[i] + (b[i] * sign - a[i]) * u;
        }
        normalize(out);
        return;
    }
    let d = d as f64;
    let angle = math::atan2((1.0 - d * d).sqrt(), d);
    let s = math::sin(angle);
    let wa = (math::sin((1.0 - u as f64) * angle) / s) as f32;
    let wb = (math::sin(u as f64 * angle) / s) as f32 * sign;
    for i in 0..4 {
        out[i] = a[i] * wa + b[i] * wb;
    }
}

/// Makes a quaternion unit (all zeros stays as it is).
pub fn normalize(q: &mut [f32]) {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 0.0 {
        q.iter_mut().for_each(|v| *v /= len);
    }
}
