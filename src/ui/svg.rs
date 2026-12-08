//! Vector icons from a small, exact subset of SVG, drawn by Lumel at the
//! size they are shown, so they stay crisp at any size: `file icon.svg` on an
//! image. The picture is made on the CPU (exact-area coverage, the glyph
//! rasterizer's `font::raster::fill_polygons`) and placed in the UI's image
//! atlas, so both renderers draw the same texels.
//!
//! The subset, and nothing else (anything else is a `check` error naming
//! its line, never dropped quietly):
//! - `<svg viewBox="X Y W H">` (`xmlns`, `width`, `height` allowed and
//!   ignored; the view box sets the shape, scaled evenly and centred).
//! - `<path d="...">`, one or more, drawn in order. Path commands M L H V C S
//!   Q T A Z, upper case absolute and lower case relative.
//! - On `<svg>` (for every path) or a `<path>`: `fill` and `stroke` (`none`,
//!   `#RGB`, `#RRGGBB` or `currentColor`, which is white so `tint` colors
//!   it), `stroke-width`, `stroke-linecap` (butt, round, square),
//!   `stroke-linejoin` (miter, round, bevel), `fill-rule="nonzero"`.
//! - Comments and an `<?xml ...?>` line.
//!
//! Why this way: curves and arcs are cut into lines finer than a tenth of a
//! pixel at the drawn size, strokes become polygons (each segment a box,
//! joins and caps as wedges or circles, all wound one way, so overlaps
//! merge under non-zero winding), and every polygon's exact pixel area is
//! its coverage. No supersampling, and the same file and size give the same
//! pixels on every PC.

/// How a stroke ends and turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join {
    Miter,
    Round,
    Bevel,
}

/// The paint of a path: inherited from `<svg>`, then its own attributes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Style {
    fill: Option<[u8; 3]>,
    stroke: Option<[u8; 3]>,
    width: f64,
    cap: Cap,
    join: Join,
}

type P = (f64, f64);

/// A read SVG: its view box and its paths (lines per subpath, closed or not).
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub view: [f64; 4],
    paths: Vec<(Style, Vec<Segment>)>,
}

/// One step of a path, in view-box units.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Segment {
    Move(P),
    Line(P),
    Quad(P, P),
    Cubic(P, P, P),
    /// Radii, x-axis rotation (degrees), large arc, sweep, end.
    Arc(P, f64, bool, bool, P),
    Close,
}

/// A problem: the SVG line and what is wrong.
pub type Bad = (usize, String);

