//! Glyph outlines from the `loca` and `glyf` tables: simple glyphs (contours
//! of on- and off-curve points) and composite glyphs (other glyphs moved,
//! scaled or turned, nested at most [`MAX_DEPTH`] deep). Every glyph is read
//! once when the font loads, so a damaged glyph is an error then, not later.

use super::read::Table;

/// Composite glyphs may nest this deep; deeper is taken as a loop.
pub const MAX_DEPTH: usize = 8;
/// Most points one composite glyph may add up to (a simple glyph has at most 65,535).
pub const MAX_POINTS: usize = 65_536;
/// Most points a whole font may add up to (big CJK fonts have about 3 million).
pub const MAX_FONT_POINTS: usize = 8_000_000;

/// One glyph's contours in font units (y up): points with an on-curve flag,
/// and the index one past each contour's last point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub points: Vec<(f32, f32, bool)>,
    pub ends: Vec<usize>,
}

/// A quadratic curve from `from` through control `ctrl` to `to` (a straight
/// line has its control halfway).
pub type Segment = [(f32, f32); 3];

impl Outline {
    /// The smallest box around every point: (x min, y min, x max, y max), or None if empty.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let first = self.points.first()?;
        Some(self.points.iter().fold((first.0, first.1, first.0, first.1), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        }))
    }

    /// Every contour as closed quadratic segments: between two off-curve
    /// points sits an implied on-curve point halfway.
    pub fn segments(&self) -> Vec<Segment> {
        let mut out = Vec::new();
        let mut start = 0;
        for &end in &self.ends {
            let c = &self.points[start..end];
            start = end;
            if c.is_empty() {
                continue;
            }
            let mid = |a: (f32, f32, bool), b: (f32, f32, bool)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
            // Start at an on-curve point (or between the first two off-curve ones).
            let first_on = c.iter().position(|p| p.2);
            let (begin, first) = match first_on {
                Some(i) => ((c[i].0, c[i].1), i + 1),
                None => (mid(c[0], c[c.len() - 1]), 0),
            };
            let mut at = begin;
            let mut ctrl: Option<(f32, f32)> = None;
            for k in 0..c.len() {
                let p = c[(first + k) % c.len()];
                let xy = (p.0, p.1);
                match (p.2, ctrl) {
                    (true, None) => {
                        out.push([at, ((at.0 + xy.0) * 0.5, (at.1 + xy.1) * 0.5), xy]);
                        at = xy;
                    }
                    (true, Some(q)) => {
                        out.push([at, q, xy]);
                        at = xy;
                        ctrl = None;
                    }
                    (false, None) => ctrl = Some(xy),
                    (false, Some(q)) => {
                        let m = ((q.0 + xy.0) * 0.5, (q.1 + xy.1) * 0.5);
                        out.push([at, q, m]);
                        at = m;
                        ctrl = Some(xy);
                    }
                }
            }
            // Close the contour back to where it began.
            match ctrl {
                Some(q) => out.push([at, q, begin]),
                None if at != begin => out.push([at, ((at.0 + begin.0) * 0.5, (at.1 + begin.1) * 0.5), begin]),
                None => {}
            }
        }
        out
    }
}

/// Every glyph's outline, glyph 0 first.
pub fn parse(loca: Table, glyf: Table, glyph_count: usize, long_offsets: bool) -> Result<Vec<Outline>, String> {
    let mut offsets = Vec::with_capacity(glyph_count + 1);
    for i in 0..=glyph_count {
        let o = if long_offsets { loca.u32(i * 4)? as usize } else { loca.u16(i * 2)? as usize * 2 };
        if let Some(&last) = offsets.last() {
            if o < last {
                return Err(format!("the loca table goes backwards at glyph {i}"));
            }
        }
        offsets.push(o);
    }
    if offsets[glyph_count] > glyf.bytes.len() {
        return Err(format!(
            "the loca table points past the end of the glyf table ({} > {} bytes)",
            offsets[glyph_count],
            glyf.bytes.len()
        ));
    }
    let data = |g: usize| Table::new("glyf", &glyf.bytes[offsets[g]..offsets[g + 1]]);
    let mut done: Vec<Option<Outline>> = vec![None; glyph_count];
    let mut total = 0;
    let mut all = Vec::with_capacity(glyph_count);
    for g in 0..glyph_count {
        let o = outline(g, &data, &mut done, glyph_count, 0)?;
        total += o.points.len();
        if total > MAX_FONT_POINTS {
            return Err(format!("its glyphs add up to more than {MAX_FONT_POINTS} points"));
        }
        all.push(o);
    }
    Ok(all)
}

fn outline<'a>(
    g: usize,
    data: &impl Fn(usize) -> Table<'a>,
    done: &mut Vec<Option<Outline>>,
    glyph_count: usize,
    depth: usize,
) -> Result<Outline, String> {
    if let Some(o) = &done[g] {
        return Ok(o.clone());
    }
    let t = data(g);
    if t.bytes.is_empty() {
        return Ok(Outline::default()); // a glyph with no outline (a space)
    }
    let contours = t.i16(0)?;
    let o = if contours >= 0 {
        simple(t, contours as usize).map_err(|e| format!("glyph {g}: {e}"))?
    } else {
        if depth >= MAX_DEPTH {
            return Err(format!("glyph {g}: composite glyphs nest more than {MAX_DEPTH} deep (a loop?)"));
        }
        composite(t, data, done, glyph_count, depth).map_err(|e| format!("glyph {g}: {e}"))?
    };
    done[g] = Some(o.clone());
    Ok(o)
}

