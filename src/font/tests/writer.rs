//! A small TrueType writer for tests: builds font files from glyphs given in
//! code, with each table the reader knows (head, hhea, maxp, hmtx, cmap 4 and
//! 12, loca short or long, glyf simple and composite, kern format 0, GPOS
//! pair kerning formats 1 and 2, optionally inside an extension lookup).
//! Independent of the reader, so a round trip tests both. Also used by
//! `tests/text.rs` (through `#[path]`) to write the fonts in `levels/fonts/`.

#![allow(dead_code)]

/// One glyph: its advance and its outline.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub advance: u16,
    pub shape: Shape,
}

#[derive(Clone, Debug, Default)]
pub enum Shape {
    #[default]
    Empty,
    /// Contours of (x, y, on curve).
    Simple(Vec<Vec<(i16, i16, bool)>>),
    Composite(Vec<Part>),
}

/// A part of a composite glyph.
#[derive(Clone, Debug)]
pub struct Part {
    pub glyph: u16,
    /// Offset in font units, or (when `by_points`) the point numbers to line up.
    pub dx: i16,
    pub dy: i16,
    pub by_points: bool,
    /// One scale for both axes, in steps of 1/16384.
    pub scale: Option<i16>,
}

impl Part {
    pub fn at(glyph: u16, dx: i16, dy: i16) -> Part {
        Part { glyph, dx, dy, by_points: false, scale: None }
    }
}

/// GPOS pair kerning, as one subtable of one lookup under the `kern` feature.
#[derive(Clone, Debug)]
pub enum Gpos {
    /// Format 1: (left, right, value).
    Pairs(Vec<(u16, u16, i16)>),
    /// Format 2: (glyph, class) for the left and right glyphs, and values[left class][right class].
    Classes { left: Vec<(u16, u16)>, right: Vec<(u16, u16)>, values: Vec<Vec<i16>> },
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub glyphs: Vec<Glyph>,
    /// Character -> glyph.
    pub chars: Vec<(char, u16)>,
    pub cmap4: bool,
    pub cmap12: bool,
    pub long_loca: bool,
    /// Advances written in hmtx (the rest repeat the last); None = every glyph.
    pub metrics: Option<usize>,
    pub kern: Vec<(u16, u16, i16)>,
    pub gpos: Option<Gpos>,
    /// Put the GPOS subtable inside an extension lookup (type 9).
    pub extension: bool,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            units_per_em: 1000,
            ascender: 800,
            descender: -200,
            line_gap: 0,
            glyphs: Vec::new(),
            chars: Vec::new(),
            cmap4: true,
            cmap12: false,
            long_loca: false,
            metrics: None,
            kern: Vec::new(),
            gpos: None,
            extension: false,
        }
    }
}

fn u16s(out: &mut Vec<u8>, values: &[u16]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn u32s(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

/// Every table of the font, by tag (unsorted, any order).
pub fn tables(spec: &Spec) -> Vec<([u8; 4], Vec<u8>)> {
    let (glyf, loca) = glyf(spec);
    let mut t = vec![
        (*b"head", head(spec)),
        (*b"hhea", hhea(spec)),
        (*b"maxp", {
            let mut m = Vec::new();
            u32s(&mut m, &[0x0000_5000]);
            u16s(&mut m, &[spec.glyphs.len() as u16]);
            m
        }),
        (*b"hmtx", hmtx(spec)),
        (*b"cmap", cmap(spec)),
        (*b"loca", loca),
        (*b"glyf", glyf),
    ];
    if !spec.kern.is_empty() {
        t.push((*b"kern", kern(&spec.kern)));
    }
    if let Some(g) = &spec.gpos {
        t.push((*b"GPOS", gpos(g, spec.extension)));
    }
    t
}

/// A whole font file from its tables: the directory, then each table padded to 4 bytes.
pub fn assemble(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let power = 1u16 << (15 - n.max(1).leading_zeros());
    let mut out = Vec::new();
    u32s(&mut out, &[0x0001_0000]);
    u16s(&mut out, &[n, power * 16, power.trailing_zeros() as u16, n * 16 - power * 16]);
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let sum = data.chunks(4).fold(0u32, |s, c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            s.wrapping_add(u32::from_be_bytes(w))
        });
        out.extend_from_slice(tag);
        u32s(&mut out, &[sum, at as u32, data.len() as u32]);
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        at = 12 + 16 * tables.len() + body.len();
    }
    out.extend_from_slice(&body);
    out
}