fn color(v: &str, line: usize) -> Result<Option<[u8; 3]>, Bad> {
    let hex = |s: &str| u8::from_str_radix(s, 16).ok();
    match v.trim() {
        "none" => Ok(None),
        "currentColor" => Ok(Some([255, 255, 255])),
        h if h.starts_with('#') && h.len() == 4 => {
            let d: Vec<u8> = h[1..].chars().filter_map(|c| hex(&c.to_string())).collect();
            match d[..] {
                [r, g, b] => Ok(Some([r * 17, g * 17, b * 17])),
                _ => Err((line, format!("the color '{h}' doesn't read"))),
            }
        }
        h if h.starts_with('#') && h.len() == 7 && h.is_ascii() => {
            match (hex(&h[1..3]), hex(&h[3..5]), hex(&h[5..7])) {
                (Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
                _ => Err((line, format!("the color '{h}' doesn't read"))),
            }
        }
        other => Err((line, format!("the color '{other}' is not in the subset (none, #RGB, #RRGGBB, currentColor)"))),
    }
}

/// Sets one style attribute; false if `name` is not one.
fn style(s: &mut Style, name: &str, v: &str, line: usize) -> Result<bool, Bad> {
    match name {
        "fill" => s.fill = color(v, line)?,
        "stroke" => s.stroke = color(v, line)?,
        "stroke-width" => {
            s.width = v
                .trim()
                .parse()
                .ok()
                .filter(|w: &f64| w.is_finite() && *w >= 0.0)
                .ok_or((line, format!("stroke-width '{v}' is not a number")))?
        }
        "stroke-linecap" => {
            s.cap = match v {
                "butt" => Cap::Butt,
                "round" => Cap::Round,
                "square" => Cap::Square,
                _ => return Err((line, format!("stroke-linecap '{v}' is not butt, round or square"))),
            }
        }
        "stroke-linejoin" => {
            s.join = match v {
                "miter" => Join::Miter,
                "round" => Join::Round,
                "bevel" => Join::Bevel,
                _ => return Err((line, format!("stroke-linejoin '{v}' is not miter, round or bevel"))),
            }
        }
        "fill-rule" if v == "nonzero" => {}
        "fill-rule" => return Err((line, format!("fill-rule '{v}' is not in the subset: only nonzero"))),
        _ => return Ok(false),
    }
    Ok(true)
}

/// One tag: its line, name and attributes.
type Tag = (usize, String, Vec<(String, String)>);

/// The tags of `text`, comments and `<?...?>` left out.
fn tags(text: &str) -> Result<Vec<Tag>, Bad> {
    let mut out = Vec::new();
    let mut rest = text;
    let line_at = |rest: &str| text[..text.len() - rest.len()].matches('\n').count() + 1;
    while let Some(open) = rest.find('<') {
        if !rest[..open].trim().is_empty() {
            return Err((line_at(rest), "text between tags is not in the subset".into()));
        }
        rest = &rest[open..];
        let line = line_at(rest);
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = &r[r.find("-->").ok_or((line, "a comment is never closed".to_string()))? + 3..];
            continue;
        }
        let close = rest.find('>').ok_or((line, "a tag is never closed".to_string()))?;
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        if tag.starts_with('?') || tag.starts_with('/') {
            continue;
        }
        let tag = tag.trim_end_matches('/');
        let name_end = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
        let (name, mut attrs_text) = (tag[..name_end].to_string(), &tag[name_end..]);
        let mut attrs = Vec::new();
        while let Some(eq) = attrs_text.find('=') {
            let key = attrs_text[..eq].trim().to_string();
            let after = attrs_text[eq + 1..].trim_start();
            let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'');
            let quote = quote.ok_or((line, format!("the attribute {key} on <{name}> needs quotes")))?;
            let end = after[1..].find(quote).ok_or((line, format!("the attribute {key} is never closed")))?;
            attrs.push((key, after[1..1 + end].to_string()));
            attrs_text = &after[end + 2..];
        }
        out.push((line, name, attrs));
    }
    if !rest.trim().is_empty() {
        return Err((line_at(rest), "text after the last tag".into()));
    }
    Ok(out)
}

/// Reads an SVG file's text: the icon, or the first problem.
pub fn read(text: &str) -> Result<Icon, Bad> {
    let tags = tags(text)?;
    let mut base = Style { fill: Some([0, 0, 0]), stroke: None, width: 1.0, cap: Cap::Butt, join: Join::Miter };
    let mut view = None;
    let mut paths = Vec::new();
    for (i, (line, name, attrs)) in tags.iter().enumerate() {
        match (i, name.as_str()) {
            (0, "svg") => {
                for (k, v) in attrs {
                    if k == "viewBox" {
                        let n: Vec<f64> = v
                            .split(|c: char| c == ',' || c.is_whitespace())
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.parse().ok())
                            .collect();
                        match n[..] {
                            [x, y, w, h] if w > 0.0 && h > 0.0 && [x, y, w, h].iter().all(|v| v.is_finite()) => {
                                view = Some([x, y, w, h])
                            }
                            _ => {
                                return Err((
                                    *line,
                                    format!("viewBox '{v}' needs four numbers, width and height above 0"),
                                ))
                            }
                        }
                    } else if !(k.starts_with("xmlns")
                        || k == "width"
                        || k == "height"
                        || style(&mut base, k, v, *line)?)
                    {
                        return Err((*line, format!("the attribute {k} on <svg> is not in the subset")));
                    }
                }
            }
            (0, other) => return Err((*line, format!("the file starts with <{other}>, not <svg>"))),
            (_, "path") => {
                let mut s = base;
                let mut d = None;
                for (k, v) in attrs {
                    if k == "d" {
                        d = Some(path(v, *line)?);
                    } else if !style(&mut s, k, v, *line)? {
                        return Err((*line, format!("the attribute {k} on <path> is not in the subset")));
                    }
                }
                paths.push((s, d.ok_or((*line, "a <path> needs a d attribute".to_string()))?));
            }
            (_, other) => return Err((*line, format!("<{other}> is not in the subset: write it as a <path>"))),
        }
    }
    let view = view.ok_or((1, "the <svg> needs a viewBox".to_string()))?;
    if paths.is_empty() {
        return Err((1, "the file has no <path>".into()));
    }
    Ok(Icon { view, paths })
}

