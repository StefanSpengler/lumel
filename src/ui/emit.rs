//! From laid-out elements to a [`Frame`]: each element's outer shadow,
//! fill (a color, gradient or image), inner shadow, border and text, then
//! its children, screen by screen from the bottom of the stack, in file
//! order. An element with none of the look lines is one plain rectangle,
//! exactly as before shapes existed.
//!
//! Groups: an element with `opacity` below 1 has itself and its children
//! drawn between a [`Part::Save`] of the area they cover and a restore that
//! mixes the saved picture back by `1 - opacity`; one with `clip on` cuts
//! its children to its rectangle (every quad, shape and glyph is cut), and
//! with rounded corners also restores what lies outside them. A group's
//! descendants are drawn right after it, in file order; elsewhere the order
//! is the file's, as it always was.

use super::build::Node;
use super::draw::{rgba8, Frame, Part, Quad, Text, BUTTON, FOCUSED, FOCUSED_TEXT, IMAGE, TEXT};
use super::images;
use super::layout::Laid;
use super::shape::{Paint, RoundBox, Shape, ShapeKind, SUB};
use super::state::UiState;
use super::text_adapter;
use super::{Kind, Ui};

/// Where `a` and `b` overlap, if they do.
pub fn intersect(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// `r`, or where a spread or border turned it inside out, an empty box at its middle.
fn upright(r: [f32; 4]) -> [f32; 4] {
    let mid = |a: f32, b: f32| if a <= b { (a, b) } else { ((a + b) / 2.0, (a + b) / 2.0) };
    let ((x0, x1), (y0, y1)) = (mid(r[0], r[2]), mid(r[1], r[3]));
    [x0, y0, x1, y1]
}

fn cut(r: [i32; 4], clip: Option<[i32; 4]>) -> Option<[i32; 4]> {
    match clip {
        Some(c) => intersect(r, c),
        None => (r[0] < r[2] && r[1] < r[3]).then_some(r),
    }
}

struct Emit<'a> {
    ui: &'a Ui,
    laid: &'a [Laid],
    focused: Option<usize>,
    done: Vec<bool>,
    /// The shown `view on` panel and its box: the plain fills of the
    /// elements it sits in leave that box clear, so the game shows through.
    hole: Option<(usize, [i32; 4])>,
}

/// `r` without `hole`: up to four boxes around it (above, below, left, right).
fn around(r: [i32; 4], hole: [i32; 4]) -> Vec<[i32; 4]> {
    let Some([hx0, hy0, hx1, hy1]) = intersect(r, hole) else { return vec![r] };
    let [x0, y0, x1, y1] = r;
    [[x0, y0, x1, hy0], [x0, hy1, x1, y1], [x0, hy0, hx0, hy1], [hx1, hy0, x1, hy1]]
        .into_iter()
        .filter(|b| b[0] < b[2] && b[1] < b[3])
        .collect()
}

/// What every shown screen draws, from a layout of `ui` (see [`Frame`]).
pub fn frame(ui: &Ui, state: &UiState, laid: &[Laid]) -> Frame {
    let mut out = Frame::default();
    let view = (0..ui.nodes.len()).find(|&i| {
        let rect = laid[i].rect;
        let on = laid[i].node.as_ref().map_or(ui.nodes[i].view, |n| n.view);
        on && laid[i].visible && rect[0] < rect[2] && rect[1] < rect[3]
    });
    let hole = view.map(|v| (v, laid[v].rect));
    let mut emit = Emit { ui, laid, focused: state.focused(ui), done: vec![false; ui.nodes.len()], hole };
    for &screen in &state.stack {
        for i in 0..ui.nodes.len() {
            if ui.nodes[i].screen == screen && !emit.done[i] {
                emit.walk(i, None, &mut out);
            }
        }
    }
    // Taken last: drawing may have placed new icons.
    out.atlas = ui.images.atlas();
    out
}

