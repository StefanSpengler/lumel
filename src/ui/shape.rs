//! The UI's shaped drawing: rounded boxes (a radius per corner), border
//! rings (a width and color per side), blurred outer and inner shadows,
//! linear gradients, images, and the mix-back that ends an opacity or
//! rounded-clip group. Each [`Shape`] covers a pixel rectangle and every
//! pixel gets a color and an alpha from whole-number maths only, which
//! `ps_ui_shape` in `gpu/shaders.hlsl` repeats line for line: the card and
//! the CPU give the same pixels to the bit (`tests/ui_shapes_gpu.rs`). The
//! blend is the rectangles' rule (`draw.rs`).
//!
//! Why these methods:
//! - **Edges: a signed distance to the rounded box**, in 1/32 pixel, and
//!   coverage = how far the pixel's middle is inside, over one pixel. One
//!   square root per pixel near a corner, smooth at any radius, and no
//!   supersampling grid to choose; per-corner radii are a quadrant pick.
//! - **Blur: the analytic Gaussian of a rounded box** (integrate the box's
//!   rows exactly with the normal curve's integral, and the columns with 4
//!   samples). Exact for straight edges, close at corners, and the cost does
//!   not grow with the blur, unlike blurring a drawn mask. The curve and its
//!   integral are tables made once from series ([`tables`]), uploaded to the
//!   card, so both read the same numbers.
//! - **Gradients: premultiplied interpolation in sRGB** between up to 8
//!   stops, along a direction from an angle like CSS's: a stop with zero
//!   alpha fades without a dark fringe.
//! - **Images: one atlas, a per-column and per-row texel map** made on the CPU
//!   (`images::maps`: fit, fill and 9-slice are only maps), then bilinear on
//!   premultiplied texels in whole numbers on both renderers.
//! - **Groups: mix back the picture saved before the children**:
//!   `out = mix(saved, drawn, opacity x clip coverage)`. That is exactly an
//!   offscreen layer composited with opacity, and clips text, images and
//!   shapes alike to a rounded parent, with no layer buffers.

/// Sub-pixel units per pixel for shape coordinates.
pub const SUB: i32 = 16;
/// The largest radius, blur or border, in pixels (keeps the maths in 32 bits).
pub const MOST_PX: f32 = 1024.0;
/// Most gradient stops on one shape.
pub const STOPS: usize = 8;

/// What a shape computes per pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    /// Inside box `a`.
    Fill = 0,
    /// Inside `a` but not inside `b`, on the sides in `side_mask`.
    Ring = 1,
    /// The blurred shadow of `a`, outside box `b` (the element).
    Shadow = 2,
    /// Inside `b`, where the blurred box `a` doesn't reach (an inner shadow).
    Inner = 3,
    /// Mixes the saved picture back: by `255 - opacity x coverage of a`.
    Restore = 4,
    /// A line with round ends: from (`a.rect[0]`, `a.rect[1]`) to
    /// (`a.rect[2]`, `a.rect[3]`), `a.radii[0]` sub-pixels each side of it.
    Segment = 5,
}

/// The longest line a [`ShapeKind::Segment`] draws, in pixels (keeps its maths in 32 bits).
pub const LONGEST_LINE: f32 = 2048.0;

/// How much of pixel (`x`, `y`) line `b` covers (see [`ShapeKind::Segment`]): 0..=4096.
/// Distance to the line between its ends, or to the nearer end beyond them.
/// The products are taken in 1/8 pixels so a 2048-pixel line stays in 32
/// bits; the distance comes out in sub-pixels.
pub fn segment_cover(b: &RoundBox, x: i32, y: i32) -> i32 {
    let [ax, ay, bx, by] = b.rect.map(|v| v >> 1);
    let (px, py) = (x * 8 + 4, y * 8 + 4);
    let (dx, dy, vx, vy) = (bx - ax, by - ay, px - ax, py - ay);
    let len2 = dx * dx + dy * dy;
    let along = vx * dx + vy * dy;
    let d = if along <= 0 || len2 == 0 {
        isqrt(4 * (vx * vx + vy * vy) as u32)
    } else if along >= len2 {
        let (wx, wy) = (px - bx, py - by);
        isqrt(4 * (wx * wx + wy * wy) as u32)
    } else {
        2 * (vx * dy - vy * dx).abs() / isqrt(len2 as u32).max(1)
    };
    (16 - 2 * (d - b.radii[0])).clamp(0, 32) * 128
}

/// A rounded box in sub-pixels: x0, y0, x1, y1, and radii top-left,
/// top-right, bottom-right, bottom-left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoundBox {
    pub rect: [i32; 4],
    pub radii: [i32; 4],
}

