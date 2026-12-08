//! The look and text-style lines of a UI file (corners, borders, shadows,
//! gradients, opacity, clipping, images, line height, wrapping): their
//! values ([`Look`], resolved per element in `build.rs`), how each line
//! reads (`look`, the arms `lumel help ui` is checked against) and how it
//! is written back. An element with none of these lines has the default
//! [`Look`] and draws exactly as before they existed.

use super::props::{bad, Bad};
use super::Prop;

/// A shadow line: offset, blur, spread (pixels at 1920x1080) and color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: [f32; 4],
}

/// A line drawn in an element: from and to (pixels at 1920x1080 from its
/// top-left corner), its width and color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub width: f32,
    pub color: [f32; 4],
}

/// How an image fills its element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// Stretched to the element (the default; with `slice`, the edges keep their size).
    #[default]
    Stretch,
    /// All of it shows, its shape kept, centred.
    Contain,
    /// It covers the element, its shape kept, centred and cut.
    Cover,
    /// Its own size (times the screen's scale), centred.
    Center,
}

impl Fit {
    pub const ALL: [Fit; 4] = [Fit::Stretch, Fit::Contain, Fit::Cover, Fit::Center];

    pub fn name(self) -> &'static str {
        ["stretch", "contain", "cover", "center"][self as usize]
    }
}

/// A gradient's stops: place 0..1 and color, in place order.
pub type Stops = Vec<(f32, [f32; 4])>;

/// Everything the look lines set on one element (pixels at 1920x1080).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    /// Top, right, bottom, left: width and color.
    pub border: [(f32, [f32; 4]); 4],
    pub shadow: Option<Shadow>,
    pub inner_shadow: Option<Shadow>,
    /// The angle in degrees (0 points up, 90 right) and the stops (place 0..1, color), in place order.
    pub gradient: Option<(f32, Stops)>,
    pub opacity: f32,
    pub clip: bool,
    pub fit: Fit,
    pub tint: [f32; 4],
    /// The image's edges that keep their size: top, right, bottom, left, in image pixels.
    pub slice: [f32; 4],
    pub line: Option<Line>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            radius: [0.0; 4],
            border: [(0.0, [0.0, 0.0, 0.0, 1.0]); 4],
            shadow: None,
            inner_shadow: None,
            gradient: None,
            opacity: 1.0,
            clip: false,
            fit: Fit::Stretch,
            tint: [1.0; 4],
            slice: [0.0; 4],
            line: None,
        }
    }
}

impl Look {
    /// Draws as one plain rectangle (no corner, border, shadow or gradient).
    pub fn is_plain(&self) -> bool {
        self.radius == [0.0; 4]
            && self.border.iter().all(|b| b.0 <= 0.0)
            && self.shadow.is_none()
            && self.inner_shadow.is_none()
            && self.gradient.is_none()
            && self.line.is_none()
    }

    /// Sets what one look line says (other lines change nothing).
    pub fn apply(&mut self, p: &Prop) {
        match p {
            Prop::Radius(r) => self.radius = *r,
            Prop::Border(None, w, c) => self.border = [(*w, *c); 4],
            Prop::Border(Some(side), w, c) => self.border[*side] = (*w, *c),
            Prop::Shadow(s) => self.shadow = Some(*s),
            Prop::InnerShadow(s) => self.inner_shadow = Some(*s),
            Prop::Gradient(angle) => self.gradient.get_or_insert((0.0, Vec::new())).0 = *angle,
            Prop::Stop(at, c) => {
                let stops = &mut self.gradient.get_or_insert((180.0, Vec::new())).1;
                stops.push((*at, *c));
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            Prop::Opacity(o) => self.opacity = *o,
            Prop::Clip(on) => self.clip = *on,
            Prop::Fit(f) => self.fit = *f,
            Prop::Tint(c) => self.tint = *c,
            Prop::Slice(s) => self.slice = *s,
            Prop::Line(l) => self.line = Some(*l),
            _ => {}
        }
    }
}

/// The four border lines' keywords after `border`, by side.
pub const SIDES: [&str; 4] = ["border-top", "border-right", "border-bottom", "border-left"];

/// Largest blur, in pixels at 1920x1080 (keeps the shadow maths in 32 bits).
const MAX_BLUR: f32 = 400.0;

fn number(s: &str) -> Result<f32, Bad> {
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(bad("syntax", format!("'{s}' is not a number"), "write a number like 8")),
    }
}

fn within(s: &str, what: &str, lo: f32, hi: f32) -> Result<f32, Bad> {
    let v = number(s)?;
    match (lo..=hi).contains(&v) {
        true => Ok(v),
        false => {
            Err(bad("out_of_range", format!("{what} is {v}, but it must be {lo} to {hi}"), format!("use {lo} to {hi}")))
        }
    }
}