pub fn write(spec: &Spec) -> Vec<u8> {
    assemble(tables(spec))
}

fn head(spec: &Spec) -> Vec<u8> {
    let mut h = Vec::new();
    u32s(&mut h, &[0x0001_0000, 0x0001_0000, 0, 0x5f0f_3cf5]);
    u16s(&mut h, &[0, spec.units_per_em]);
    u32s(&mut h, &[0, 0, 0, 0]); // created, modified
    u16s(&mut h, &[0, 0, 0, 0, 0, 8, 2, spec.long_loca as u16, 0]);
    h
}

fn hhea(spec: &Spec) -> Vec<u8> {
    let mut h = Vec::new();
    u32s(&mut h, &[0x0001_0000]);
    u16s(&mut h, &[spec.ascender as u16, spec.descender as u16, spec.line_gap as u16]);
    let max = spec.glyphs.iter().map(|g| g.advance).max().unwrap_or(0);
    u16s(&mut h, &[max, 0, 0, max, 1, 0, 0, 0, 0, 0, 0, 0]);
    u16s(&mut h, &[spec.metrics.unwrap_or(spec.glyphs.len()) as u16]);
    h
}

fn hmtx(spec: &Spec) -> Vec<u8> {
    let long = spec.metrics.unwrap_or(spec.glyphs.len());
    let mut h = Vec::new();
    for (i, g) in spec.glyphs.iter().enumerate() {
        if i < long {
            u16s(&mut h, &[g.advance, 0]);
        } else {
            u16s(&mut h, &[0]);
        }
    }
    h
}

fn cmap(spec: &Spec) -> Vec<u8> {
    let mut chars = spec.chars.clone();
    chars.sort();
    let mut subtables: Vec<(u16, u16, Vec<u8>)> = Vec::new();
    if spec.cmap4 {
        // One segment per character (the reader joins runs), each through the glyph id array.
        let bmp: Vec<(u16, u16)> =
            chars.iter().filter(|c| (c.0 as u32) < 0xffff).map(|&(c, g)| (c as u16, g)).collect();
        let segs = bmp.len() + 1;
        let mut s = Vec::new();
        let length = 16 + segs * 8 + bmp.len() * 2;
        u16s(&mut s, &[4, length as u16, 0, segs as u16 * 2, 0, 0, 0]);
        u16s(&mut s, &bmp.iter().map(|c| c.0).chain([0xffff]).collect::<Vec<_>>());
        u16s(&mut s, &[0]);
        u16s(&mut s, &bmp.iter().map(|c| c.0).chain([0xffff]).collect::<Vec<_>>());
        u16s(&mut s, &bmp.iter().map(|_| 0).chain([1]).collect::<Vec<_>>()); // deltas
                                                                             // Range offsets: from each entry to its glyph's slot in the array that follows.
        let offsets: Vec<u16> = (0..bmp.len()).map(|i| ((segs - i) * 2 + i * 2) as u16).chain([0]).collect();
        u16s(&mut s, &offsets);
        u16s(&mut s, &bmp.iter().map(|c| c.1).collect::<Vec<_>>());
        subtables.push((3, 1, s));
    }
    if spec.cmap12 {
        let mut s = Vec::new();
        u16s(&mut s, &[12, 0]);
        u32s(&mut s, &[16 + chars.len() as u32 * 12, 0, chars.len() as u32]);
        for &(c, g) in &chars {
            u32s(&mut s, &[c as u32, c as u32, g as u32]);
        }
        subtables.push((3, 10, s));
    }
    let mut out = Vec::new();
    u16s(&mut out, &[0, subtables.len() as u16]);
    let mut at = 4 + subtables.len() * 8;
    for (platform, encoding, s) in &subtables {
        u16s(&mut out, &[*platform, *encoding]);
        u32s(&mut out, &[at as u32]);
        at += s.len();
    }
    for (_, _, s) in subtables {
        out.extend_from_slice(&s);
    }
    out
}

