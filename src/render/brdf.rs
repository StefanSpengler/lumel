//! The surface model both renderers light with: glTF 2.0's metal/roughness
//! model (Appendix B), as Filament ships it. Research and sources:
//! `outputs/super-search/2026-12-09-materials/report.md` (local).
//!
//! - Diffuse: Lambert, the base color times `1 - metallic`.
//! - Specular: GGX distribution `D`, the exact height-correlated Smith
//!   visibility `V`, Schlick's Fresnel `F` with `f0 = 0.16 reflectance²`
//!   for non-metals and the base color for metals, blended by `metallic`.
//! - Light units: a light's brightness is what a white matte surface facing
//!   it sends back (so the diffuse part is `color * light * n·l`, as before
//!   this model). The specular part is then `π D V F * light * n·l`; `π D`
//!   is [`d_ggx_pi`], so no π appears anywhere.
//! - Roughness is perceptual (what files write); `α = r²` with `r` kept at
//!   least [`MIN_ROUGHNESS`], the smallest that fp32 keeps stable.
//! - Single-scatter GGX loses light at high roughness (near 60% of a white
//!   metal's at roughness 1); [`energy_compensation`] puts it back from the
//!   [`Dfg`] table, for lights and the sky alike.
//!
//! The card and the CPU must agree, so (report, "CPU/GPU agreement"): no
//! `pow` anywhere here (Fresnel's fifth power is three multiplies), `D` in
//! the cross-product form that stays accurate in fp32 near `n·h = 1`, and
//! the table is read by the shader with `Load` and blended by hand in the
//! same order as [`Dfg::lookup`]. Every function is generic over [`Lane`],
//! so one pixel (`f32`) and four ([`F4`]) run the very same operations.

use super::lanes::F4;
use std::ops::{Add, Div, Mul, Sub};
use std::sync::OnceLock;

/// The smallest perceptual roughness shading uses (Filament's fp32 limit):
/// a perfect mirror's highlight would be a single point, which flickers.
pub const MIN_ROUGHNESS: f32 = 0.045;
/// Where `n·v` is kept at least, so grazing pixels never divide by zero.
pub const MIN_NOV: f32 = 1e-5;
/// Cells along each side of the [`Dfg`] table (`n·v` across, roughness down).
pub const DFG_SIZE: usize = 32;
/// Hammersley points per cell when the table is built.
const DFG_SAMPLES: u32 = 1024;

/// A number type the model runs on: `f32` for one pixel, [`F4`] for four.
pub trait Lane: Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self> {
    fn splat(v: f32) -> Self;
    fn sqrt(self) -> Self;
    /// `self.max(c)` for a `c` that is not NaN.
    fn max(self, c: Self) -> Self;
    /// `self.min(c)` for a `c` that is not NaN.
    fn min(self, c: Self) -> Self;
}

impl Lane for f32 {
    #[inline(always)]
    fn splat(v: f32) -> f32 {
        v
    }
    #[inline(always)]
    fn sqrt(self) -> f32 {
        f32::sqrt(self)
    }
    #[inline(always)]
    fn max(self, c: f32) -> f32 {
        f32::max(self, c)
    }
    #[inline(always)]
    fn min(self, c: f32) -> f32 {
        f32::min(self, c)
    }
}

impl Lane for F4 {
    #[inline(always)]
    fn splat(v: f32) -> F4 {
        F4::splat(v)
    }
    #[inline(always)]
    fn sqrt(self) -> F4 {
        F4::sqrt(self)
    }
    #[inline(always)]
    fn max(self, c: F4) -> F4 {
        F4::max(self, c)
    }
    #[inline(always)]
    fn min(self, c: F4) -> F4 {
        F4::min(self, c)
    }
}

/// Perceptual roughness as shading uses it: kept within [`MIN_ROUGHNESS`] and 1.
#[inline(always)]
pub fn clamp_roughness<L: Lane>(r: L) -> L {
    r.max(L::splat(MIN_ROUGHNESS)).min(L::splat(1.0))
}

/// `π D`: the GGX distribution times π, from `n·h`, `|n × h|²` (the
/// cross product's squared length, exact where `1 - (n·h)²` cancels) and
/// `α`: `k = α / (|n × h|² + (n·h α)²)`, `π D = k²`.
#[inline(always)]
pub fn d_ggx_pi<L: Lane>(noh: L, nxh2: L, a: L) -> L {
    let t = noh * a;
    let k = a / (nxh2 + t * t);
    k * k
}

/// The exact height-correlated Smith visibility (the `1 / (4 n·l n·v)` of
/// the microfacet model folded in), from `n·v`, `n·l` and `α²`.
#[inline(always)]
pub fn v_smith<L: Lane>(nov: L, nol: L, a2: L) -> L {
    let one = L::splat(1.0);
    let gv = nol * (nov * nov * (one - a2) + a2).sqrt();
    let gl = nov * (nol * nol * (one - a2) + a2).sqrt();
    L::splat(0.5) / (gv + gl)
}

/// Schlick's weight `(1 - v·h)⁵` with multiplies (no `pow`); Fresnel is
/// `f0 + (1 - f0) * weight` per channel.
#[inline(always)]
pub fn schlick_weight<L: Lane>(voh: L) -> L {
    let x = (L::splat(1.0) - voh).max(L::splat(0.0));
    let x2 = x * x;
    x2 * x2 * x
}

/// Fresnel at head-on angles for one channel: `0.16 reflectance²` for a
/// non-metal (0.5 is 4%, most materials), the base color for a metal.
#[inline(always)]
pub fn f0<L: Lane>(base: L, metallic: L, reflectance: L) -> L {
    L::splat(0.16) * reflectance * reflectance * (L::splat(1.0) - metallic) + base * metallic
}