impl RoundBox {
    /// A box from a pixel rectangle and radii in pixels (clamped to fit).
    pub fn from_px(rect: [f32; 4], radii: [f32; 4]) -> RoundBox {
        let s = |v: f32| (v * SUB as f32).round() as i32;
        let rect = rect.map(s);
        let most = ((rect[2] - rect[0]).min(rect[3] - rect[1]) / 2).clamp(0, s(MOST_PX));
        RoundBox { rect, radii: radii.map(|r| s(r.max(0.0)).min(most)) }
    }
}

/// Where a shape's color comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paint {
    /// One color: 8-bit sRGB and alpha.
    Solid([u8; 4]),
    /// `dir` is (sin, -cos) of the angle times 4096; stops are (place 0..=65536, color).
    Gradient { dir: [i32; 2], stops: Vec<(i32, [u8; 4])> },
    /// An image of the atlas at `at` (x, y, w, h texels), read at the texel
    /// each column and row maps to (1/256 texels from the image's corner),
    /// times `tint`.
    Image { at: [u32; 4], columns: Vec<i32>, rows: Vec<i32>, tint: [u8; 4] },
}

/// One shaped thing to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// The pixels it touches: x0, y0, x1, y1 (inside the picture and the clip).
    pub area: [i32; 4],
    pub kind: ShapeKind,
    pub a: RoundBox,
    pub b: RoundBox,
    /// The blur's sigma in sub-pixels (shadows).
    pub sigma: i32,
    /// Border widths in sub-pixels (top, right, bottom, left) and which sides this ring draws (bits 0..4).
    pub widths: [i32; 4],
    pub sides: u32,
    pub paint: Paint,
    /// A restore's opacity (0..=255) and whether `a` cuts it (else the whole area).
    pub opacity: u32,
    pub clip_shape: bool,
}

impl Shape {
    pub fn new(kind: ShapeKind, area: [i32; 4], a: RoundBox, paint: Paint) -> Shape {
        Shape {
            area,
            kind,
            a,
            b: RoundBox::default(),
            sigma: 0,
            widths: [0; 4],
            sides: 15,
            paint,
            opacity: 255,
            clip_shape: false,
        }
    }
}

/// The normal curve's integral and the curve, as 16-bit fractions:
/// `phi[k]` = P(Z < (k - 1024) / 256), `gauss[k]` = density at k / 256.
pub struct Tables {
    pub phi: Vec<u32>,
    pub gauss: Vec<u32>,
}

/// Made once from series with only adds, multiplies and divides, so every
/// PC makes the same numbers.
pub fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let erf = |x: f64| {
            // 2/sqrt(pi) * sum (-1)^n x^(2n+1) / (n! (2n+1)); enough terms for |x| <= 3.
            let (mut term, mut sum) = (x, 0.0);
            for n in 0..120 {
                sum += term / (2 * n + 1) as f64;
                term *= -x * x / (n + 1) as f64;
            }
            sum * std::f64::consts::FRAC_2_SQRT_PI
        };
        let exp_neg = |y: f64| {
            // e^-y for y >= 0: the series of e^(y/1024), squared ten times, inverted.
            let z = y / 1024.0;
            let (mut term, mut sum) = (1.0, 0.0);
            for n in 1..30 {
                sum += term;
                term *= z / n as f64;
            }
            (0..10).fold(sum, |s, _| s * s).recip()
        };
        let phi = (0..=2048)
            .map(|k| {
                let z = (k as f64 - 1024.0) / 256.0;
                (65536.0 * 0.5 * (1.0 + erf(z * std::f64::consts::FRAC_1_SQRT_2))).round().clamp(0.0, 65536.0) as u32
            })
            .collect();
        let gauss = (0..=1024)
            .map(|k| {
                let z = k as f64 / 256.0;
                (65536.0 * 0.398_942_280_401_432_7 * exp_neg(z * z / 2.0)).round() as u32
            })
            .collect();
        Tables { phi, gauss }
    })
}

/// Floor of the square root (the card: a float root, then corrected).
fn isqrt(n: u32) -> i32 {
    let mut r = (n as f32).sqrt() as u32;
    while r > 0 && r * r > n {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r as i32
}

/// Signed distance from (`px`, `py`) (sub-pixels) to the box's edge, in 1/32
/// pixel, positive outside.
fn distance(b: &RoundBox, px: i32, py: i32) -> i32 {
    let [x0, y0, x1, y1] = b.rect;
    let qx = (2 * px - (x0 + x1)).abs() - (x1 - x0);
    let qy = (2 * py - (y0 + y1)).abs() - (y1 - y0);
    let corner = match (2 * px >= x0 + x1, 2 * py >= y0 + y1) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    };
    let r = 2 * b.radii[corner];
    let (ax, ay) = (qx + r, qy + r);
    let (ox, oy) = (ax.clamp(0, r + 64) as u32, ay.clamp(0, r + 64) as u32);
    isqrt(ox * ox + oy * oy) + ax.max(ay).min(0) - r
}