impl<'a> Emit<'a> {
    /// Node `i` as it is now (`ui::live`), else as written.
    fn node(&self, i: usize) -> &'a Node {
        self.laid[i].node.as_deref().unwrap_or(&self.ui.nodes[i])
    }

    /// Whether `j` lies somewhere under `i`.
    fn under(&self, j: usize, i: usize) -> bool {
        let mut at = self.ui.nodes[j].parent;
        while let Some(p) = at {
            if p == i {
                return true;
            }
            at = self.ui.nodes[p].parent;
        }
        false
    }

    fn walk(&mut self, i: usize, clip: Option<[i32; 4]>, out: &mut Frame) {
        self.done[i] = true;
        let (node, at) = (self.node(i), &self.laid[i]);
        if !at.visible {
            return; // hidden by show-width (its children are too)
        }
        let look = &node.look;
        let fade = look.opacity < 1.0;
        // A scrolling element cuts its children too.
        let clips = look.clip || node.scroll;
        if !fade && !clips {
            return self.own(i, clip, out);
        }
        let mut group = Frame::default();
        self.own(i, clip, &mut group);
        let inner_clip = match clips {
            true => match cut(at.rect, clip) {
                Some(c) => Some(c),
                None => Some([0, 0, 0, 0]),
            },
            false => clip,
        };
        let mut kids = Frame::default();
        for d in i + 1..self.ui.nodes.len() {
            if !self.done[d] && self.under(d, i) {
                self.walk(d, inner_clip, &mut kids);
            }
        }
        let rounded = look.radius.iter().any(|&r| r > 0.0);
        if let Some(bar) = self.scrollbar(i).filter(|_| node.scroll) {
            kids.shape(bar);
        }
        match (clips && rounded, inner_clip.filter(|c| c[0] < c[2])) {
            (true, Some(area)) if !kids.is_empty() => {
                let a = RoundBox::from_px(at.rect.map(|v| v as f32), look.radius.map(|r| r * at.scale));
                let restore =
                    Shape { clip_shape: true, ..Shape::new(ShapeKind::Restore, area, a, Paint::Solid([0; 4])) };
                group.parts.push(Part::Save(area));
                group.append(kids);
                group.parts.push(Part::Restore(restore));
            }
            _ => group.append(kids),
        }
        if !fade {
            return out.append(group);
        }
        let Some(area) = group.bounds().and_then(|b| cut(b, clip)) else { return };
        let opacity = (look.opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let restore =
            Shape { opacity, ..Shape::new(ShapeKind::Restore, area, RoundBox::default(), Paint::Solid([0; 4])) };
        out.parts.push(Part::Save(area));
        out.append(group);
        out.parts.push(Part::Restore(restore));
    }

    /// The scroll bar of scrolling element `i`, when its children don't fit:
    /// 4 pixels (at 1920x1080) inside its far edge, as long as the part seen.
    fn scrollbar(&self, i: usize) -> Option<Shape> {
        let (node, at) = (self.node(i), &self.laid[i]);
        if at.scroll_max <= 0.0 {
            return None;
        }
        let f = at.scale;
        let [x0, y0, x1, y1] = at.rect.map(|v| v as f32);
        let column = node.layout != super::Direction::Row;
        let view = if column { y1 - y0 } else { x1 - x0 } / f;
        let thumb = (view * view / (view + at.scroll_max)).max(16.0);
        let start = at.scrolled / at.scroll_max * (view - thumb);
        let (w, inset) = (4.0 * f, 2.0 * f);
        let r = match column {
            true => [x1 - inset - w, y0 + start * f, x1 - inset, y0 + (start + thumb) * f],
            false => [x0 + start * f, y1 - inset - w, x0 + (start + thumb) * f, y1 - inset],
        };
        let area = [r[0].floor() as i32, r[1].floor() as i32, r[2].ceil() as i32, r[3].ceil() as i32];
        let paint = Paint::Solid(rgba8(node.scrollbar));
        Some(Shape::new(ShapeKind::Fill, area, RoundBox::from_px(r, [w / 2.0; 4]), paint))
    }

    /// The element's own drawing: shadow, fill, inner shadow, border, text.
    fn own(&self, i: usize, clip: Option<[i32; 4]>, out: &mut Frame) {
        let (ui, node, at) = (self.ui, self.node(i), &self.laid[i]);
        let is_focused = self.focused == Some(i);
        let fill = match (node.kind, is_focused) {
            (Kind::Button, true) => Some(node.focus_color.unwrap_or(FOCUSED)),
            (Kind::Button, false) => Some(node.color.unwrap_or(BUTTON)),
            (Kind::Image, _) if node.picture.is_some() || node.vector.is_some() || node.live_file.is_some() => {
                node.color
            }
            (Kind::Image, _) => Some(node.color.unwrap_or(IMAGE)),
            _ => node.color,
        };
        match node.look.is_plain() {
            true => {
                if let Some(c) = fill.map(rgba8).filter(|c| c[3] > 0) {
                    let boxes = match self.hole {
                        Some((v, hole)) if self.under(v, i) => around(at.rect, hole),
                        _ => vec![at.rect],
                    };
                    for [x0, y0, x1, y1] in boxes.into_iter().filter_map(|b| cut(b, clip)) {
                        out.panel(Quad { x0, y0, x1, y1, rgba: c });
                    }
                }
            }
            false => {
                let solid = !(is_focused && node.focus_color.is_some());
                self.shapes(i, fill, solid, clip, out);
                self.line(i, clip, out);
            }
        }
        // An SVG icon is drawn at the element's size in pixels, then read texel for pixel.
        let (w, h) = ((at.rect[2] - at.rect[0]).clamp(0, 2048) as u32, (at.rect[3] - at.rect[1]).clamp(0, 2048) as u32);
        let live_svg = node.live_file.as_deref().filter(|f| super::build::is_svg(f));
        let (picture, fit, slice) = match (&node.vector, live_svg) {
            (Some((key, icon)), _) => {
                let placed = ui.images.place_drawn(&format!("{key}@{w}x{h}"), || {
                    (w > 0 && h > 0).then(|| (w, h, super::svg::draw(icon, w, h)))
                });
                (placed, super::look::Fit::Stretch, [0.0; 4])
            }
            (None, Some(file)) => {
                // A live icon: read and drawn once per file and size.
                let full = node.file_dir.as_ref().map_or(file.into(), |d| d.join(file));
                let placed = ui.images.place_drawn(&format!("{}@{w}x{h}", full.to_string_lossy()), || {
                    let text = crate::assets::read_to_string(&full).ok()?;
                    let icon = super::svg::read(&text).ok()?;
                    (w > 0 && h > 0).then(|| (w, h, super::svg::draw(&icon, w, h)))
                });
                (placed, super::look::Fit::Stretch, [0.0; 4])
            }
            (None, None) => {
                let live = || {
                    let file = node.live_file.as_deref().filter(|f| !f.is_empty())?;
                    let full = node.file_dir.as_ref().map_or(file.into(), |d| d.join(file));
                    ui.images.place_drawn(&full.to_string_lossy(), || images::read_png(&full))
                };
                (node.picture.or_else(live), node.look.fit, node.look.slice)
            }
        };
        if let Some(at_atlas) = picture {
            let look = &node.look;
            let size = (at_atlas[2], at_atlas[3]);
            if let Some((area, columns, rows)) = images::maps(at.rect, size, fit, slice, at.scale, clip) {
                let element = RoundBox::from_px(at.rect.map(|v| v as f32), look.radius.map(|r| r * at.scale));
                let paint = Paint::Image { at: at_atlas, columns, rows, tint: rgba8(look.tint) };
                out.shape(Shape::new(ShapeKind::Fill, area, element, paint));
            }
        }
        let default = match is_focused && node.focus_color.is_none() {
            true => FOCUSED_TEXT,
            false => TEXT,
        };
        let ink = node.text_color.unwrap_or(default);
        // A text field's text, selection and caret stay inside it.
        let clip = match node.edit.is_some() {
            true => clip.map_or(Some(at.rect), |c| intersect(c, at.rect)),
            false => clip,
        };
        let mark = |r: Option<[i32; 4]>, alpha: f32, out: &mut Frame| {
            if let Some([x0, y0, x1, y1]) = r.and_then(|r| cut(r, clip)) {
                out.panel(Quad { x0, y0, x1, y1, rgba: rgba8([ink[0], ink[1], ink[2], ink[3] * alpha]) });
            }
        };
        mark(at.selection, 0.3, out);
        if let Some(text) = at.text.as_deref().filter(|t| !t.trim().is_empty()) {
            let [r, g, b, a] = rgba8(ink);
            let font = node.font.map(|f| &ui.fonts[f]);
            let (layout, ink) = text_adapter::styled(&ui.blocks, font, at.text_px, text, &at.text_look);
            let color = (r as u32) << 16 | (g as u32) << 8 | b as u32;
            out.text(Text { layout, x: at.text_at.0, y: at.text_at.1, color, alpha: a, ink, clip });
        }
        mark(at.caret, 1.0, out);
    }

    /// An element with look lines, as shapes.
    fn shapes(&self, i: usize, fill: Option<[f32; 4]>, gradient_ok: bool, clip: Option<[i32; 4]>, out: &mut Frame) {
        let (node, at) = (self.node(i), &self.laid[i]);
        let (look, f) = (&node.look, at.scale);
        let rect = at.rect.map(|v| v as f32);
        let radii = look.radius.map(|r| r * f);
        let element = RoundBox::from_px(rect, radii);
        let sigma = |blur: f32| ((blur * f / 2.0 * SUB as f32).round() as i32).max(SUB / 2);
        if let Some(s) = look.shadow {
            let (dx, dy, sp) = (s.x * f, s.y * f, s.spread * f);
            let r = [rect[0] + dx - sp, rect[1] + dy - sp, rect[2] + dx + sp, rect[3] + dy + sp];
            if r[0] < r[2] && r[1] < r[3] {
                let a = RoundBox::from_px(r, radii.map(|v| if v > 0.0 { (v + sp).max(0.0) } else { 0.0 }));
                let sg = sigma(s.blur);
                let reach = (3 * sg + SUB - 1) / SUB + 1;
                let area = [
                    r[0].floor() as i32 - reach,
                    r[1].floor() as i32 - reach,
                    r[2].ceil() as i32 + reach,
                    r[3].ceil() as i32 + reach,
                ];
                if let Some(area) = cut(area, clip) {
                    let shadow = Shape {
                        b: element,
                        sigma: sg,
                        ..Shape::new(ShapeKind::Shadow, area, a, Paint::Solid(rgba8(s.color)))
                    };
                    out.shape(shadow);
                }
            }
        }
        let Some(area) = cut(at.rect, clip) else { return };
        let paint = match (&look.gradient, gradient_ok) {
            (Some((angle, stops)), true) if !stops.is_empty() => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let dir = [(sin * 4096.0).round() as i32, (-cos * 4096.0).round() as i32];
                let stops = stops
                    .iter()
                    .take(super::shape::STOPS)
                    .map(|(t, c)| ((t * 65536.0).round() as i32, rgba8(*c)))
                    .collect();
                Some(Paint::Gradient { dir, stops })
            }
            _ => fill.map(rgba8).filter(|c| c[3] > 0).map(Paint::Solid),
        };
        if let Some(paint) = paint {
            out.shape(Shape::new(ShapeKind::Fill, area, element, paint));
        }
        if let Some(s) = look.inner_shadow {
            let (dx, dy, sp) = (s.x * f, s.y * f, s.spread * f);
            let r = upright([rect[0] + dx + sp, rect[1] + dy + sp, rect[2] + dx - sp, rect[3] + dy - sp]);
            let a = RoundBox::from_px(r, radii.map(|v| (v - sp).max(0.0)));
            let inner = Shape {
                b: element,
                sigma: sigma(s.blur),
                ..Shape::new(ShapeKind::Inner, area, a, Paint::Solid(rgba8(s.color)))
            };
            out.shape(inner);
        }
        let widths = look.border.map(|(w, _)| w * f);
        if widths.iter().any(|&w| w > 0.0) {
            let [t, r, b, l] = widths;
            let inner_rect = upright([rect[0] + l, rect[1] + t, rect[2] - r, rect[3] - b]);
            let inner_radii = [radii[0] - t.max(l), radii[1] - t.max(r), radii[2] - b.max(r), radii[3] - b.max(l)];
            let inner = RoundBox::from_px(inner_rect, inner_radii.map(|v| v.max(0.0)));
            let subs = widths.map(|w| (w * SUB as f32).round() as i32);
            let mut left: Vec<usize> = (0..4).filter(|&s| widths[s] > 0.0 && look.border[s].1[3] > 0.0).collect();
            let all = left.len() == 4 && (1..4).all(|s| look.border[s].1 == look.border[0].1);
            while let Some(&first) = left.first() {
                let color = look.border[first].1;
                let sides = left.iter().filter(|&&s| look.border[s].1 == color).fold(0, |m, &s| m | 1 << s);
                left.retain(|&s| look.border[s].1 != color);
                let ring = Shape {
                    b: inner,
                    widths: subs,
                    sides: if all { 15 } else { sides },
                    ..Shape::new(ShapeKind::Ring, area, element, Paint::Solid(rgba8(color)))
                };
                out.shape(ring);
            }
        }
    }

    /// The element's `line`, over its fill and border (it may reach outside the element).
    fn line(&self, i: usize, clip: Option<[i32; 4]>, out: &mut Frame) {
        let (node, at) = (self.node(i), &self.laid[i]);
        let Some(l) = node.look.line.filter(|l| l.color[3] > 0.0 && l.width > 0.0) else { return };
        let f = at.scale;
        let (x0, y0) = (at.rect[0] as f32, at.rect[1] as f32);
        let ends = [x0 + l.from[0] * f, y0 + l.from[1] * f, x0 + l.to[0] * f, y0 + l.to[1] * f];
        let half = l.width * f / 2.0;
        let reach = [
            (ends[0].min(ends[2]) - half).floor() as i32 - 1,
            (ends[1].min(ends[3]) - half).floor() as i32 - 1,
            (ends[0].max(ends[2]) + half).ceil() as i32 + 1,
            (ends[1].max(ends[3]) + half).ceil() as i32 + 1,
        ];
        let Some(area) = cut(reach, clip) else { return };
        let s = |v: f32| (v * SUB as f32).round() as i32;
        let a = RoundBox { rect: ends.map(s), radii: [s(half), 0, 0, 0] };
        out.shape(Shape::new(ShapeKind::Segment, area, a, Paint::Solid(rgba8(l.color))));
    }
}
