//! The colour grade: the look a colourist gives a shot (warmer shadows,
//! richer colour, harder contrast), as film properties. Every step runs once
//! per node of a 33x33x33 table ([`Lut`]) when a value changes, never per
//! pixel; the tone pass reads the table (8 nodes, trilinear) between the
//! film's matrix and the tone curve, so the grade works on the scene's light
//! (HDR) and the curve still rolls its highlights off. A grade with every
//! value at its default is no grade: no table, no work, the same pixels.
//!
//! The steps, in order, on linear light (mid gray 0.18):
//! 1. ASC CDL: `(light * slope + offset) ^ power` per channel.
//! 2. contrast: around mid gray in stops, `0.18 * (light / 0.18) ^ contrast`.
//! 3. lift, gamma, gain per channel: `gain * (light + lift * (1 - light))`,
//!    then `^ (1 / gamma)`: lift raises the blacks and leaves white (1) be.
//! 4. shadows, midtones, highlights: a tint each (times per channel), each
//!    weighted by luminance: shadows fade out by `shadows-end`, highlights
//!    fade in from `highlights-start` to 1, midtones take the rest.
//! 5. split toning: a colour into the shadows and one into the highlights,
//!    soft-light blended on gamma 2.2 values, `split-balance` (-100 to 100)
//!    moving the line between them; 0.5 gray is none.
//! 6. saturation: away from (or towards) the luminance.
//!
//! The table's axes are the light's "Mitchell log": a float's exponent plus
//! its mantissa as a fraction, of `light + 2^-12` ([`shape`]), from -12 to
//! 4, half a stop a node. It is linear in the light within each half stop
//! and turns back exactly ([`unshape`]), so a table of no grade gives back
//! the light it read, and the CPU and the card (`grade_read` in
//! `shaders.hlsl`) work it out with the same bits. Light past the top
//! (brighter than about 16) is read scaled down to it and scaled back up,
//! keeping its hue. Nodes hold the graded light as it is (linear), so along
//! each axis the table is straight between nodes, as the light is.

use std::sync::Arc;

/// Nodes a side.
pub const SIZE: usize = 33;
/// The lowest and highest shaped value on the axes (half a stop a node).
pub const LO: f32 = -12.0;
pub const HI: f32 = 4.0;
/// Added before shaping, so black is the lowest node.
pub const TOE: f32 = 1.0 / 4096.0;

/// The grade's values: [`Grade::default`] is no grade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
    pub contrast: f32,
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
    pub shadows: [f32; 3],
    pub midtones: [f32; 3],
    pub highlights: [f32; 3],
    pub shadows_end: f32,
    pub highlights_start: f32,
    pub split_shadows: [f32; 3],
    pub split_highlights: [f32; 3],
    pub split_balance: f32,
    pub saturation: f32,
}

impl Default for Grade {
    fn default() -> Grade {
        Grade {
            slope: [1.0; 3],
            offset: [0.0; 3],
            power: [1.0; 3],
            contrast: 1.0,
            lift: [0.0; 3],
            gamma: [1.0; 3],
            gain: [1.0; 3],
            shadows: [1.0; 3],
            midtones: [1.0; 3],
            highlights: [1.0; 3],
            shadows_end: 0.3,
            highlights_start: 0.55,
            split_shadows: [0.5; 3],
            split_highlights: [0.5; 3],
            split_balance: 0.0,
            saturation: 1.0,
        }
    }
}

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

fn luma(c: [f64; 3]) -> f64 {
    c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2]
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = if b > a { ((x - a) / (b - a)).clamp(0.0, 1.0) } else { (x >= a) as u8 as f64 };
    t * t * (3.0 - 2.0 * t)
}

/// `base` soft-light blended with `blend` (both 0..1-ish; Pegtop's formula).
fn soft_light(base: f64, blend: f64) -> f64 {
    (1.0 - 2.0 * blend) * base * base + 2.0 * blend * base
}

impl Grade {
    /// Whether this is no grade at all (the tone pass skips it).
    pub fn is_none(&self) -> bool {
        *self == Grade::default()
    }