/// How much of pixel (`x`, `y`) is inside the box: 0..=4096.
pub fn cover(b: &RoundBox, x: i32, y: i32) -> i32 {
    (16 - distance(b, x * SUB + 8, y * SUB + 8)).clamp(0, 32) * 128
}

/// The normal integral at `v` over `s` (both half sub-pixels), 0..=65536.
fn phi(t: &Tables, v: i32, s: i32) -> i32 {
    let v = v.clamp(-4 * s, 4 * s);
    t.phi[(1024 + v * 256 / s).clamp(0, 2048) as usize] as i32
}

/// How much of box `b` blurred by `sigma` (sub-pixels) reaches pixel (x, y): 0..=4096.
pub fn blurred(t: &Tables, b: &RoundBox, sigma: i32, x: i32, y: i32) -> i32 {
    let s = 2 * sigma.max(1);
    let [x0, y0, x1, y1] = b.rect;
    let px = 2 * (x * SUB + 8) - (x0 + x1);
    let py = 2 * (y * SUB + 8) - (y0 + y1);
    let (hw, hh) = (x1 - x0, y1 - y0);
    let (start, end) = ((-3 * s).clamp(py - hh, py + hh), (3 * s).clamp(py - hh, py + hh));
    let span = end - start;
    let mut sum = 0;
    for i in 0..4 {
        let at = start + (2 * i + 1) * span / 8;
        let w = t.gauss[(at.abs() * 256 / s).min(1024) as usize] as i32 * span / (4 * s);
        let row = py - at;
        let (left, right) = match row < 0 {
            true => (2 * b.radii[0], 2 * b.radii[1]),
            false => (2 * b.radii[3], 2 * b.radii[2]),
        };
        let curve = |r: i32| {
            let d = (hh - r - row.abs()).min(0).max(-r);
            hw - r + isqrt((r * r - d * d) as u32)
        };
        let across = phi(t, px + curve(left), s) - phi(t, px - curve(right), s);
        sum += (across >> 4) * w;
    }
    (sum >> 16).clamp(0, 4096)
}

/// The side (0 top, 1 right, 2 bottom, 3 left) a ring pixel belongs to: the
/// one it is deepest into relative to that side's width (joins run corner to corner).
fn side_of(rect: &[i32; 4], widths: &[i32; 4], px: i32, py: i32) -> u32 {
    let d = [py - rect[1], rect[2] - px, rect[3] - py, px - rect[0]].map(|v| v.clamp(0, 65535));
    let mut best = 4;
    for i in 0..4 {
        if widths[i] > 0 && (best == 4 || d[i] * widths[best] < d[best] * widths[i]) {
            best = i;
        }
    }
    best as u32
}

/// A gradient's color at pixel (x, y) of box `b`, premultiplied then back.
fn gradient(b: &RoundBox, dir: [i32; 2], stops: &[(i32, [u8; 4])], x: i32, y: i32) -> [i32; 4] {
    let [x0, y0, x1, y1] = b.rect;
    let dx = (2 * (x * SUB + 8) - (x0 + x1)) >> 4;
    let dy = (2 * (y * SUB + 8) - (y0 + y1)) >> 4;
    let (w, h) = ((x1 - x0) >> 3, (y1 - y0) >> 3);
    let mut length = (w * dir[0]).abs() + (h * dir[1]).abs();
    let mut q = (dx * dir[0] + dy * dir[1] + length / 2).clamp(0, length.max(0));
    while length >= 1 << 23 {
        (length, q) = (length >> 1, q >> 1);
    }
    let t = match length > 0 {
        true => (((q << 8) / length) << 8) + ((((q << 8) % length) << 8) / length),
        false => 0,
    };
    let n = stops.len();
    let pre = |c: [u8; 4]| {
        let a = c[3] as i32;
        [c[0] as i32 * a, c[1] as i32 * a, c[2] as i32 * a, a]
    };
    let (mut lo, mut hi, mut f) = (0, 0, 0);
    if t >= stops[n - 1].0 {
        (lo, hi) = (n - 1, n - 1);
    } else if t > stops[0].0 {
        let i = (0..n - 1).find(|&i| t < stops[i + 1].0).unwrap_or(n - 2);
        (lo, hi) = (i, i + 1);
        let width = stops[i + 1].0 - stops[i].0;
        f = if width > 0 { (t - stops[i].0) * 256 / width } else { 256 };
    }
    // Mixed at 256 times the size, so the color comes back from the exact ratio.
    let (p, r) = (pre(stops[lo].1), pre(stops[hi].1));
    let mix = |k: usize| p[k] * 256 + (r[k] - p[k]) * f;
    let a = mix(3);
    let un = |k: usize| if a > 0 { ((mix(k) + a / 2) / a).min(255) } else { 0 };
    [un(0), un(1), un(2), (a + 128) >> 8]
}