/// What multiplies single-scatter specular so rough surfaces keep their
/// energy: `1 + f0 (1 / (A + B) - 1)` from the [`Dfg`] pair.
#[inline(always)]
pub fn energy_compensation<L: Lane>(f0: L, (a, b): (L, L)) -> L {
    L::splat(1.0) + f0 * (L::splat(1.0) / (a + b) - L::splat(1.0))
}

/// The split-sum table: for `n·v` (across) and perceptual roughness (down),
/// the pair `(A, B)` with `∫ f cos = f0 A + B` for Schlick's Fresnel over a
/// white sky. Cell `(i, j)` holds `n·v = i / 31`, roughness `j / 31`.
pub struct Dfg {
    /// Row by row (roughness), `DFG_SIZE` pairs each.
    pub cells: Vec<[f32; 2]>,
}

/// The table, built once on first use (a few milliseconds) and the same
/// bits every time: a fixed Hammersley set, worked in f64.
pub fn dfg() -> &'static Dfg {
    static TABLE: OnceLock<Dfg> = OnceLock::new();
    TABLE.get_or_init(Dfg::build)
}

impl Dfg {
    fn build() -> Dfg {
        let last = (DFG_SIZE - 1) as f64;
        let mut cells = Vec::with_capacity(DFG_SIZE * DFG_SIZE);
        for j in 0..DFG_SIZE {
            for i in 0..DFG_SIZE {
                // n·v = 0 has no view to reflect: its column takes the smallest one shading uses.
                cells.push(integrate((i as f64 / last).max(MIN_NOV as f64), j as f64 / last));
            }
        }
        Dfg { cells }
    }

    fn at(&self, i: usize, j: usize) -> [f32; 2] {
        self.cells[j * DFG_SIZE + i]
    }

    /// `(A, B)` at `n·v` and perceptual roughness `r` (each 0 to 1),
    /// bilinear between the four cells around it. `shaders.hlsl`'s
    /// `dfg_lookup` does the same operations in the same order.
    // max then min, not clamp: NaN becomes 0 as `saturate` does on the card.
    #[allow(clippy::manual_clamp)]
    pub fn lookup(&self, nov: f32, r: f32) -> (f32, f32) {
        let last = (DFG_SIZE - 1) as f32;
        let fx = nov.max(0.0).min(1.0) * last;
        let fy = r.max(0.0).min(1.0) * last;
        let x0 = fx.floor().min(last - 1.0);
        let y0 = fy.floor().min(last - 1.0);
        let (tx, ty) = (fx - x0, fy - y0);
        let (i, j) = (x0 as usize, y0 as usize);
        let (a, b, c, d) = (self.at(i, j), self.at(i + 1, j), self.at(i, j + 1), self.at(i + 1, j + 1));
        let blend = |k: usize| {
            let top = a[k] + (b[k] - a[k]) * tx;
            let bottom = c[k] + (d[k] - c[k]) * tx;
            top + (bottom - top) * ty
        };
        (blend(0), blend(1))
    }

    /// [`Dfg::lookup`] for four pixels: each lane through the one-pixel lookup.
    pub fn lookup4(&self, nov: F4, r: F4) -> (F4, F4) {
        let (n, r) = (nov.to_array(), r.to_array());
        let each: [(f32, f32); 4] = std::array::from_fn(|k| self.lookup(n[k], r[k]));
        (F4::new(each.map(|p| p.0)), F4::new(each.map(|p| p.1)))
    }
}

/// The `k`-th of `n` points of the Hammersley set (the second coordinate
/// is `k` with its bits reversed).
fn hammersley(k: u32, n: u32) -> (f64, f64) {
    (k as f64 / n as f64, k.reverse_bits() as f64 / 4_294_967_296.0)
}

/// One table cell: GGX importance sampling over the Hammersley set.
fn integrate(nov: f64, roughness: f64) -> [f32; 2] {
    let a = roughness * roughness;
    let a2 = a * a;
    let v = [(1.0 - nov * nov).sqrt(), 0.0, nov];
    let (mut sum_a, mut sum_b) = (0.0f64, 0.0f64);
    for k in 0..DFG_SAMPLES {
        let (u1, u2) = hammersley(k, DFG_SAMPLES);
        let phi = std::f64::consts::TAU * u1;
        let cos_t = ((1.0 - u2) / (1.0 + (a2 - 1.0) * u2)).sqrt();
        let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
        let h = [sin_t * phi.cos(), sin_t * phi.sin(), cos_t];
        let voh = v[0] * h[0] + v[1] * h[1] + v[2] * h[2];
        let nol = 2.0 * voh * h[2] - v[2];
        if nol > 0.0 && voh > 0.0 {
            let gv = nol * (nov * nov * (1.0 - a2) + a2).sqrt();
            let gl = nov * (nol * nol * (1.0 - a2) + a2).sqrt();
            let vis = 0.5 / (gv + gl);
            // Weight of a sample drawn with pdf D n·h / (4 v·h): 4 V n·l v·h / n·h.
            let g = 4.0 * vis * nol * voh / h[2];
            let fc = (1.0 - voh).powi(5);
            sum_a += (1.0 - fc) * g;
            sum_b += fc * g;
        }
    }
    let n = DFG_SAMPLES as f64;
    [(sum_a / n) as f32, (sum_b / n) as f32]
}

#[cfg(test)]
#[path = "brdf_tests.rs"]
mod tests;