    /// Steps 1 to 6 on one linear colour (below 0 where saturation takes it: [`Lut::read`] clamps).
    #[allow(clippy::needless_range_loop)] // channel i of the colour and of each value
    pub fn apply(&self, c: [f64; 3]) -> [f64; 3] {
        let g = |v: [f32; 3], i: usize| v[i] as f64;
        let mut c = c.map(|v| v.max(0.0));
        for i in 0..3 {
            // 1. CDL.
            let v = (c[i] * g(self.slope, i) + g(self.offset, i)).max(0.0);
            c[i] = v.powf(g(self.power, i));
            // 2. Contrast around mid gray.
            if self.contrast != 1.0 && c[i] > 0.0 {
                c[i] = 0.18 * (c[i] / 0.18).powf(self.contrast as f64);
            }
            // 3. Lift, gamma, gain.
            let v = (g(self.gain, i) * (c[i] + g(self.lift, i) * (1.0 - c[i]))).max(0.0);
            c[i] = v.powf(1.0 / g(self.gamma, i).max(1e-3));
        }
        // 4. Shadows, midtones, highlights.
        let y = luma(c);
        let ws = 1.0 - smoothstep(0.0, self.shadows_end as f64, y);
        let wh = smoothstep(self.highlights_start as f64, 1.0, y);
        let wm = (1.0 - ws - wh).max(0.0);
        for i in 0..3 {
            c[i] *= g(self.shadows, i) * ws + g(self.midtones, i) * wm + g(self.highlights, i) * wh;
        }
        // 5. Split toning on gamma 2.2 values.
        if self.split_shadows != [0.5; 3] || self.split_highlights != [0.5; 3] {
            let mut p = c.map(|v| v.max(0.0).powf(1.0 / 2.2));
            let t = (luma(p) + self.split_balance as f64 / 100.0).clamp(0.0, 1.0);
            for i in 0..3 {
                let shadows = 0.5 + (g(self.split_shadows, i) - 0.5) * (1.0 - t);
                let highlights = 0.5 + (g(self.split_highlights, i) - 0.5) * t;
                // Soft light holds 1 at 1 but turns back down above it: tone
                // the part up to 1 and carry the rest through as it is.
                let (low, over) = (p[i].min(1.0), (p[i] - 1.0).max(0.0));
                p[i] = soft_light(soft_light(low, shadows), highlights) + over;
            }
            c = p.map(|v| v.max(0.0).powf(2.2));
        }
        // 6. Saturation, left below 0 where it goes there: the table stays
        // straight between nodes and its read clamps after (no corner to round off).
        let y = luma(c);
        c.map(|v| y + (v - y) * self.saturation as f64)
    }
}

/// Light to the table's axis: `light + TOE`'s exponent and mantissa as one
/// number (exact: bits to float, then a power of two).
#[inline(always)]
pub fn shape(light: f32) -> f32 {
    (light.max(0.0) + TOE).to_bits() as f32 * (1.0 / 8_388_608.0) - 127.0
}

/// [`shape`] turned back.
#[inline(always)]
pub fn unshape(s: f32) -> f32 {
    f32::from_bits(((s + 127.0) * 8_388_608.0) as u32) - TOE
}

/// The brightest light the axes reach.
pub fn top() -> f32 {
    unshape(HI)
}

/// A baked grade: [`SIZE`]^3 nodes, red fastest, then green, then blue,
/// each the graded light.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub grade: Grade,
    pub nodes: Vec<[f32; 3]>,
}

impl Lut {
    pub fn bake(grade: &Grade) -> Lut {
        let at = |k: usize| unshape(LO + k as f32 * 0.5) as f64;
        // One blue slice per job: an animated grade bakes every frame.
        let slices = super::parallel::run_each((0..SIZE).collect(), super::parallel::default_threads(), |b| {
            let mut slice = Vec::with_capacity(SIZE * SIZE);
            for g in 0..SIZE {
                for r in 0..SIZE {
                    slice.push(grade.apply([at(r), at(g), at(b)]).map(|v| v as f32));
                }
            }
            slice
        });
        Lut { grade: *grade, nodes: slices.concat() }
    }