/// A premultiplied atlas texel (r, g, b, a).
fn texel(atlas: &Atlas, x: i32, y: i32) -> [i32; 4] {
    let p = atlas.pixels[y as usize * atlas.width as usize + x as usize];
    [(p & 255) as i32, (p >> 8 & 255) as i32, (p >> 16 & 255) as i32, (p >> 24) as i32]
}

/// The image's color at map values (u, v) (1/256 texels), bilinear, tinted.
fn image(atlas: &Atlas, at: [u32; 4], u: i32, v: i32, tint: [u8; 4]) -> [i32; 4] {
    let (w, h) = (at[2] as i32, at[3] as i32);
    let (u, v) = (u - 128, v - 128);
    let (fx, fy) = (u & 255, v & 255);
    let (i0, j0) = ((u >> 8).clamp(0, w - 1), (v >> 8).clamp(0, h - 1));
    let (i1, j1) = (((u >> 8) + 1).clamp(0, w - 1), ((v >> 8) + 1).clamp(0, h - 1));
    let (ax, ay) = (at[0] as i32, at[1] as i32);
    let (c00, c10) = (texel(atlas, ax + i0, ay + j0), texel(atlas, ax + i1, ay + j0));
    let (c01, c11) = (texel(atlas, ax + i0, ay + j1), texel(atlas, ax + i1, ay + j1));
    let mut out = [0; 4];
    for k in 0..4 {
        let top = c00[k] * (256 - fx) + c10[k] * fx;
        let bottom = c01[k] * (256 - fx) + c11[k] * fx;
        out[k] = (top * (256 - fy) + bottom * fy + 32768) >> 16;
    }
    let a = (out[3] * tint[3] as i32 + 127) / 255;
    let un = |k: usize| match out[3] > 0 {
        true => ((out[k] * 255 + out[3] / 2) / out[3]).min(255) * tint[k] as i32 / 255,
        false => 0,
    };
    [un(0), un(1), un(2), a]
}

/// The UI's images, packed in one texture: 0xAABBGGRR premultiplied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    /// Changes whenever the pixels do (the card uploads again).
    pub version: u64,
}

/// The color (r, g, b) and alpha (0..=255) shape `s` puts on pixel (x, y);
/// for a restore, the alpha the saved picture comes back with.
pub fn pixel(s: &Shape, t: &Tables, atlas: &Atlas, x: i32, y: i32) -> ([i32; 3], i32) {
    let cov = match s.kind {
        ShapeKind::Fill => cover(&s.a, x, y),
        ShapeKind::Ring => {
            let ring = (cover(&s.a, x, y) - cover(&s.b, x, y)).max(0);
            match s.sides == 15 || s.sides >> side_of(&s.a.rect, &s.widths, x * SUB + 8, y * SUB + 8) & 1 == 1 {
                true => ring,
                false => 0,
            }
        }
        ShapeKind::Shadow => (blurred(t, &s.a, s.sigma, x, y) * (4096 - cover(&s.b, x, y)) + 2048) >> 12,
        ShapeKind::Inner => (cover(&s.b, x, y) * (4096 - blurred(t, &s.a, s.sigma, x, y)) + 2048) >> 12,
        ShapeKind::Segment => segment_cover(&s.a, x, y),
        ShapeKind::Restore => {
            let cov = if s.clip_shape { cover(&s.a, x, y) } else { 4096 };
            let m = (s.opacity as i32 * cov + 2048) >> 12;
            return ([0; 3], 255 - m);
        }
    };
    let c = match &s.paint {
        Paint::Solid(c) => c.map(i32::from),
        Paint::Gradient { dir, stops } => gradient(&s.a, *dir, stops, x, y),
        Paint::Image { at, columns, rows, tint } => {
            let (u, v) = (columns[(x - s.area[0]) as usize], rows[(y - s.area[1]) as usize]);
            image(atlas, *at, u, v, *tint)
        }
    };
    ([c[0], c[1], c[2]], (c[3] * cov + 2048) >> 12)
}

