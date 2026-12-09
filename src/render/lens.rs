//! The lens: what a real camera's glass and film do to the picture, as film
//! properties ([`Lens`]). Each is off at 0 and then costs nothing; the tone
//! pass does them on both renderers (`tone`, `ps_tone`) in this order:
//!
//! 1. Where each output pixel reads its light (only if one of these is on):
//!    Panini projection (`panini`, `panini-squeeze`: wide views keep
//!    things near the edges in proportion, Sharpless et al. 2010, inverted
//!    exactly), then Brown-Conrady distortion (`distortion K1 K2`: below 0
//!    barrel, above 0 pincushion; `distortion-tangential P1 P2`; first-order
//!    inverse, radius 1 at the corners; `distortion-scale` zooms), then
//!    lateral chromatic aberration (`chromatic-aberration`: red read a little
//!    farther out from the centre, blue a little nearer). The light is read
//!    bilinearly by hand (the same four pixels and weights on both), black
//!    past the picture's edge; the glow at the green read's nearest pixel.
//! 2. Vignetting, times the light before the matrix: natural (`natural-vignette
//!    on`: cos^4 of the angle off the lens axis, from the camera's field of
//!    view) and artistic (`vignette`, `vignette-smoothness`,
//!    `vignette-roundness`, `vignette-center`).
//! 3. Film grain on the display light after the curve (`grain`,
//!    `grain-response`, `grain-size`): white noise per cell of `grain-size`
//!    pixels hashed from the cell and the world step, never a clock, so a
//!    frame's grain is the same every run; stronger in the dark (`response`).

/// The lens's settings. [`Lens::default`] does nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub vignette: f32,
    pub vignette_smoothness: f32,
    pub vignette_roundness: f32,
    pub vignette_center: [f32; 2],
    pub natural_vignette: bool,
    pub chromatic_aberration: f32,
    pub grain: f32,
    pub grain_response: f32,
    pub grain_size: f32,
    pub distortion: [f32; 2],
    pub distortion_tangential: [f32; 2],
    pub distortion_scale: f32,
    pub panini: f32,
    pub panini_squeeze: f32,
}

impl Default for Lens {
    fn default() -> Lens {
        Lens {
            vignette: 0.0,
            vignette_smoothness: 0.4,
            vignette_roundness: 1.0,
            vignette_center: [0.5, 0.5],
            natural_vignette: false,
            chromatic_aberration: 0.0,
            grain: 0.0,
            grain_response: 0.8,
            grain_size: 1.0,
            distortion: [0.0, 0.0],
            distortion_tangential: [0.0, 0.0],
            distortion_scale: 1.0,
            panini: 0.0,
            panini_squeeze: 0.0,
        }
    }
}

/// Red's and blue's radial scale per unit of `chromatic-aberration`: at 1,
/// about 9 pixels apart at the corners of a 1080p picture.
pub const ABERRATION: f32 = 0.004;

impl Lens {
    /// Whether pixels read their light from elsewhere (step 1).
    pub fn moves(&self) -> bool {
        self.panini > 0.0
            || self.distortion != [0.0, 0.0]
            || self.distortion_tangential != [0.0, 0.0]
            || self.distortion_scale != 1.0
            || self.chromatic_aberration > 0.0
    }

    /// Whether the light is darkened towards the edges (step 2).
    pub fn vignettes(&self) -> bool {
        self.vignette > 0.0 || self.natural_vignette
    }
}

/// One view's lens, ready for its pixels: the settings, the view's size in
/// pixels, the tangents of half its field of view and the world step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub lens: Lens,
    pub size: (usize, usize),
    pub tan_half: [f32; 2],
    pub step: i64,
}

impl View {
    /// `lens` for a `width` x `height` view with vertical field of view
    /// `fov_y` (radians) at `time`; `None` when the lens does nothing.
    pub fn of(lens: &Lens, (width, height): (usize, usize), fov_y: f32, time: f32) -> Option<View> {
        if *lens == Lens::default() {
            return None;
        }
        let t = (fov_y * 0.5).tan();
        let tan_half = [t * width as f32 / height.max(1) as f32, t];
        Some(View { lens: *lens, size: (width, height), tan_half, step: super::meter::step_of(time) })
    }
}