    /// The graded light of `c` (linear, not below 0).
    #[inline]
    pub fn read(&self, c: [f32; 3]) -> [f32; 3] {
        // Past the top: read scaled down to it, scaled back up after.
        let m = c[0].max(c[1]).max(c[2]);
        let top = top();
        let k = if m > top { m / top } else { 1.0 };
        let c = if k > 1.0 { c.map(|v| v / k) } else { c };
        let u = c.map(|v| ((shape(v) - LO) * 2.0).clamp(0.0, (SIZE - 1) as f32));
        let i = u.map(|v| (v as usize).min(SIZE - 2));
        let f = [u[0] - i[0] as f32, u[1] - i[1] as f32, u[2] - i[2] as f32];
        let node = |r: usize, g: usize, b: usize| self.nodes[((i[2] + b) * SIZE + i[1] + g) * SIZE + i[0] + r];
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t);
        let c00 = lerp(node(0, 0, 0), node(1, 0, 0), f[0]);
        let c10 = lerp(node(0, 1, 0), node(1, 1, 0), f[0]);
        let c01 = lerp(node(0, 0, 1), node(1, 0, 1), f[0]);
        let c11 = lerp(node(0, 1, 1), node(1, 1, 1), f[0]);
        let c0 = lerp(c00, c10, f[1]);
        let c1 = lerp(c01, c11, f[1]);
        let s: [f32; 3] = lerp(c0, c1, f[2]);
        s.map(|v| v.max(0.0) * k)
    }
}

/// Tables a renderer keeps between frames ([`KEEP`] grades, the last used),
/// so a table is baked again only when a grade's value changes.
#[derive(Default)]
pub struct Luts {
    kept: Vec<Arc<Lut>>,
    /// Tables baked so far.
    pub bakes: usize,
}

/// Grades kept (a few cameras with grades of their own).
pub const KEEP: usize = 4;