fn glyf(spec: &Spec) -> (Vec<u8>, Vec<u8>) {
    let (mut glyf, mut offsets) = (Vec::new(), vec![0usize]);
    for g in &spec.glyphs {
        glyf.extend_from_slice(&glyph(g));
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        offsets.push(glyf.len());
    }
    let mut loca = Vec::new();
    for o in offsets {
        if spec.long_loca {
            u32s(&mut loca, &[o as u32]);
        } else {
            u16s(&mut loca, &[(o / 2) as u16]);
        }
    }
    (glyf, loca)
}

fn glyph(g: &Glyph) -> Vec<u8> {
    let mut out = Vec::new();
    match &g.shape {
        Shape::Empty => {}
        Shape::Simple(contours) => {
            let points: Vec<(i16, i16, bool)> = contours.iter().flatten().copied().collect();
            let (x0, x1) =
                (points.iter().map(|p| p.0).min().unwrap_or(0), points.iter().map(|p| p.0).max().unwrap_or(0));
            let (y0, y1) =
                (points.iter().map(|p| p.1).min().unwrap_or(0), points.iter().map(|p| p.1).max().unwrap_or(0));
            u16s(&mut out, &[contours.len() as u16, x0 as u16, y0 as u16, x1 as u16, y1 as u16]);
            let mut end = 0;
            for c in contours {
                end += c.len();
                u16s(&mut out, &[end as u16 - 1]);
            }
            u16s(&mut out, &[0]); // no instructions
                                  // Short deltas where they fit (with their sign flag), else 16-bit ones.
            let (mut px, mut py) = (0i32, 0i32);
            let mut flags = Vec::new();
            let (mut xs, mut ys) = (Vec::new(), Vec::new());
            for &(x, y, on) in &points {
                let (dx, dy) = (x as i32 - px, y as i32 - py);
                (px, py) = (x as i32, y as i32);
                let mut f = on as u8;
                for (d, short, same, bytes) in [(dx, 2u8, 16u8, &mut xs), (dy, 4, 32, &mut ys)] {
                    if d == 0 {
                        f |= same;
                    } else if d.abs() < 256 {
                        f |= short | if d > 0 { same } else { 0 };
                        bytes.push(d.unsigned_abs() as u8);
                    } else {
                        bytes.extend_from_slice(&(d as i16).to_be_bytes());
                    }
                }
                flags.push(f);
            }
            // Runs of the same flag use the repeat count.
            let mut i = 0;
            while i < flags.len() {
                let run = flags[i..].iter().take_while(|&&f| f == flags[i]).count().min(256);
                if run > 1 {
                    out.extend_from_slice(&[flags[i] | 8, (run - 1) as u8]);
                } else {
                    out.push(flags[i]);
                }
                i += run;
            }
            out.extend_from_slice(&xs);
            out.extend_from_slice(&ys);
        }
        Shape::Composite(parts) => {
            u16s(&mut out, &[0xffff, 0, 0, 0, 0]);
            for (i, p) in parts.iter().enumerate() {
                let mut flags = 1u16; // words
                if !p.by_points {
                    flags |= 2;
                }
                if p.scale.is_some() {
                    flags |= 8;
                }
                if i + 1 < parts.len() {
                    flags |= 0x20;
                }
                u16s(&mut out, &[flags, p.glyph, p.dx as u16, p.dy as u16]);
                if let Some(s) = p.scale {
                    u16s(&mut out, &[s as u16]);
                }
            }
        }
    }
    out
}

fn kern(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut sorted = pairs.to_vec();
    sorted.sort_by_key(|p| (p.0, p.1));
    let mut out = Vec::new();
    u16s(&mut out, &[0, 1, 0, (14 + sorted.len() * 6) as u16, 1, sorted.len() as u16, 0, 0, 0]);
    for (l, r, v) in sorted {
        u16s(&mut out, &[l, r, v as u16]);
    }
    out
}