/// Path data into segments with absolute points.
fn path(d: &str, line: usize) -> Result<Vec<Segment>, Bad> {
    let bad = |what: String| (line, format!("the path data {what}"));
    // Tokens: command letters and numbers ("1.5.5" is 1.5 then .5; "1-2" is 1 then -2).
    let mut tokens: Vec<Result<f64, char>> = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_whitespace() || c == ',' {
            i += 1;
        } else if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            tokens.push(Err(c));
            i += 1;
        } else {
            let start = i;
            let (mut dot, mut exp) = (false, false);
            if b[i] == b'+' || b[i] == b'-' {
                i += 1;
            }
            while i < b.len() {
                let c = b[i];
                if c.is_ascii_digit() || (c == b'.' && !dot && !exp) {
                    dot |= c == b'.';
                    i += 1;
                } else if (c == b'e' || c == b'E') && !exp {
                    exp = true;
                    i += 1;
                    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            let n: f64 = d[start..i]
                .parse()
                .ok()
                .filter(|n: &f64| n.is_finite())
                .ok_or_else(|| bad(format!("has '{}', not a number", &d[start..i.max(start + 1)])))?;
            tokens.push(Ok(n));
        }
    }
    let mut out = Vec::new();
    let (mut at, mut start, mut last_ctrl): (P, P, Option<(char, P)>) = ((0.0, 0.0), (0.0, 0.0), None);
    let mut k = 0;
    let mut cmd = None;
    while k < tokens.len() {
        if let Err(c) = tokens[k] {
            cmd = Some(c);
            k += 1;
        }
        let c = cmd.ok_or_else(|| bad("starts with a number, not a command".into()))?;
        let count = match c.to_ascii_uppercase() {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            'Z' => 0,
            other => return Err(bad(format!("has the command '{other}', which is not M L H V C S Q T A Z"))),
        };
        let mut n = [0.0; 7];
        for slot in n.iter_mut().take(count) {
            match tokens.get(k) {
                Some(Ok(v)) => *slot = *v,
                _ => return Err(bad(format!("needs {count} numbers after '{c}'"))),
            }
            k += 1;
        }
        let rel = c.is_ascii_lowercase();
        let pt = |x: f64, y: f64| if rel { (at.0 + x, at.1 + y) } else { (x, y) };
        let mirror = |kind: char| match last_ctrl {
            Some((k, p)) if k == kind => (2.0 * at.0 - p.0, 2.0 * at.1 - p.1),
            _ => at,
        };
        let mut ctrl = None;
        match c.to_ascii_uppercase() {
            'M' => {
                at = pt(n[0], n[1]);
                start = at;
                out.push(Segment::Move(at));
                // Numbers after a moveto are linetos.
                cmd = Some(if rel { 'l' } else { 'L' });
            }
            'L' => {
                at = pt(n[0], n[1]);
                out.push(Segment::Line(at));
            }
            'H' => {
                at = (if rel { at.0 + n[0] } else { n[0] }, at.1);
                out.push(Segment::Line(at));
            }
            'V' => {
                at = (at.0, if rel { at.1 + n[0] } else { n[0] });
                out.push(Segment::Line(at));
            }
            'C' | 'S' => {
                let (c1, rest) = match c.to_ascii_uppercase() {
                    'C' => (pt(n[0], n[1]), 2),
                    _ => (mirror('C'), 0),
                };
                let (c2, end) = (pt(n[rest], n[rest + 1]), pt(n[rest + 2], n[rest + 3]));
                out.push(Segment::Cubic(c1, c2, end));
                (at, ctrl) = (end, Some(('C', c2)));
            }
            'Q' | 'T' => {
                let (c1, end) = match c.to_ascii_uppercase() {
                    'Q' => (pt(n[0], n[1]), pt(n[2], n[3])),
                    _ => (mirror('Q'), pt(n[0], n[1])),
                };
                out.push(Segment::Quad(c1, end));
                (at, ctrl) = (end, Some(('Q', c1)));
            }
            'A' => {
                let end = pt(n[5], n[6]);
                out.push(Segment::Arc((n[0].abs(), n[1].abs()), n[2], n[3] != 0.0, n[4] != 0.0, end));
                at = end;
            }
            _ => {
                out.push(Segment::Close);
                at = start;
            }
        }
        last_ctrl = ctrl;
        if count == 0 && matches!(tokens.get(k), Some(Ok(_))) {
            return Err(bad("has numbers after Z".into()));
        }
    }
    match out.first() {
        Some(Segment::Move(_)) => Ok(out),
        Some(_) => Err(bad("doesn't start with M".into())),
        None => Err(bad("is empty".into())),
    }
}

#[path = "svg_draw.rs"]
mod draw;
pub use draw::draw;