fn color(args: &[&str], keyword: &str) -> Result<[f32; 4], Bad> {
    let c = |s: &str| within(s, "a color", 0.0, 1.0);
    match args {
        [r, g, b] => Ok([c(r)?, c(g)?, c(b)?, 1.0]),
        [r, g, b, a] => Ok([c(r)?, c(g)?, c(b)?, c(a)?]),
        _ => Err(wrong(keyword)),
    }
}

fn four(args: &[&str], keyword: &str, what: &str, hi: f32) -> Result<[f32; 4], Bad> {
    let p = |s: &str| within(s, what, 0.0, hi);
    match args {
        [a] => Ok([p(a)?; 4]),
        [v, h] => Ok([p(v)?, p(h)?, p(v)?, p(h)?]),
        [a, b, c, d] => Ok([p(a)?, p(b)?, p(c)?, p(d)?]),
        _ => Err(wrong(keyword)),
    }
}

fn on_off(args: &[&str], keyword: &str) -> Result<bool, Bad> {
    match args {
        [w] if w.eq_ignore_ascii_case("on") => Ok(true),
        [w] if w.eq_ignore_ascii_case("off") => Ok(false),
        _ => Err(wrong(keyword)),
    }
}

/// How each look keyword is written, for error messages.
pub fn usage(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "radius" => "radius R or radius TOP-LEFT TOP-RIGHT BOTTOM-RIGHT BOTTOM-LEFT (pixels, 0 to 1024)",
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            "border WIDTH R G B [A] (width 0 to 1024 pixels; border-top, -right, -bottom, -left for one side)"
        }
        "shadow" | "inner-shadow" => "shadow X Y BLUR SPREAD R G B [A] (pixels; blur 0 to 400)",
        "gradient" => "gradient ANGLE (degrees: 0 goes up, 90 right, 180 down), then two or more stop lines",
        "stop" => "stop AT R G B [A] (AT from 0 to 1 along the gradient)",
        "opacity" => "opacity N (0 to 1; children fade with it)",
        "clip" => "clip on or clip off",
        "fit" => "fit stretch, contain, cover or center",
        "tint" => "tint R G B [A] (each 0 to 1)",
        "slice" => "slice N, slice V H or slice T R B L (image pixels that keep their size)",
        "line" => "line X1 Y1 X2 Y2 WIDTH R G B [A] (pixels from its top-left; at most 2048 long; width 0 to 64)",
        "line-height" => "line-height PX (above 0, at most 1000)",
        "letter-spacing" => "letter-spacing PX (-100 to 100)",
        "wrap" => "wrap on or wrap off",
        "max-lines" => "max-lines N (1 to 1000)",
        "ellipsis" => "ellipsis on or ellipsis off",
        _ => return None,
    })
}

fn wrong(keyword: &str) -> Bad {
    let how = usage(keyword).unwrap_or("the keyword alone");
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {how}"))
}

fn shadow(args: &[&str], keyword: &str) -> Result<Shadow, Bad> {
    let [x, y, blur, spread, c @ ..] = args else { return Err(wrong(keyword)) };
    let offset = |s: &str| within(s, "a shadow's offset", -1024.0, 1024.0);
    Ok(Shadow {
        x: offset(x)?,
        y: offset(y)?,
        blur: within(blur, "a shadow's blur", 0.0, MAX_BLUR)?,
        spread: within(spread, "a shadow's spread", -1024.0, 1024.0)?,
        color: color(c, keyword)?,
    })
}