fn simple(t: Table, contours: usize) -> Result<Outline, String> {
    let mut ends = Vec::with_capacity(contours);
    for c in 0..contours {
        let end = t.u16(10 + c * 2)? as usize + 1;
        if ends.last().is_some_and(|&last| end <= last) {
            return Err(format!("contour {c} ends before the one before it"));
        }
        ends.push(end);
    }
    let count = ends.last().copied().unwrap_or(0);
    let instructions = t.u16(10 + contours * 2)? as usize;
    let mut at = 12 + contours * 2 + instructions;
    // At least one byte of flags per point must be there before reserving anything.
    t.slice(at, count)?;
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let f = t.u8(at)?;
        at += 1;
        let repeat = if f & 8 != 0 {
            at += 1;
            t.u8(at - 1)? as usize
        } else {
            0
        };
        for _ in 0..=repeat.min(count - flags.len() - 1) {
            flags.push(f);
        }
    }
    let mut read_axis = |short: u8, same: u8| -> Result<Vec<f32>, String> {
        let mut v = 0i64;
        let mut out = Vec::with_capacity(count);
        for &f in &flags {
            if f & short != 0 {
                let d = t.u8(at)? as i64;
                at += 1;
                v += if f & same != 0 { d } else { -d };
            } else if f & same == 0 {
                v += t.i16(at)? as i64;
                at += 2;
            }
            // Coordinates are 16-bit in TrueType; further out is damage (and a huge bitmap).
            if v < i16::MIN as i64 || v > i16::MAX as i64 {
                return Err(format!("a point lies at {v}, outside the 16-bit range glyphs use"));
            }
            out.push(v as f32);
        }
        Ok(out)
    };
    let xs = read_axis(2, 16)?;
    let ys = read_axis(4, 32)?;
    let points = (0..count).map(|i| (xs[i], ys[i], flags[i] & 1 != 0)).collect();
    Ok(Outline { points, ends })
}

fn composite<'a>(
    t: Table,
    data: &impl Fn(usize) -> Table<'a>,
    done: &mut Vec<Option<Outline>>,
    glyph_count: usize,
    depth: usize,
) -> Result<Outline, String> {
    const WORDS: u16 = 1;
    const XY_VALUES: u16 = 2;
    const SCALE: u16 = 8;
    const MORE: u16 = 0x20;
    const XY_SCALE: u16 = 0x40;
    const TWO_BY_TWO: u16 = 0x80;
    const SCALED_OFFSET: u16 = 0x800;
    let f2dot14 = |at: usize| -> Result<f32, String> { Ok(t.i16(at)? as f32 / 16384.0) };
    let mut out = Outline::default();
    let mut at = 10;
    loop {
        let (flags, child) = (t.u16(at)?, t.u16(at + 2)? as usize);
        at += 4;
        if child >= glyph_count {
            return Err(format!("a part is glyph {child}, but the font has {glyph_count}"));
        }
        let (a1, a2) = match (flags & WORDS != 0, flags & XY_VALUES != 0) {
            (true, true) => (t.i16(at)? as i32, t.i16(at + 2)? as i32),
            (true, false) => (t.u16(at)? as i32, t.u16(at + 2)? as i32),
            (false, true) => (t.u8(at)? as i8 as i32, t.u8(at + 1)? as i8 as i32),
            (false, false) => (t.u8(at)? as i32, t.u8(at + 1)? as i32),
        };
        at += if flags & WORDS != 0 { 4 } else { 2 };
        let m = if flags & SCALE != 0 {
            let s = f2dot14(at)?;
            at += 2;
            [s, 0.0, 0.0, s]
        } else if flags & XY_SCALE != 0 {
            at += 4;
            [f2dot14(at - 4)?, 0.0, 0.0, f2dot14(at - 2)?]
        } else if flags & TWO_BY_TWO != 0 {
            at += 8;
            [f2dot14(at - 8)?, f2dot14(at - 6)?, f2dot14(at - 4)?, f2dot14(at - 2)?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        let part = outline(child, data, done, glyph_count, depth + 1)?;
        let turned: Vec<(f32, f32, bool)> =
            part.points.iter().map(|&(x, y, on)| (m[0] * x + m[2] * y, m[1] * x + m[3] * y, on)).collect();
        let (dx, dy) = if flags & XY_VALUES != 0 {
            let (x, y) = (a1 as f32, a2 as f32);
            if flags & SCALED_OFFSET != 0 {
                (m[0] * x + m[2] * y, m[1] * x + m[3] * y)
            } else {
                (x, y)
            }
        } else {
            // Line up point a1 of what is built so far with point a2 of the part.
            let p = out.points.get(a1 as usize);
            let q = turned.get(a2 as usize);
            match (p, q) {
                (Some(p), Some(q)) => (p.0 - q.0, p.1 - q.1),
                _ => return Err(format!("a part is placed by point {a1} and {a2}, which don't exist")),
            }
        };
        let base = out.points.len();
        if base + turned.len() > MAX_POINTS {
            return Err(format!("its parts add up to more than {MAX_POINTS} points"));
        }
        out.points.extend(turned.into_iter().map(|(x, y, on)| (x + dx, y + dy, on)));
        out.ends.extend(part.ends.iter().map(|e| e + base));
        if flags & MORE == 0 {
            return Ok(out);
        }
    }
}