impl Luts {
    /// The table of `grade`; `None` for no grade.
    pub fn get(&mut self, grade: &Grade) -> Option<Arc<Lut>> {
        if grade.is_none() {
            return None;
        }
        let lut = match self.kept.iter().position(|l| l.grade == *grade) {
            Some(i) => self.kept.remove(i),
            None => {
                self.bakes += 1;
                Arc::new(Lut::bake(grade))
            }
        };
        self.kept.push(lut.clone());
        if self.kept.len() > KEEP {
            self.kept.remove(0);
        }
        Some(lut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_baked_only_when_a_value_changes() {
        let mut luts = Luts::default();
        assert!(luts.get(&Grade::default()).is_none(), "no grade, no table");
        let warm = Grade { gain: [1.1, 1.0, 0.9], ..Grade::default() };
        let cold = Grade { gain: [0.9, 1.0, 1.1], ..Grade::default() };
        for _ in 0..3 {
            luts.get(&warm);
            luts.get(&cold);
        }
        assert_eq!(luts.bakes, 2, "two grades in turn: each baked once");
        luts.get(&Grade { saturation: 1.01, ..warm });
        assert_eq!(luts.bakes, 3);
    }

    #[test]
    fn shaping_turns_back_and_spans_black_to_sixteen() {
        assert_eq!(shape(0.0), LO);
        assert_eq!(unshape(LO), 0.0);
        assert!((top() - 16.0).abs() < 1e-3, "{}", top());
        // The axis keeps 24 of the float's 32 bits: back within a few millionths.
        for x in [0.0, 1e-5, 0.01, 0.18, 1.0, 3.7, 15.9] {
            let back = unshape(shape(x));
            assert!((back - x).abs() <= x * 4e-6 + 1e-9, "{x} -> {back}");
        }
        // Linear in the light within each half stop (here 0.5..0.707 less the toe).
        let (a, b) = (unshape(-1.0), unshape(-0.5));
        let mid = shape((a + b) * 0.5);
        assert!((mid - -0.75).abs() < 1e-5, "{mid}");
    }

    #[test]
    fn no_grade_reads_back_the_light() {
        let lut = Lut::bake(&Grade::default());
        for c in [[0.0, 0.0, 0.0], [0.18, 0.18, 0.18], [1.0, 0.3, 0.02], [5.0, 12.0, 0.7], [40.0, 3.0, 1.0]] {
            let got = lut.read(c);
            for j in 0..3 {
                assert!((got[j] - c[j]).abs() <= c[j] * 2e-5 + 1e-6, "{c:?} -> {got:?}");
            }
        }
    }

    #[test]
    fn each_step_does_what_it_says() {
        let gray = [0.18; 3];
        let g = |grade: Grade, c: [f64; 3]| grade.apply(c);
        // CDL slope 2 doubles; contrast leaves mid gray, spreads around it.
        assert_eq!(g(Grade { slope: [2.0; 3], ..Grade::default() }, gray), [0.36; 3]);
        let hard = Grade { contrast: 1.5, ..Grade::default() };
        assert!((g(hard, gray)[0] - 0.18).abs() < 1e-12);
        assert!(g(hard, [0.72; 3])[0] > 0.72 * 1.9 && g(hard, [0.045; 3])[0] < 0.045 / 1.9);
        // Lift raises black, leaves 1.
        let lift = Grade { lift: [0.1; 3], ..Grade::default() };
        let (black, white) = (g(lift, [0.0; 3]), g(lift, [1.0; 3]));
        assert!((black[0] - 0.1).abs() < 1e-7 && (white[0] - 1.0).abs() < 1e-12, "{black:?} {white:?}");
        // Shadows tint the dark only.
        let blue = Grade { shadows: [0.5, 0.5, 1.5], ..Grade::default() };
        let dark = g(blue, [0.01; 3]);
        assert!(dark[2] > dark[0] * 2.5, "{dark:?}");
        assert_eq!(g(blue, [2.0; 3]), [2.0; 3], "past highlights-start to 1: untouched");
        // Saturation 0: gray at the luminance.
        let c = g(Grade { saturation: 0.0, ..Grade::default() }, [1.0, 0.2, 0.1]);
        assert!((c[0] - c[2]).abs() < 1e-12 && (c[0] - luma([1.0, 0.2, 0.1])).abs() < 1e-12);
        // Split toning warms the highlights.
        let warm = g(Grade { split_highlights: [0.8, 0.5, 0.3], ..Grade::default() }, [0.7; 3]);
        assert!(warm[0] > 0.7 && warm[2] < 0.7, "{warm:?}");
    }

    #[test]
    fn split_toning_never_darkens_or_flips_bright_light() {
        let warm = Grade { split_highlights: [0.8, 0.5, 0.3], ..Grade::default() };
        let mut last = [0.0; 3];
        for k in 0..400 {
            let v = k as f64 * 0.05;
            let c = warm.apply([v; 3]);
            for i in 0..3 {
                assert!(c[i] >= last[i] - 1e-12, "channel {i} fell at {v}: {c:?} after {last:?}");
            }
            if v > 1.0 {
                assert!(c[0] >= c[2], "warm highlights went cold at {v}: {c:?}");
            }
            last = c;
        }
    }

    #[test]
    fn the_table_follows_the_grade_between_nodes() {
        // The worst difference, in 8-bit sRGB levels of light clamped to 0..1, over a spread of colours.
        let levels = |grade: &Grade| {
            let lut = Lut::bake(grade);
            let level = |v: f64| {
                let v = v.clamp(0.0, 1.0);
                255.0 * if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
            };
            let mut worst = 0.0f64;
            for k in 0..2000 {
                let c = [(k % 23) as f32 * 0.04, (k % 7) as f32 * 0.11, (k % 13) as f32 * 0.07].map(|v| v * 0.9);
                let (want, got) = (grade.apply(c.map(|v| v as f64)), lut.read(c));
                for j in 0..3 {
                    worst = worst.max((level(got[j] as f64) - level(want[j])).abs());
                }
            }
            worst
        };
        let smooth = Grade { contrast: 1.3, gain: [1.1, 1.0, 0.9], lift: [0.0, 0.0, 0.02], ..Grade::default() };
        let smooth = levels(&smooth);
        // Saturation past 1 takes channels below 0: straight in the table, clamped after.
        let vivid = levels(&Grade { saturation: 1.4, ..Grade::default() });
        let toned = Grade {
            shadows: [0.9, 1.0, 1.2],
            highlights: [1.1, 1.0, 0.9],
            split_shadows: [0.4, 0.5, 0.6],
            split_highlights: [0.6, 0.5, 0.4],
            ..Grade::default()
        };
        let toned = levels(&toned);
        // Measured: 0.88, 0.002 and 0.88 of a level: under one everywhere.
        assert!(smooth < 1.0 && vivid < 0.01 && toned < 1.0, "{smooth} {vivid} {toned}");
    }
}