#[inline(always)]
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = if b > a { ((x - a) / (b - a)).clamp(0.0, 1.0) } else { (x >= a) as u8 as f32 };
    t * t * (3.0 - 2.0 * t)
}

impl View {
    /// The pixel's place on the image plane at distance 1 (tangents), from its centre.
    #[inline(always)]
    fn plane(&self, (x, y): (f32, f32)) -> [f32; 2] {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let ndc = [x / w * 2.0 - 1.0, 1.0 - y / h * 2.0];
        [ndc[0] * self.tan_half[0], ndc[1] * self.tan_half[1]]
    }

    /// Step 1: where pixel `(x, y)`'s red, green and blue are read, as
    /// pixel positions (`x + 0.5` is the middle of column `x`).
    pub fn sources(&self, (x, y): (usize, usize)) -> [[f32; 2]; 3] {
        let l = &self.lens;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let mut p = [x as f32 + 0.5, y as f32 + 0.5];
        if l.panini > 0.0 {
            p = self.panini_source(p);
        }
        // Centred, radius 1 at the corners.
        let half = (w * w + h * h).sqrt() * 0.5;
        let mut c = [(p[0] - w * 0.5) / half, (p[1] - h * 0.5) / half];
        let [k1, k2] = l.distortion;
        let [p1, p2] = l.distortion_tangential;
        if l.distortion != [0.0, 0.0] || l.distortion_tangential != [0.0, 0.0] || l.distortion_scale != 1.0 {
            let r2 = c[0] * c[0] + c[1] * c[1];
            let radial = 1.0 - (k1 * r2 + k2 * r2 * r2);
            let tx = 2.0 * p1 * c[0] * c[1] + p2 * (r2 + 2.0 * c[0] * c[0]);
            let ty = p1 * (r2 + 2.0 * c[1] * c[1]) + 2.0 * p2 * c[0] * c[1];
            let s = 1.0 / l.distortion_scale;
            c = [(c[0] * radial - tx) * s, (c[1] * radial - ty) * s];
        }
        let at = |scale: f32| [c[0] * scale * half + w * 0.5, c[1] * scale * half + h * 0.5];
        let k = l.chromatic_aberration * ABERRATION;
        [at(1.0 + k), at(1.0), at(1.0 - k)]
    }

    /// Panini: the rectilinear picture's place for output position `p`.
    fn panini_source(&self, p: [f32; 2]) -> [f32; 2] {
        let (d, s) = (self.lens.panini, self.lens.panini_squeeze);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        // The output's edge shows the picture's edge: x on the Panini plane at the edge.
        let edge = {
            let x = self.tan_half[0];
            let cos = 1.0 / (1.0 + x * x).sqrt();
            let sin = x * cos;
            (d + 1.0) * sin / (d + cos)
        };
        let ndc = [p[0] / w * 2.0 - 1.0, 1.0 - p[1] / h * 2.0];
        let (xp, yp) = (ndc[0] * edge, ndc[1] * edge * h / w);
        // Sharpless's inverse: cos(phi) from x, then the plane's x and y.
        let k = xp * xp / ((d + 1.0) * (d + 1.0));
        let disc = (k * k * d * d - (k + 1.0) * (k * d * d - 1.0)).max(0.0);
        let cos = ((-k * d + disc.sqrt()) / (k + 1.0)).clamp(1e-4, 1.0);
        let scale = (d + 1.0) / (d + cos);
        let sin = xp / scale;
        let plane_x = sin / cos;
        let plane_y = yp / (scale * (cos + (1.0 - cos) * s));
        let ndc = [plane_x / self.tan_half[0], plane_y / self.tan_half[1]];
        [(ndc[0] + 1.0) * 0.5 * w, (1.0 - ndc[1]) * 0.5 * h]
    }