/// Coverage format 1 of these glyphs (sorted, unique).
fn coverage(glyphs: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    u16s(&mut out, &[1, glyphs.len() as u16]);
    u16s(&mut out, glyphs);
    out
}

fn gpos(g: &Gpos, extension: bool) -> Vec<u8> {
    let sub = match g {
        Gpos::Pairs(pairs) => {
            let mut firsts: Vec<u16> = pairs.iter().map(|p| p.0).collect();
            firsts.sort();
            firsts.dedup();
            let sets: Vec<Vec<u8>> = firsts
                .iter()
                .map(|&f| {
                    let mut seconds: Vec<(u16, i16)> = pairs.iter().filter(|p| p.0 == f).map(|p| (p.1, p.2)).collect();
                    seconds.sort();
                    let mut s = Vec::new();
                    u16s(&mut s, &[seconds.len() as u16]);
                    for (r, v) in seconds {
                        u16s(&mut s, &[r, v as u16]);
                    }
                    s
                })
                .collect();
            let head = 10 + firsts.len() * 2;
            let cov = coverage(&firsts);
            let mut out = Vec::new();
            u16s(&mut out, &[1, head as u16, 4, 0, firsts.len() as u16]);
            let mut at = head + cov.len();
            for s in &sets {
                u16s(&mut out, &[at as u16]);
                at += s.len();
            }
            out.extend_from_slice(&cov);
            sets.iter().for_each(|s| out.extend_from_slice(s));
            out
        }
        Gpos::Classes { left, right, values } => {
            let (rows, columns) = (values.len(), values[0].len());
            let mut firsts: Vec<u16> = left.iter().map(|p| p.0).collect();
            firsts.sort();
            let cov = coverage(&firsts);
            // Class 1 in format 2 (one range per glyph), class 2 in format 1.
            let mut c1 = Vec::new();
            let mut l = left.clone();
            l.sort();
            u16s(&mut c1, &[2, l.len() as u16]);
            for (g, c) in &l {
                u16s(&mut c1, &[*g, *g, *c]);
            }
            let mut r = right.clone();
            r.sort();
            let (lo, hi) = (r.first().map_or(0, |p| p.0), r.last().map_or(0, |p| p.0));
            let mut c2 = Vec::new();
            u16s(&mut c2, &[1, lo, if r.is_empty() { 0 } else { hi - lo + 1 }]);
            for g in lo..=hi {
                u16s(&mut c2, &[r.iter().find(|p| p.0 == g).map_or(0, |p| p.1)]);
            }
            let head = 16 + rows * columns * 2;
            let mut out = Vec::new();
            let (cov_at, c1_at, c2_at) = (head, head + cov.len(), head + cov.len() + c1.len());
            u16s(&mut out, &[2, cov_at as u16, 4, 0, c1_at as u16, c2_at as u16, rows as u16, columns as u16]);
            for row in values {
                u16s(&mut out, &row.iter().map(|&v| v as u16).collect::<Vec<_>>());
            }
            out.extend_from_slice(&cov);
            out.extend_from_slice(&c1);
            out.extend_from_slice(&c2);
            out
        }
    };
    // Lookup: type 2 (or 9 wrapping it), one subtable right after it.
    let mut lookup = Vec::new();
    if extension {
        u16s(&mut lookup, &[9, 0, 1, 8]);
        u16s(&mut lookup, &[1, 2]);
        u32s(&mut lookup, &[8]);
    } else {
        u16s(&mut lookup, &[2, 0, 1, 8]);
    }
    lookup.extend_from_slice(&sub);
    let scripts = [0u8, 0];
    let mut features = Vec::new();
    u16s(&mut features, &[1]);
    features.extend_from_slice(b"kern");
    u16s(&mut features, &[8, 0, 1, 0]);
    let mut lookups = Vec::new();
    u16s(&mut lookups, &[1, 4]);
    lookups.extend_from_slice(&lookup);
    let mut out = Vec::new();
    let (s, f) = (10, 10 + scripts.len());
    let l = f + features.len();
    u16s(&mut out, &[1, 0, s as u16, f as u16, l as u16]);
    out.extend_from_slice(&scripts);
    out.extend_from_slice(&features);
    out.extend_from_slice(&lookups);
    out
}