/// A look line: its lowercase keyword and the words after it.
pub(super) fn look(keyword: &str, args: &[&str]) -> Result<Prop, Bad> {
    Ok(match keyword {
        "radius" => Prop::Radius(match args {
            [r] => [within(r, "a radius", 0.0, 1024.0)?; 4],
            [a, b, c, d] => [a, b, c, d]
                .map(|s| within(s, "a radius", 0.0, 1024.0))
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?
                .try_into()
                .expect("four"),
            _ => return Err(wrong(keyword)),
        }),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let [w, c @ ..] = args else { return Err(wrong(keyword)) };
            let side = SIDES.iter().position(|s| *s == keyword);
            Prop::Border(side, within(w, "a border's width", 0.0, 1024.0)?, color(c, keyword)?)
        }
        "shadow" => Prop::Shadow(shadow(args, keyword)?),
        "inner-shadow" => Prop::InnerShadow(shadow(args, keyword)?),
        "gradient" => match args {
            [a] => Prop::Gradient(within(a, "a gradient's angle", -360.0, 360.0)?),
            _ => return Err(wrong(keyword)),
        },
        "stop" => {
            let [at, c @ ..] = args else { return Err(wrong(keyword)) };
            Prop::Stop(within(at, "a stop's place", 0.0, 1.0)?, color(c, keyword)?)
        }
        "opacity" => match args {
            [o] => Prop::Opacity(within(o, "opacity", 0.0, 1.0)?),
            _ => return Err(wrong(keyword)),
        },
        "clip" => Prop::Clip(on_off(args, keyword)?),
        "fit" => match args {
            [w] => Prop::Fit(
                Fit::ALL.into_iter().find(|f| f.name().eq_ignore_ascii_case(w)).ok_or_else(|| wrong(keyword))?,
            ),
            _ => return Err(wrong(keyword)),
        },
        "tint" => Prop::Tint(color(args, keyword)?),
        "slice" => Prop::Slice(four(args, keyword, "a slice", 100_000.0)?),
        "line" => {
            let [x1, y1, x2, y2, w, c @ ..] = args else { return Err(wrong(keyword)) };
            let at = |s: &str| within(s, "a line's end", -4096.0, 4096.0);
            let (from, to) = ([at(x1)?, at(y1)?], [at(x2)?, at(y2)?]);
            let long = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
            if long > super::shape::LONGEST_LINE {
                let what = format!("this line is {long:.0} pixels long");
                return Err(bad("out_of_range", what, "keep a line at most 2048 pixels long (use several)"));
            }
            Prop::Line(Line { from, to, width: within(w, "a line's width", 0.0, 64.0)?, color: color(c, keyword)? })
        }
        "line-height" => match args {
            [v] => Prop::LineHeight(number(v).and_then(|v| match v > 0.0 && v <= 1000.0 {
                true => Ok(v),
                false => Err(bad("out_of_range", format!("line-height is {v}"), "use above 0, at most 1000")),
            })?),
            _ => return Err(wrong(keyword)),
        },
        "letter-spacing" => match args {
            [v] => Prop::LetterSpacing(within(v, "letter-spacing", -100.0, 100.0)?),
            _ => return Err(wrong(keyword)),
        },
        "wrap" => Prop::Wrap(on_off(args, keyword)?),
        "max-lines" => match args {
            [n] => Prop::MaxLines(within(n, "max-lines", 1.0, 1000.0)?.round()),
            _ => return Err(wrong(keyword)),
        },
        "ellipsis" => Prop::Ellipsis(on_off(args, keyword)?),
        other => {
            let what = format!("unknown property '{other}'");
            return Err(bad("unknown_property", what, format!("use one of: {}", Prop::KEYWORDS.join(", "))));
        }
    })
}

fn color_text(c: &[f32; 4]) -> String {
    match c[3] == 1.0 {
        true => format!("{} {} {}", c[0], c[1], c[2]),
        false => format!("{} {} {} {}", c[0], c[1], c[2], c[3]),
    }
}

fn four_text([t, r, b, l]: [f32; 4]) -> String {
    if t == r && r == b && b == l {
        format!("{t}")
    } else if t == b && r == l {
        format!("{t} {r}")
    } else {
        format!("{t} {r} {b} {l}")
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;

/// The words after the keyword of a look line, or `None` for another line.
pub(super) fn text(p: &Prop) -> Option<String> {
    let on = |b: &bool| if *b { "on" } else { "off" }.to_string();
    Some(match p {
        Prop::Radius([a, b, c, d]) if a == b && b == c && c == d => format!("{a}"),
        Prop::Radius([a, b, c, d]) => format!("{a} {b} {c} {d}"),
        Prop::Border(_, w, c) => format!("{w} {}", color_text(c)),
        Prop::Shadow(s) | Prop::InnerShadow(s) => {
            format!("{} {} {} {} {}", s.x, s.y, s.blur, s.spread, color_text(&s.color))
        }
        Prop::Gradient(a) | Prop::Opacity(a) | Prop::LineHeight(a) | Prop::LetterSpacing(a) | Prop::MaxLines(a) => {
            format!("{a}")
        }
        Prop::Stop(at, c) => format!("{at} {}", color_text(c)),
        Prop::Clip(b) | Prop::Wrap(b) | Prop::Ellipsis(b) => on(b),
        Prop::Fit(f) => f.name().to_string(),
        Prop::Tint(c) => color_text(c),
        Prop::Slice(s) => four_text(*s),
        Prop::Line(l) => {
            format!("{} {} {} {} {} {}", l.from[0], l.from[1], l.to[0], l.to[1], l.width, color_text(&l.color))
        }
        _ => return None,
    })
}
