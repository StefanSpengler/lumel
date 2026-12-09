//! Test only: fits the linearly transformed cosines table (`ltc`) to the
//! surface model's GGX highlight, after Heitz, Dupuy, Hill and Neubelt
//! (SIGGRAPH 2016). For each view angle and roughness, a 3x3 matrix is found
//! that turns the clamped cosine into the lobe the surface model sends light
//! to (`brdf` and `v_smith`, exactly), by Nelder-Mead on the L3 distance
//! between the two lobes, sampled from both with fixed stratified points. The
//! cell also keeps the lobe's weight and its Fresnel-weighted weight.
//!
//! # How to rebuild the table
//! If `brdf`'s highlight changes: `LTC_WRITE=1 cargo test --release
//! write_the_table -- --ignored` (about half a minute) rewrites
//! `ltc_table.bin`; the other test here holds it to the fit.

use super::{cos_of, rough_of, FLOATS, SIZE};
use std::f64::consts::PI;

type V3 = [f64; 3];

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

/// One view and roughness: the lobe the surface sends light to.
struct Brdf {
    v: V3,
    a2: f64,
    nov: f64,
}

impl Brdf {
    fn d(&self, noh: f64) -> f64 {
        let t = noh * noh * (self.a2 - 1.0) + 1.0;
        self.a2 / (PI * t * t)
    }

    /// The model's highlight (no Fresnel) times `n·l`, as `brdf` computes it.
    fn cos_brdf(&self, l: V3) -> f64 {
        if l[2] <= 0.0 {
            return 0.0;
        }
        let h = unit([self.v[0] + l[0], self.v[1] + l[1], self.v[2] + l[2]]);
        let nol = l[2];
        let gv = nol * (self.nov * self.nov * (1.0 - self.a2) + self.a2).sqrt();
        let gl = self.nov * (nol * nol * (1.0 - self.a2) + self.a2).sqrt();
        self.d(h[2]) * 0.5 / (gv + gl) * nol
    }

    /// A direction drawn with the half vector's density, and that density in `l`.
    fn sample(&self, u: f64, w: f64) -> (V3, f64) {
        let ct = ((1.0 - w) / (1.0 + (self.a2 - 1.0) * w)).sqrt();
        let st = (1.0 - ct * ct).max(0.0).sqrt();
        let phi = 2.0 * PI * u;
        let h = [st * phi.cos(), st * phi.sin(), ct];
        let voh = dot(self.v, h);
        let l = [2.0 * voh * h[0] - self.v[0], 2.0 * voh * h[1] - self.v[1], 2.0 * voh * h[2] - self.v[2]];
        (l, self.d(ct) * ct / (4.0 * voh.max(1e-9)))
    }

    fn pdf(&self, l: V3) -> f64 {
        let h = unit([self.v[0] + l[0], self.v[1] + l[1], self.v[2] + l[2]]);
        self.d(h[2]) * h[2] / (4.0 * dot(self.v, h).max(1e-9))
    }

    /// The lobe's weight, and its weight with Schlick's `(1 - v·h)^5` on it.
    fn weights(&self, n: usize) -> (f64, f64) {
        let (mut mag, mut fres) = (0.0, 0.0);
        for j in 0..n {
            for i in 0..n {
                let (l, pdf) = self.sample((i as f64 + 0.5) / n as f64, (j as f64 + 0.5) / n as f64);
                if l[2] <= 0.0 || pdf <= 0.0 {
                    continue;
                }
                let h = unit([self.v[0] + l[0], self.v[1] + l[1], self.v[2] + l[2]]);
                let w = self.cos_brdf(l) / pdf;
                mag += w;
                fres += w * (1.0 - dot(self.v, h)).max(0.0).powi(5);
            }
        }
        let c = (n * n) as f64;
        (mag / c, fres / c)
    }
}

/// The fitted matrix `[[m11, 0, m13], [0, m22, 0], [0, 0, 1]]`.
#[derive(Clone, Copy)]
struct Ltc {
    m11: f64,
    m22: f64,
    m13: f64,
}

impl Ltc {
    fn from(p: [f64; 3]) -> Ltc {
        Ltc { m11: p[0].exp(), m22: p[1].exp(), m13: p[2] }
    }