    /// Step 2: the light's scale at pixel `(x, y)` (read from `green`, its source).
    pub fn vignette(&self, (x, y): (usize, usize), green: [f32; 2]) -> f32 {
        let l = &self.lens;
        let mut v = 1.0;
        if l.natural_vignette {
            let t = self.plane((green[0], green[1]));
            let q = 1.0 + t[0] * t[0] + t[1] * t[1];
            v /= q * q;
        }
        if l.vignette > 0.0 {
            let (w, h) = (self.size.0 as f32, self.size.1 as f32);
            let u = [(x as f32 + 0.5) / w, (y as f32 + 0.5) / h];
            let wide = 1.0 + (w / h - 1.0) * l.vignette_roundness;
            let d = [(u[0] - l.vignette_center[0]) * 2.0 * wide, (u[1] - l.vignette_center[1]) * 2.0];
            let rho = (d[0] * d[0] + d[1] * d[1]).sqrt() / (wide * wide + 1.0).sqrt();
            v *= 1.0 - l.vignette * smoothstep(1.0 - l.vignette_smoothness, 1.0, rho);
        }
        v
    }

    /// Step 3 on display light `c` (0 to 1) at pixel `(x, y)`.
    pub fn grain(&self, c: [f32; 3], (x, y): (usize, usize)) -> [f32; 3] {
        let l = &self.lens;
        let size = l.grain_size.max(1.0);
        let cell = ((x as f32 / size) as u32, (y as f32 / size) as u32);
        let n = noise(cell, self.step) * 2.0 - 1.0;
        let lum = (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722).clamp(0.0, 1.0);
        let weight = 1.0 + (1.0 - lum.sqrt() - 1.0) * l.grain_response;
        let k = n * l.grain * weight;
        c.map(|v| v + v * k)
    }
}