/// Pixels `b` covers fully, as two bands crossing in its middle: the rows clear of its
/// corners (the largest radius plus a pixel in) from a pixel inside each side, and the
/// columns clear of them from a pixel inside its top and bottom. There its edge is straight.
fn fully_inside(b: &RoundBox) -> [[i32; 4]; 2] {
    let m = b.radii.into_iter().max().unwrap_or(0) + SUB;
    let [x0, y0, x1, y1] = b.rect;
    // Pixel x qualifies when x*16 + 8 >= x0 + m and x*16 + 8 <= x1 - m.
    let first = |v: i32, m: i32| (v + m - 8 + SUB - 1).div_euclid(SUB);
    let last = |v: i32, m: i32| (v - m - 8).div_euclid(SUB) + 1;
    [
        [first(x0, SUB), first(y0, m), last(x1, SUB), last(y1, m)],
        [first(x0, m), first(y0, SUB), last(x1, m), last(y1, SUB)],
    ]
}

/// The middle bands of a shape and the color it puts there (none: it leaves them alone).
type Middle = ([[i32; 4]; 2], Option<[u8; 4]>);

/// What shape `s` does in the middle bands of a box ([`fully_inside`]), without working
/// out each pixel: a one-color fill puts its color there, and a ring or shadow (inside its
/// box `b`) or a restore at full opacity (inside its clip, or anywhere without one) leaves it alone.
fn plain_middle(s: &Shape) -> Option<Middle> {
    match (s.kind, &s.paint) {
        (ShapeKind::Fill, Paint::Solid(c)) => Some((fully_inside(&s.a), Some(*c))),
        (ShapeKind::Ring | ShapeKind::Shadow, _) => Some((fully_inside(&s.b), None)),
        (ShapeKind::Restore, _) if s.opacity == 255 => match s.clip_shape {
            true => Some((fully_inside(&s.a), None)),
            false => Some(([s.area; 2], None)),
        },
        _ => None,
    }
}

/// Draws `shapes` in order onto `pixels` (`0x00RRGGBB`, `width` wide); a
/// restore mixes `saved` back in: the picture of that rectangle when its group began.
pub fn paint_shapes(
    shapes: &[Shape],
    atlas: &Atlas,
    pixels: &mut [u32],
    width: usize,
    saved: Option<([i32; 4], &[u32])>,
) {
    let t = tables();
    let blend = super::draw::blend;
    for s in shapes {
        let [x0, y0, x1, y1] = s.area;
        let middle = plain_middle(s);
        let put = |pixels: &mut [u32], i: usize, x: i32, y: i32, (c, a): ([i32; 3], i32)| {
            if a == 0 {
                return;
            }
            let p = pixels[i];
            let src = match (s.kind, saved) {
                (ShapeKind::Restore, Some((r, saved))) => {
                    let b = saved[((y - r[1]) * (r[2] - r[0]) + x - r[0]) as usize];
                    [(b >> 16 & 255) as i32, (b >> 8 & 255) as i32, (b & 255) as i32]
                }
                _ => c,
            };
            let a = a as u8;
            let ch = |k: usize, shift: u32| blend(src[k] as u8, (p >> shift & 255) as u8, a) as u32;
            pixels[i] = ch(0, 16) << 16 | ch(1, 8) << 8 | ch(2, 0);
        };
        for y in y0..y1 {
            // This row's plain middle columns (none when the row misses it).
            let band = middle.and_then(|(bands, color)| {
                let [mx0, _, mx1, _] = bands.into_iter().find(|b| y >= b[1] && y < b[3] && b[0] < b[2])?;
                let m0 = mx0.clamp(x0, x1);
                Some((m0, mx1.clamp(m0, x1), color))
            });
            let (m0, m1, color) = band.unwrap_or((x1, x1, None));
            let row = y as usize * width;
            for x in (x0..m0).chain(m1..x1) {
                put(pixels, row + x as usize, x, y, pixel(s, t, atlas, x, y));
            }
            match color {
                // Opaque: the blend keeps the color as it is.
                Some(c) if c[3] == 255 => {
                    let packed = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
                    pixels[row + m0 as usize..row + m1 as usize].fill(packed);
                }
                Some(c) => {
                    for x in m0..m1 {
                        put(pixels, row + x as usize, x, y, ([c[0] as i32, c[1] as i32, c[2] as i32], c[3] as i32));
                    }
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;