    /// The density of the transformed cosine in direction `l`.
    fn eval(&self, l: V3) -> f64 {
        let lo = [(l[0] - self.m13 * l[2]) / self.m11, l[1] / self.m22, l[2]];
        let len = dot(lo, lo).sqrt();
        lo[2].max(0.0) / len / PI / (self.m11 * self.m22 * len * len * len)
    }

    fn sample(&self, u: f64, w: f64) -> V3 {
        let (r, phi) = (u.sqrt(), 2.0 * PI * w);
        let lo = [r * phi.cos(), r * phi.sin(), (1.0 - u).sqrt()];
        unit([self.m11 * lo[0] + self.m13 * lo[2], self.m22 * lo[1], lo[2]])
    }
}

/// How far the matrix's lobe is from the model's, sampling both.
fn error(brdf: &Brdf, mag: f64, p: [f64; 3], n: usize) -> f64 {
    let ltc = Ltc::from(p);
    if !(1e-4..1e4).contains(&ltc.m11) || !(1e-4..1e4).contains(&ltc.m22) || p[2].abs() > 1e3 {
        return 1e9;
    }
    let mut total = 0.0;
    for j in 0..n {
        for i in 0..n {
            let (u, w) = ((i as f64 + 0.5) / n as f64, (j as f64 + 0.5) / n as f64);
            let from_ltc = ltc.sample(u, w);
            let (from_brdf, _) = brdf.sample(u, w);
            for l in [from_ltc, from_brdf] {
                if l[2] <= 0.0 {
                    continue;
                }
                let (a, b) = (ltc.eval(l), brdf.cos_brdf(l) / mag);
                let d = (a - b).abs();
                total += d * d * d / (a + brdf.pdf(l)).max(1e-12);
            }
        }
    }
    total / (n * n) as f64
}

/// Nelder-Mead from `start` with the step sizes `scale`.
fn minimise(f: &dyn Fn([f64; 3]) -> f64, start: [f64; 3], scale: [f64; 3]) -> ([f64; 3], f64) {
    let mut pts: Vec<([f64; 3], f64)> = Vec::new();
    pts.push((start, f(start)));
    for k in 0..3 {
        let mut p = start;
        p[k] += scale[k];
        pts.push((p, f(p)));
    }
    for _ in 0..160 {
        pts.sort_by(|a, b| a.1.total_cmp(&b.1));
        if (pts[3].1 - pts[0].1).abs() < 1e-9 * (1.0 + pts[0].1.abs()) {
            break;
        }
        let c: [f64; 3] = std::array::from_fn(|k| (pts[0].0[k] + pts[1].0[k] + pts[2].0[k]) / 3.0);
        let at = |t: f64| -> [f64; 3] { std::array::from_fn(|k| c[k] + t * (pts[3].0[k] - c[k])) };
        let (r, e) = (at(-1.0), f(at(-1.0)));
        if e < pts[0].1 {
            let (x, ex) = (at(-2.0), f(at(-2.0)));
            pts[3] = if ex < e { (x, ex) } else { (r, e) };
        } else if e < pts[2].1 {
            pts[3] = (r, e);
        } else {
            let t = if e < pts[3].1 { -0.5 } else { 0.5 };
            let (x, ex) = (at(t), f(at(t)));
            if ex < pts[3].1.min(e) {
                pts[3] = (x, ex);
            } else {
                let best = pts[0].0;
                for p in pts.iter_mut().skip(1) {
                    p.0 = std::array::from_fn(|k| best[k] + 0.5 * (p.0[k] - best[k]));
                    p.1 = f(p.0);
                }
            }
        }
    }
    pts.sort_by(|a, b| a.1.total_cmp(&b.1));
    pts[0]
}