/// Even noise 0..1 for a grain cell at world step `step`: Chris
/// Wellons's lowbias32 hash of the three, whole-number maths only.
#[inline(always)]
pub fn noise((x, y): (u32, u32), step: i64) -> f32 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ (step as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Light (`width` x `height` halves, `light(x, y)` one pixel) read
/// bilinearly at pixel position `p` (centres at `x + 0.5`): edges held,
/// black past the picture.
#[inline]
pub fn bilinear(light: impl Fn(usize, usize) -> f32, (w, h): (usize, usize), p: [f32; 2]) -> f32 {
    if !(p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w as f32 && p[1] <= h as f32) {
        return 0.0;
    }
    let (fx, fy) = (p[0] - 0.5, p[1] - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n - 1);
    let (xa, xb) = (clamp(x0, w), clamp(x0 + 1.0, w));
    let (ya, yb) = (clamp(y0, h), clamp(y0 + 1.0, h));
    let top = light(xa, ya) + (light(xb, ya) - light(xa, ya)) * tx;
    let bottom = light(xa, yb) + (light(xb, yb) - light(xa, yb)) * tx;
    top + (bottom - top) * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(lens: Lens) -> View {
        View { lens, size: (160, 90), tan_half: [0.7, 0.7 * 90.0 / 160.0], step: 7 }
    }

    #[test]
    fn nothing_on_moves_nothing() {
        let v = view(Lens::default());
        assert!(!Lens::default().moves() && !Lens::default().vignettes());
        for (x, y) in [(0, 0), (80, 45), (159, 89)] {
            let s = v.sources((x, y));
            let want = [x as f32 + 0.5, y as f32 + 0.5];
            for c in s {
                assert!((c[0] - want[0]).abs() < 1e-3 && (c[1] - want[1]).abs() < 1e-3, "{s:?}");
            }
        }
        // Panini 0 with no squeeze and distortion scale 1: the same places.
        let p = view(Lens { panini: 1e-6, ..Lens::default() });
        let s = p.sources((10, 70))[1];
        assert!((s[0] - 10.5).abs() < 1e-2 && (s[1] - 70.5).abs() < 1e-2, "{s:?}");
    }

    #[test]
    fn barrel_reads_farther_out_at_the_edges_and_the_middle_stays() {
        let barrel = view(Lens { distortion: [-0.2, 0.0], ..Lens::default() });
        let corner = barrel.sources((0, 0))[1];
        assert!(corner[0] < 0.0 && corner[1] < 0.0, "{corner:?}");
        let middle = barrel.sources((80, 45))[1];
        assert!((middle[0] - 80.5).abs() < 0.1 && (middle[1] - 45.5).abs() < 0.1);
        let pincushion = view(Lens { distortion: [0.2, 0.0], ..Lens::default() });
        let c = pincushion.sources((0, 0))[1];
        assert!(c[0] > 0.5 && c[1] > 0.5, "{c:?}");
    }

    #[test]
    fn aberration_splits_red_out_and_blue_in() {
        let v = view(Lens { chromatic_aberration: 1.0, ..Lens::default() });
        let [r, g, b] = v.sources((150, 80));
        assert!(r[0] > g[0] && g[0] > b[0], "{r:?} {g:?} {b:?}");
    }

    #[test]
    fn panini_keeps_the_edge_and_the_middle_and_squeezes_between() {
        let v = view(Lens { panini: 1.0, ..Lens::default() });
        let mid = v.sources((80, 45))[1];
        assert!((mid[0] - 80.5).abs() < 0.6 && (mid[1] - 45.5).abs() < 0.6, "{mid:?}");
        let edge = v.sources((159, 45))[1];
        assert!((edge[0] - 159.5).abs() < 1.0, "{edge:?}");
        // Halfway out, it reads nearer the middle: the middle is drawn larger.
        let half = v.sources((120, 45))[1];
        assert!(half[0] < 120.0, "{half:?}");
    }

    #[test]
    fn vignettes_darken_the_corners_only() {
        let art = view(Lens { vignette: 0.5, ..Lens::default() });
        let mid = [80.5, 45.5];
        assert_eq!(art.vignette((80, 45), mid), 1.0);
        let corner = art.vignette((0, 0), [0.5, 0.5]);
        assert!((0.45..0.6).contains(&corner), "{corner}");
        // cos^4: at 35 degrees off the axis, about 0.45.
        let nat = view(Lens { natural_vignette: true, ..Lens::default() });
        let edge = nat.vignette((159, 45), [160.0, 45.0]);
        let want = (0.7f32.atan()).cos().powi(4);
        assert!((edge - want).abs() < 1e-3, "{edge} vs {want}");
    }

    #[test]
    fn grain_is_fixed_per_step_and_spares_black() {
        let v = view(Lens { grain: 0.5, ..Lens::default() });
        let c = [0.3, 0.3, 0.3];
        assert_eq!(v.grain(c, (3, 4)), v.grain(c, (3, 4)), "the same step, the same grain");
        let next = View { step: 8, ..v };
        assert_ne!(v.grain(c, (3, 4)), next.grain(c, (3, 4)), "the next step, new grain");
        assert_eq!(v.grain([0.0; 3], (3, 4)), [0.0; 3], "black stays black");
        let mean: f32 = (0..10_000u32).map(|i| noise((i % 100, i / 100), 1)).sum::<f32>() / 10_000.0;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
    }

    #[test]
    fn bilinear_reads_between_pixels_and_black_outside() {
        let light = |x: usize, y: usize| (x + 10 * y) as f32;
        assert_eq!(bilinear(light, (4, 3), [1.5, 1.5]), 11.0);
        assert_eq!(bilinear(light, (4, 3), [2.0, 1.5]), 11.5);
        assert_eq!(bilinear(light, (4, 3), [0.1, 0.5]), 0.0, "held at the edge");
        assert_eq!(bilinear(light, (4, 3), [-0.1, 0.5]), 0.0);
        assert_eq!(bilinear(light, (4, 3), [4.5, 1.0]), 0.0, "past the edge: black");
    }
}