/// The whole table's floats and each cell's fit error.
fn fit() -> (Vec<f32>, Vec<f64>) {
    let mut floats = vec![0.0f32; SIZE * SIZE * FLOATS];
    let mut errors = vec![0.0; SIZE * SIZE];
    let mut row_start = [0.0f64, 0.0, 0.0];
    for j in (0..SIZE).rev() {
        let a = (rough_of(j) as f64).powi(2);
        let mut start = if j == SIZE - 1 { [0.0, 0.0, 0.0] } else { row_start };
        for i in 0..SIZE {
            let nov = cos_of(i) as f64;
            let brdf = Brdf { v: [(1.0 - nov * nov).sqrt(), 0.0, nov], a2: a * a, nov };
            let (mag, fres) = brdf.weights(96);
            let f = |p: [f64; 3]| error(&brdf, mag, p, 24);
            // From the neighbour's matrix, or a guess whose lobe sits at the mirror direction, whichever fits better.
            let tilt = -(1.0 - nov * nov).sqrt() / nov;
            let mut starts = vec![start];
            for k in [0.3f64, 1.0, 3.0] {
                for q in [0.3f64, 1.0, 3.0] {
                    starts.push([(a * k).ln(), (a * q).ln(), tilt]);
                }
            }
            let start0 = *starts.iter().min_by(|x, y| f(**x).total_cmp(&f(**y))).unwrap();
            let scale = [0.25, 0.25, 0.1 + 0.2 * start0[2].abs()];
            let (best, _) = minimise(&f, start0, scale);
            // A second go from the best, with finer steps.
            let (best, err) = minimise(&f, best, [0.05, 0.05, 0.05 + 0.05 * best[2].abs()]);
            // Judged against the same sum for no lobe at all.
            let err = err / error(&brdf, mag, [-9.0, -9.0, 0.0], 24).min(1e12).max(1e-12);
            start = best;
            if i == 0 {
                row_start = best;
            }
            let m = Ltc::from(best);
            let at = (j * SIZE + i) * FLOATS;
            let (b0, b1, b2) = (m.m22 / m.m11, -m.m13 * m.m22 / m.m11, m.m22);
            floats[at..at + FLOATS].copy_from_slice(&[b0 as f32, b1 as f32, b2 as f32, mag as f32, fres as f32, 0.0]);
            errors[j * SIZE + i] = err;
        }
    }
    (floats, errors)
}

#[test]
#[ignore = "rebuilds ltc_table.bin; see the module doc"]
fn write_the_table() {
    if std::env::var_os("LTC_WRITE").is_none() {
        return;
    }
    let (floats, errors) = fit();
    let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/render/ltc_table.bin");
    std::fs::write(path, bytes).unwrap();
    let worst = errors.iter().cloned().fold(0.0, f64::max);
    let mean = errors.iter().sum::<f64>() / errors.len() as f64;
    println!("fit error mean {mean:.5} worst {worst:.5}");
    for j in [31, 24, 16, 8, 4, 0] {
        let row: Vec<String> = [0, 8, 16, 24, 28, 31].iter().map(|&i| format!("{:.4}", errors[j * SIZE + i])).collect();
        println!("row {j} r {:.3}: {}", rough_of(j), row.join(" "));
    }
}

/// The stored lobe, drawn from the table's matrix at a few places, is close
/// to the model's: its weight matches the sum over the model's own samples.
#[test]
fn the_table_holds_the_models_lobe() {
    for (nov, r) in [(0.9f32, 0.5f32), (0.5, 0.3), (0.7, 0.8), (0.3, 0.6)] {
        let fit = super::lookup(nov, r);
        let a = (r as f64).powi(2);
        let n = nov as f64;
        let brdf = Brdf { v: [(1.0 - n * n).sqrt(), 0.0, n], a2: a * a, nov: n };
        let (mag, fres) = brdf.weights(96);
        assert!((fit.mag as f64 - mag).abs() < 0.03 * mag.max(0.05), "weight at {nov} {r}: {} vs {mag}", fit.mag);
        assert!((fit.fres as f64 - fres).abs() < 0.03, "fresnel weight at {nov} {r}: {} vs {fres}", fit.fres);
        // The stored normal form (`Minv * m22`) back to the matrix, and its lobe against the model's.
        let (m22, m11) = (fit.d as f64, fit.d as f64 / fit.a as f64);
        let m13 = -(fit.b as f64) / fit.a as f64;
        let err = error(&brdf, mag, [m11.ln(), m22.ln(), m13], 32);
        assert!(err < 0.05, "fit error at {nov} {r}: {err}");
    }
}
