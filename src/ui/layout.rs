//! Where every element goes on a picture of a given size. No constraint
//! solver: one pass up (each element's natural size: its text, or its
//! children in a row or column, plus padding and gaps, unless `width` or
//! `height` fixes it; screens too) and one pass down (a screen at its anchor; each
//! container hands its children their natural size along its direction plus
//! a `grow` share of the spare room, and across it either all of it
//! (`stretch`, the default) or their natural size at the start, center or end).
//!
//! Sizes are worked out in pixels of 1920x1080 and turned into the picture's
//! pixels by one factor per screen (its height over 1080, or its width over
//! 1920 with `scale width`), each edge rounded to the nearest pixel, so
//! neighbours never gap or overlap. Text is measured at its final pixel size
//! (times the text-size setting) and placed on whole pixels. Sizes count
//! `{fps}` as three digits whatever it shows, so only the drawn text moves.

use super::build::{Node, Ui};
use super::state::UiState;
use super::text_adapter;
use super::{Align, Direction, Kind, Scale, AUTHORED};

/// The game values a label can show (the list in the module notes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    pub score: u32,
    /// Steps the game has taken (60 a second): `{time}`.
    pub steps: u64,
    pub coins_left: usize,
    pub fps: u32,
    /// Values scripts set (`set_value`), as text, sorted by name: `{NAME}`.
    pub named: std::rc::Rc<Vec<(String, String)>>,
    /// Where each `pin`ned screen's object is on the picture (node, x and y
    /// from 0 to 1), `None` behind the camera or gone ([`pins`]).
    pub pins: std::rc::Rc<Vec<(usize, Option<[f32; 2]>)>>,
    /// Where each name sits in `named`, made at the first lookup (`Values::text`).
    pub index: NamedIndex,
    /// Values read before `named` (the tip's own, `tips.rs`), so adding a few copies none.
    pub over: std::rc::Rc<Vec<(String, String)>>,
}

/// Each named value's place in [`Values::named`], so a lookup costs one hash, not a pass over
/// thousands of list items. Values made with other `named` get a fresh one (`Default`); a stale
/// one is still safe: a place that doesn't hold the name falls back to looking through them all.
#[derive(Clone, Debug, Default)]
pub struct NamedIndex(std::rc::Rc<std::cell::OnceCell<std::collections::HashMap<String, usize>>>);

impl PartialEq for NamedIndex {
    /// Only a cache: it never makes two values differ.
    fn eq(&self, _: &NamedIndex) -> bool {
        true
    }
}

impl Values {
    /// The text of the named value `name` (`{name}`, `{list.3}`), if it is set.
    pub fn text(&self, name: &str) -> Option<&str> {
        if let Some((_, t)) = self.over.iter().find(|(n, _)| n == name) {
            return Some(t);
        }
        let index = self.index.0.get_or_init(|| {
            let mut at = std::collections::HashMap::with_capacity(self.named.len());
            for (i, (n, _)) in self.named.iter().enumerate() {
                at.entry(n.clone()).or_insert(i);
            }
            at
        });
        match index.get(name).and_then(|&i| self.named.get(i)) {
            Some((n, t)) if n == name => Some(t),
            _ => self.named.iter().find(|(n, _)| n == name).map(|(_, t)| t.as_str()),
        }
    }
}

/// Where the objects of `ui`'s `pin` lines are on a picture of `aspect`
/// (width over height) seen by `camera`: put in [`Values::pins`] before laying out.
pub fn pins(
    ui: &Ui,
    game: &crate::game::Game,
    camera: &crate::camera::Camera,
    aspect: f32,
) -> std::rc::Rc<Vec<(usize, Option<[f32; 2]>)>> {
    let (view, projection) = (camera.view(), camera.projection(aspect));
    let out = ui.screens.iter().filter_map(|&root| {
        let (name, offset) = ui.nodes[root].pin.as_ref()?;
        let at = game.things().find(|(_, t)| &t.name == name && !t.template).map(|(_, t)| t.at)?;
        let seen =
            view.transform(crate::math::Vec4::point(at + crate::math::Vec3::new(offset[0], offset[1], offset[2])));
        // In front of the camera's near plane, else hidden.
        let clip = projection.transform(seen);
        let place = (-seen.z >= camera.near && clip.w > 0.0)
            .then(|| [(clip.x / clip.w + 1.0) / 2.0, (1.0 - clip.y / clip.w) / 2.0]);
        Some((root, place))
    });
    std::rc::Rc::new(out.collect())
}

/// Where one element landed on the picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    /// Pixels: columns `x0..x1`, rows `y0..y1`.
    pub rect: [i32; 4],
    /// Its label with the values filled in.
    pub text: Option<String>,
    /// The text's size in pixels and its top-left corner.
    pub text_px: f32,
    pub text_at: (i32, i32),
    /// How its text is laid out: wrap width, line alignment, spacing.
    pub text_look: text_adapter::Look,
    /// How far a `scroll on` element's children can scroll, in 1920x1080
    /// pixels (0 when they fit), and how far they are scrolled now.
    pub scroll_max: f32,
    pub scrolled: f32,
    /// The element as it is now, if its states, live values or a transition
    /// changed it from its lines (`ui::live`).
    pub node: Option<std::sync::Arc<Node>>,
    /// Its screen is shown.
    pub visible: bool,
    /// Picture pixels per 1920x1080 pixel (its screen's factor).
    pub scale: f32,
    /// A text field being edited: its caret and selection (pixels, x0 y0 x1 y1).
    pub caret: Option<[i32; 4]>,
    pub selection: Option<[i32; 4]>,
}

/// The `{fps}` sizes are measured with: room for three digits.
pub const FPS_ROOM: u32 = 999;

/// The size an image has when nothing sets one.
const IMAGE_SIZE: f32 = 64.0;

/// Every node of `ui` laid out on a `size` picture, with `state`'s text size.
/// The rows of `row` pixels a window scrolled `scrolled` pixels has passed.
pub fn first_row(scrolled: f32, row: f32) -> usize {
    (scrolled / row.max(1.0)).floor().max(0.0) as usize
}

pub fn layout(ui: &Ui, state: &UiState, size: (usize, usize), values: &Values) -> Vec<Laid> {
    ui.blocks.next_pass();
    let mut out = vec![Laid::default(); ui.nodes.len()];
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    // `{tip}` and its place, when the files have `tip` lines (`tips.rs`).
    let tipped;
    let values = match ui.nodes.iter().any(|n| n.tip.is_some()) {
        true => {
            tipped = super::tips::values(ui, state, values);
            &tipped
        }
        false => values,
    };
    // Each node as it is now (states, live values, transitions): `None` for the unchanged.
    let over = super::live::nodes(ui, state, values);
    let nodes: Vec<&Node> = over.iter().zip(&ui.nodes).map(|(o, n)| o.as_deref().unwrap_or(n)).collect();
    // Each node's natural size for the room last asked (a parent asks for its children's, then
    // places each, which asks for theirs: without this the deepest are sized once per ancestor).
    let sized = vec![std::cell::Cell::new(None); nodes.len()];
    for (s, &root) in ui.screens.iter().enumerate() {
        // As it is now: a live `anchor` line moves the screen.
        let screen = nodes[root];
        let follows = match screen.scale {
            Scale::Height => h / AUTHORED.1,
            Scale::Width => w / AUTHORED.0,
            Scale::Fixed => 1.0,
            Scale::Dpi => state.dpi as f32 / 96.0,
        };
        let f = follows * state.ui_scale as f32 / 100.0;
        let text_scale = state.text_size as f32 / 100.0;
        let pass = Pass { ui, nodes: &nodes, f, picture_width: w, text_scale, values, state, sized: &sized };
        let canvas = (w / f, h / f);
        let (mut bw, mut bh) = pass.natural(root, None);
        let [pw, ph] = nodes[root].percent;
        bw = pw.map_or(bw, |p| (canvas.0 * p / 100.0).max(nodes[root].min[0]));
        bh = ph.map_or(bh, |p| (canvas.1 * p / 100.0).max(nodes[root].min[1]));
        let (ax, ay) = screen.anchor.0.fraction();
        // A pinned screen's anchor point sits on its object (hidden when there is none to see).
        let pinned = screen.pin.as_ref().map(|_| values.pins.iter().find(|p| p.0 == root).and_then(|p| p.1));
        let (px, py) = match pinned {
            Some(Some([fx, fy])) => (canvas.0 * fx, canvas.1 * fy),
            _ => (canvas.0 * ax, canvas.1 * ay),
        };
        let x = px + screen.anchor.1 - bw * ax;
        let y = py + screen.anchor.2 - bh * ay;
        let visible = state.stack.contains(&s) && !matches!(pinned, Some(None));
        for (i, laid) in out.iter_mut().enumerate() {
            if ui.nodes[i].screen == s {
                laid.visible = visible;
            }
        }
        match pass.shown(root) {
            true => pass.place(root, [x, y, x + bw, y + bh], &mut out),
            false => pass.hide(root, &mut out),
        }
    }
    for (laid, node) in out.iter_mut().zip(over) {
        laid.node = node;
    }
    out
}

/// Pixels from a field text's left edge to each caret position in `at`
/// (characters into `text`), laid out as `look` at `px`. Measured with a bar
/// after the text, so trailing spaces count.
pub(super) fn columns(
    ui: &Ui,
    font: Option<&text_adapter::Font>,
    px: f32,
    look: &text_adapter::Look,
    text: &[char],
    at: &[usize],
) -> Vec<i32> {
    let width = |s: &str| text_adapter::styled(&ui.blocks, font, px, s, look).0.size().0 as i32;
    let bar = width("|");
    at.iter()
        .map(|&k| match k.min(text.len()) {
            0 => 0,
            k => width(&(text[..k].iter().collect::<String>() + "|")) - bar,
        })
        .collect()
}

/// The game's clock after `steps` steps written as `pattern`: `h`, `m`
/// and `s` are hours, minutes and seconds (doubled: at least two digits),
/// `f`, `ff`, `fff` tenths, hundredths, thousandths; the largest unit
/// written holds the rest (`m:ss` counts minutes past 59); anything else
/// is shown as it is. `{time}` is `m:ss`.
pub fn clock(steps: u64, pattern: &str) -> String {
    let ms = steps * 1000 / crate::control::STEPS_PER_SECOND as u64;
    let has = |c: char| pattern.contains(c);
    let (s, top) = (
        ms / 1000,
        if has('h') {
            'h'
        } else if has('m') {
            'm'
        } else {
            's'
        },
    );
    let mut out = String::with_capacity(pattern.len() + 4);
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&k| k == c).count();
        let (n, width) = match c {
            'h' => (s / 3600, run),
            'm' if top == 'm' => (s / 60, run),
            'm' => (s / 60 % 60, run),
            's' if top == 's' => (s, run),
            's' => (s % 60, run),
            'f' => {
                let run = run.min(3);
                (ms % 1000 / 10u64.pow(3 - run as u32), run)
            }
            _ => {
                out.push(c);
                i += 1;
                continue;
            }
        };
        out.push_str(&format!("{n:0width$}"));
        i += run;
    }
    out
}

/// The label with its values filled in.
pub fn fill(label: &str, values: &Values, text_size: u16) -> String {
    let mut out = label
        .replace("{score}", &values.score.to_string())
        .replace("{time}", &clock(values.steps, "m:ss"))
        .replace("{coins_left}", &values.coins_left.to_string())
        .replace("{fps}", &values.fps.to_string())
        .replace("{text_size}", &format!("{text_size}%"));
    // `{time:PATTERN}`: the clock as the pattern writes it (`clock`).
    let mut from = 0;
    while let Some(at) = out[from..].find("{time:").map(|i| from + i) {
        let Some(end) = out[at..].find('}').map(|i| at + i) else { break };
        let text = clock(values.steps, &out[at + 6..end]);
        out.replace_range(at..=end, &text);
        from = at + text.len();
    }
    // Named values in one pass over the label, so a value whose text has
    // braces in it is shown as it is, not filled in again.
    if !(values.named.is_empty() && values.over.is_empty()) && out.contains('{') {
        let (mut filled, mut rest) = (String::with_capacity(out.len()), out.as_str());
        while let Some(open) = rest.find('{') {
            filled.push_str(&rest[..open]);
            let named =
                rest[open + 1..].split_once('}').and_then(|(name, after)| values.text(name).map(|text| (text, after)));
            match named {
                Some((text, after)) => (filled.push_str(text), rest = after),
                None => (filled.push('{'), rest = &rest[open + 1..]),
            };
        }
        filled.push_str(rest);
        out = filled;
    }
    out
}

/// A natural size worked out in a layout: the room it was for (as bits) and the size.
type Sized = std::cell::Cell<Option<(Option<u32>, (f32, f32))>>;

struct Pass<'a> {
    ui: &'a Ui,
    /// Every node as it is now.
    nodes: &'a [&'a Node],
    /// Picture pixels per 1920x1080 pixel.
    f: f32,
    /// The picture's width in pixels (for `show-width`).
    picture_width: f32,
    text_scale: f32,
    values: &'a Values,
    state: &'a UiState,
    /// Natural sizes already worked out: (the room, as bits, and the size), per node.
    sized: &'a [Sized],
}

impl Pass<'_> {
    fn px(&self, v: f32) -> i32 {
        (v * self.f).round() as i32
    }

    /// The text of `node`, its size, look and measured size in picture
    /// pixels. `width`: the picture pixels its lines may take (wrapping and
    /// "..." need one). `sizing`: as it counts for sizes, with `{fps}` always
    /// [`FPS_ROOM`], so the frame rate (which only the window knows) never
    /// moves anything: the mouse hits what is drawn, and a replay hits the same.
    fn text(
        &self,
        node: &Node,
        sizing: bool,
        width: Option<i32>,
    ) -> Option<(String, f32, text_adapter::Look, (i32, i32))> {
        let label = node.label.as_ref()?;
        let room = Values { fps: FPS_ROOM, ..self.values.clone() };
        // A field's text is what was typed: braces in it are not values.
        let field = node.edit.is_some();
        let text = match field {
            true => label.clone(),
            false => fill(label, if sizing { &room } else { self.values }, self.state.text_size),
        };
        let k = self.f * self.text_scale;
        let px = node.size * k;
        let default = if node.kind == Kind::Button && !field { Align::Center } else { Align::Start };
        let align = match node.align.unwrap_or(default) {
            Align::Center => crate::text::Align::Center,
            Align::End => crate::text::Align::Right,
            Align::Start | Align::Stretch => crate::text::Align::Left,
        };
        let style = crate::text::Style {
            wrap: node.wrap && !field,
            line_height: node.line_height.map(|v| v * k),
            letter_spacing: node.letter_spacing * k,
            max_lines: if field { None } else { node.max_lines },
            ellipsis: node.ellipsis && !field,
        };
        let width = width.filter(|_| node.wrap || node.ellipsis).map(|w| w.max(1) as f32);
        let look = text_adapter::Look { width, align, style };
        let font = node.font.map(|f| &self.ui.fonts[f]);
        let size = text_adapter::styled(&self.ui.blocks, font, px, &text, &look).0.size();
        Some((text, px, look, (size.0 as i32, size.1 as i32)))
    }

    /// Width and height `i` wants, in 1920x1080 pixels; `room`: the width it
    /// can have, if its parent knows (a column's inside), for wrapping text.
    fn natural(&self, i: usize, room: Option<f32>) -> (f32, f32) {
        let key = room.map(f32::to_bits);
        if let Some((k, size)) = self.sized[i].get() {
            if k == key {
                return size;
            }
        }
        let size = self.natural_now(i, room);
        self.sized[i].set(Some((key, size)));
        size
    }

    fn natural_now(&self, i: usize, room: Option<f32>) -> (f32, f32) {
        let node = &self.nodes[i];
        let [t, r, b, l] = node.padding;
        let room = node.width.or(room);
        let content = match node.kind {
            Kind::Text | Kind::Button => {
                let width = room.map(|w| self.px(w) - self.px(l) - self.px(r));
                self.text(node, true, width)
                    .map_or((0.0, 0.0), |(_, _, _, (tw, th))| (tw as f32 / self.f, th as f32 / self.f))
            }
            Kind::Image => match (node.picture, &node.vector) {
                (Some([_, _, w, h]), _) => (w as f32, h as f32),
                (None, Some((_, icon))) => (icon.view[2] as f32, icon.view[3] as f32),
                (None, None) => (IMAGE_SIZE, IMAGE_SIZE),
            },
            Kind::Screen | Kind::Panel if node.layout == Direction::Wrap => {
                let kids = self.kids(i);
                let inside = room.map(|w| (w - l - r).max(0.0));
                let cells = self.cells(node, &kids, inside);
                let height = cells.iter().map(|c| c[1] + c[3]).fold(0.0, f32::max);
                let width = cells.iter().map(|c| c[0] + c[2]).fold(0.0, f32::max);
                (inside.unwrap_or(width), if node.scroll { 0.0 } else { height })
            }
            Kind::Screen | Kind::Panel => {
                let column = node.layout == Direction::Column;
                let inside = room.filter(|_| column).map(|w| (w - l - r).max(0.0));
                let kids = self.kids(i);
                let sizes: Vec<(f32, f32)> = kids
                    .iter()
                    .map(|&c| {
                        let (w, h) = self.natural(c, inside);
                        if column {
                            (h, w)
                        } else {
                            (w, h)
                        }
                    })
                    .collect();
                let gaps = node.gap * sizes.len().saturating_sub(1) as f32;
                let grows = kids.iter().map(|&c| self.nodes[c].grow);
                let sum = match node.share_whole {
                    // Room for every growing child to get its share at its own natural size.
                    true => {
                        let per_grow = sizes
                            .iter()
                            .zip(grows.clone())
                            .filter(|(_, g)| *g > 0.0)
                            .map(|(s, g)| s.0 / g)
                            .fold(0.0, f32::max);
                        sizes.iter().zip(grows).map(|(s, g)| if g > 0.0 { per_grow * g } else { s.0 }).sum::<f32>()
                    }
                    false => sizes.iter().map(|s| s.0).sum::<f32>(),
                };
                let max = sizes.iter().map(|s| s.1).fold(0.0, f32::max);
                // A scrolling one doesn't grow with its children along its layout.
                let (sum, gaps) = if node.scroll { (0.0, 0.0) } else { (sum, gaps) };
                match node.layout {
                    Direction::Column => (max, sum + gaps),
                    Direction::Row | Direction::Wrap => (sum + gaps, max),
                }
            }
        };
        let padded = match node.kind {
            Kind::Image => content,
            _ => (content.0 + l + r, content.1 + t + b),
        };
        // A percent size comes from the parent when placed: here it is only its minimum.
        let [pw, ph] = node.percent.map(|p| p.map(|_| 0.0));
        let w = pw.or(node.width).unwrap_or(padded.0).max(node.min[0]);
        (w, ph.or(node.height).unwrap_or(padded.1).max(node.min[1]))
    }

    /// Whether `i` shows at this picture width (`show-width`), and as a
    /// repeat's row, whether its list has that many items now.
    fn shown(&self, i: usize) -> bool {
        let node = self.nodes[i];
        !node.hidden
            && node.show_width.map_or(true, |[lo, hi]| (lo..=hi).contains(&self.picture_width))
            && node.row.as_ref().map_or(true, |(list, k)| super::repeat::count(self.values, list) >= *k)
    }

    /// The children of `i` that show.
    fn kids(&self, i: usize) -> Vec<usize> {
        self.nodes[i].children.iter().copied().filter(|&c| self.shown(c)).collect()
    }

    /// `i` and everything in it, not shown.
    fn hide(&self, i: usize, out: &mut [Laid]) {
        out[i].visible = false;
        for &c in &self.nodes[i].children {
            self.hide(c, out);
        }
    }

    /// Puts `i` at `rect` (1920x1080 pixels: x0, y0, x1, y1), then its children.
    fn place(&self, i: usize, rect: [f32; 4], out: &mut [Laid]) {
        let node = &self.nodes[i];
        let [t, r, b, l] = node.padding;
        let pixels = [self.px(rect[0]), self.px(rect[1]), self.px(rect[2]), self.px(rect[3])];
        out[i].rect = pixels;
        out[i].scale = self.f;
        let inner = [pixels[0] + self.px(l), pixels[1] + self.px(t), pixels[2] - self.px(r), pixels[3] - self.px(b)];
        if let Some((text, px, look, (tw, th))) = self.text(node, false, Some(inner[2] - inner[0])) {
            let default = if node.kind == Kind::Button && node.edit.is_none() { Align::Center } else { Align::Start };
            // A block with a width has its lines aligned inside it already.
            let mut x = match node.align.unwrap_or(default) {
                _ if look.width.is_some() => inner[0],
                Align::Start | Align::Stretch => inner[0],
                Align::Center => inner[0] + (inner[2] - inner[0] - tw).div_euclid(2),
                Align::End => inner[2] - tw,
            };
            let y = inner[1] + (inner[3] - inner[1] - th).div_euclid(2);
            if let Some((_, field)) = self.state.fields.iter().find(|(n, _)| *n == i) {
                // The caret and selection; text wider than the field slides left to keep the caret in.
                let font = node.font.map(|f| &self.ui.fonts[f]);
                let (a, b) = field.selection();
                let cols = columns(self.ui, font, px, &look, &field.text, &[field.caret, a, b]);
                let caret_w = self.f.round().max(1.0) as i32;
                x -= (cols[0] + caret_w - (inner[2] - inner[0])).max(0);
                let line = text_adapter::styled(&self.ui.blocks, font, px, " ", &look).0.height as i32;
                let top = inner[1] + (inner[3] - inner[1] - line).div_euclid(2);
                out[i].caret = Some([x + cols[0], top, x + cols[0] + caret_w, top + line]);
                out[i].selection = (a != b).then_some([x + cols[1], top, x + cols[2], top + line]);
            }
            (out[i].text, out[i].text_px, out[i].text_at, out[i].text_look) = (Some(text), px, (x, y), look);
        }
        for &c in node.children.iter().filter(|&&c| !self.shown(c)) {
            self.hide(c, out);
        }
        let kids = self.kids(i);
        if !node.kind.holds() || kids.is_empty() {
            return;
        }
        let inner = [rect[0] + l, rect[1] + t, rect[2] - r, rect[3] - b];
        if node.layout == Direction::Wrap {
            let cells = self.cells(node, &kids, Some(inner[2] - inner[0]));
            let mut top = inner[1];
            if node.scroll {
                let content = cells.iter().map(|c| c[1] + c[3]).fold(0.0, f32::max);
                let max = (content - (inner[3] - inner[1])).max(0.0);
                let wanted = self.state.scroll.iter().find(|s| s.0 == i).map_or(0.0, |s| s.1 as f32);
                out[i].scroll_max = max;
                out[i].scrolled = wanted.clamp(0.0, max);
                top -= out[i].scrolled;
            }
            for (&c, [x, y, w, h]) in kids.iter().zip(cells) {
                self.place(c, [inner[0] + x, top + y, inner[0] + x + w, top + y + h], out);
            }
            return;
        }
        let column = node.layout == Direction::Column;
        let (main_len, cross_len) = match column {
            true => (inner[3] - inner[1], inner[2] - inner[0]),
            false => (inner[2] - inner[0], inner[3] - inner[1]),
        };
        let (main_axis, cross_axis) = if column { (1, 0) } else { (0, 1) };
        let sizes: Vec<(f32, f32)> = kids
            .iter()
            .map(|&c| {
                let (w, h) = self.natural(c, column.then_some(cross_len));
                let (main, cross) = if column { (h, w) } else { (w, h) };
                let child = &self.nodes[c];
                let part = |axis: usize, len: f32, natural: f32| {
                    child.percent[axis].map_or(natural, |p| (len * p / 100.0).max(child.min[axis]))
                };
                (part(main_axis, main_len, main), part(cross_axis, cross_len, cross))
            })
            .collect();
        let gaps = node.gap * (sizes.len() - 1) as f32;
        let grow: f32 = kids.iter().map(|&c| self.nodes[c].grow).sum();
        // What growing children split: the room left over, or with `share whole`
        // everything but the gaps and the children that don't grow.
        let counted = |(s, &c): (&(f32, f32), &usize)| match node.share_whole && self.nodes[c].grow > 0.0 {
            true => 0.0,
            false => s.0,
        };
        let spare = (main_len - gaps - sizes.iter().zip(&kids).map(counted).sum::<f32>()).max(0.0);
        let mains = self.split(node, &kids, &sizes, spare, grow);
        let mut at = if column { inner[1] } else { inner[0] };
        if node.scroll {
            // A window stands for all its rows; its pool sits at the first row in sight.
            let content = match node.window {
                Some([rows, row]) => rows * row,
                None => mains.iter().sum::<f32>() + gaps,
            };
            let max = (content - main_len).max(0.0);
            let wanted = self.state.scroll.iter().find(|s| s.0 == i).map_or(0.0, |s| s.1 as f32);
            out[i].scroll_max = max;
            out[i].scrolled = wanted.clamp(0.0, max);
            at -= match node.window {
                Some([_, row]) => out[i].scrolled - first_row(out[i].scrolled, row) as f32 * row,
                None => out[i].scrolled,
            };
        }
        for ((&c, &(_, cross)), &main) in kids.iter().zip(&sizes).zip(&mains) {
            let child = &self.nodes[c];
            let fixed_cross = if column { child.width } else { child.height }.or(child.percent[cross_axis]);
            let (cross_at, cross) = match node.align.unwrap_or(Align::Stretch) {
                Align::Stretch if fixed_cross.is_none() => (0.0, cross_len),
                Align::Start | Align::Stretch => (0.0, cross),
                Align::Center => ((cross_len - cross) / 2.0, cross),
                Align::End => (cross_len - cross, cross),
            };
            let child_rect = match column {
                true => [inner[0] + cross_at, at, inner[0] + cross_at + cross, at + main],
                false => [at, inner[1] + cross_at, at + main, inner[1] + cross_at + cross],
            };
            self.place(c, child_rect, out);
            at += main + node.gap;
        }
    }

    /// A `layout wrap` grid's cells (x, y, width, height from its inside's corner): as many
    /// columns as the first child's width fits in `width` (one row when unknown), growing
    /// children widened to the column, each row as tall as its tallest child.
    fn cells(&self, node: &Node, kids: &[usize], width: Option<f32>) -> Vec<[f32; 4]> {
        let Some(&first) = kids.first() else { return Vec::new() };
        let gap = node.gap;
        let cell = self.natural(first, None).0.max(1.0);
        let columns = match width {
            // As many columns as fit, however few children: a short list keeps the grid's cell width.
            Some(w) => (((w + gap) / (cell + gap)).floor() as usize).max(1),
            None => kids.len(),
        };
        let column_w = width.map_or(cell, |w| ((w - gap * (columns - 1) as f32) / columns as f32).max(cell));
        let mut out = Vec::with_capacity(kids.len());
        let mut y = 0.0;
        for line in kids.chunks(columns) {
            let sizes: Vec<(f32, f32)> = line
                .iter()
                .map(|&c| {
                    let w = if self.nodes[c].grow > 0.0 { column_w } else { self.natural(c, None).0 };
                    (w, self.natural(c, Some(w)).1)
                })
                .collect();
            let tall = sizes.iter().map(|s| s.1).fold(0.0, f32::max);
            for (k, (w, _)) in sizes.into_iter().enumerate() {
                out.push([k as f32 * (column_w + gap), y, w, tall]);
            }
            y += tall + gap;
        }
        out
    }

    /// Each child's main length: its natural size plus its part of `spare` by
    /// `grow`. With `share whole` a growing child gets its part of `spare`
    /// alone, but never less than its natural size (which holds its min-width or
    /// min-height): such a child keeps its natural size and the others split
    /// what is left, again by grow, until every part fits.
    fn split(&self, node: &Node, kids: &[usize], sizes: &[(f32, f32)], spare: f32, grow: f32) -> Vec<f32> {
        let grows: Vec<f32> = kids.iter().map(|&c| self.nodes[c].grow).collect();
        if !node.share_whole {
            return sizes
                .iter()
                .zip(&grows)
                .map(|(s, &g)| s.0 + if grow > 0.0 { spare * g / grow } else { 0.0 })
                .collect();
        }
        let mut fixed = vec![false; sizes.len()];
        loop {
            let open = |i: usize| grows[i] > 0.0 && !fixed[i];
            let (mut pool, mut total) = (spare, 0.0);
            for i in 0..sizes.len() {
                match open(i) {
                    true => total += grows[i],
                    false if grows[i] > 0.0 => pool -= sizes[i].0,
                    false => {}
                }
            }
            let part = |i: usize| pool * grows[i] / total;
            let short: Vec<usize> = (0..sizes.len()).filter(|&i| open(i) && part(i) < sizes[i].0).collect();
            if short.is_empty() {
                return (0..sizes.len()).map(|i| if open(i) { part(i) } else { sizes[i].0 }).collect();
            }
            for i in short {
                fixed[i] = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::parse;

    fn lay(text: &str, size: (usize, usize)) -> (Ui, Vec<Laid>) {
        let (file, problems) = parse(text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let ui = Ui::build(&[("t.ui".to_string(), file)]);
        let state = UiState::start(&ui);
        let laid = layout(&ui, &state, size, &Values::default());
        (ui, laid)
    }

    fn rect(ui: &Ui, laid: &[Laid], path: &str) -> [i32; 4] {
        laid[ui.find(path).unwrap()].rect
    }

    const MENU: &str = "lumel ui 1\nscreen m\n  anchor top-left 100 50\n  width 400\n  height 300\n  padding 10\n  \
        gap 20\n  shown\npanel m/a\n  height 50\npanel m/b\n  height 30\n  grow 1\npanel m/c\n  width 100\n  \
        height 40\n  grow 3\n";

    #[test]
    fn a_wrap_panel_lays_its_children_out_as_a_grid() {
        // 5 tiles at least 100 wide in 350: 3 columns of (350 - 2 * 10) / 3 = 110, then a second row.
        let mut grid =
            "lumel ui 1\nscreen s\n  anchor top-left\n  layout wrap\n  width 350\n  gap 10\n  shown\n".to_string();
        for k in 1..=5 {
            grid += &format!("panel s/t{k}\n  min-width 100\n  height {}\n  grow 1\n", if k == 2 { 60 } else { 40 });
        }
        let (ui, laid) = lay(&grid, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s/t1"), [0, 0, 110, 60], "a row is as tall as its tallest");
        assert_eq!(rect(&ui, &laid, "s/t3"), [240, 0, 350, 60]);
        assert_eq!(rect(&ui, &laid, "s/t4"), [0, 70, 110, 110], "the next row, not stretched wider");
        assert_eq!(rect(&ui, &laid, "s/t5"), [120, 70, 230, 110]);
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 350, 110]);
        // Two tiles where three fit keep the three columns' width, not half the row each.
        let two: String = grid.lines().take_while(|l| !l.starts_with("panel s/t3")).map(|l| format!("{l}\n")).collect();
        let (ui, laid) = lay(&two, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s/t2"), [120, 0, 230, 60]);
    }

    #[test]
    fn share_whole_splits_the_whole_row_by_grow_and_fits_the_widest() {
        // Two growing panels of natural widths 100 and 40, a fixed 30 one, gaps of 10.
        let row = "lumel ui 1\nscreen s\n  anchor top-left\n  layout row\n  gap 10\n  share whole\n  shown\n\
            panel s/a\n  width 100\n  height 20\n  grow 1\npanel s/b\n  width 40\n  height 20\n  grow 1\n\
            panel s/c\n  width 30\n  height 20\n";
        let (ui, laid) = lay(row, (1920, 1080));
        // The row fits each growing panel at the widest one's share: 100 + 100 + 30 + 2 gaps = 250.
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 250, 20]);
        assert_eq!(rect(&ui, &laid, "s/a"), [0, 0, 100, 20]);
        assert_eq!(rect(&ui, &laid, "s/b"), [110, 0, 210, 20], "equal to a, not 40 + a share of the spare");
        assert_eq!(rect(&ui, &laid, "s/c"), [220, 0, 250, 20], "not growing: its own width");
        // In a wider row they still come out equal: (400 - 30 - 20) / 2 = 175 each.
        let (ui, laid) = lay(&row.replace("  share whole\n", "  share whole\n  width 400\n"), (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s/a"), [0, 0, 175, 20]);
        assert_eq!(rect(&ui, &laid, "s/b"), [185, 0, 360, 20]);
        // `share spare` (the default) keeps natural sizes plus equal spare: 100 + 50, 40 + 50.
        let (ui, laid) = lay(&row.replace("  share whole\n", "  width 290\n"), (1920, 1080));
        assert_eq!((rect(&ui, &laid, "s/a"), rect(&ui, &laid, "s/b")), ([0, 0, 150, 20], [160, 0, 250, 20]));
    }

    #[test]
    fn share_whole_never_cuts_a_child_below_its_natural_size() {
        // An equal half of 400 is 200, but a is at least 300: it keeps 300, b gets the rest.
        let row = "lumel ui 1\nscreen s\n  anchor top-left\n  layout row\n  width 400\n  share whole\n  shown\n\
            panel s/a\n  min-width 300\n  height 20\n  grow 1\npanel s/b\n  height 20\n  grow 1\n";
        let (ui, laid) = lay(row, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s/a"), [0, 0, 300, 20]);
        assert_eq!(rect(&ui, &laid, "s/b"), [300, 0, 400, 20]);
        // Three children, one held: the other two split what is left equally.
        let three = row.replace("width 400", "width 700") + "panel s/c\n  height 20\n  grow 1\n";
        let (ui, laid) = lay(&three, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s/a"), [0, 0, 300, 20]);
        assert_eq!((rect(&ui, &laid, "s/b"), rect(&ui, &laid, "s/c")), ([300, 0, 500, 20], [500, 0, 700, 20]));
    }

    #[test]
    fn min_sizes_hold_until_the_content_is_bigger() {
        let text = "lumel ui 1\nscreen s\n  anchor top-left\n  min-width 300\n  min-height 50\n  shown\n\
            panel s/a\n  width 120\n  height 80\n";
        let (ui, laid) = lay(text, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 300, 80], "300 wide at least; 80 tall from its child");
        let (ui, laid) = lay(&text.replace("width 120", "width 420"), (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 420, 80], "wider content grows it, never clipped");
    }

    #[test]
    fn a_column_stacks_its_children_and_shares_spare_room_by_grow() {
        let (ui, laid) = lay(MENU, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "m"), [100, 50, 500, 350]);
        // Inside: 60..490 across, 60..340 down. Children 50 + 30 + 40 + two gaps of 20 = 160; spare 120.
        assert_eq!(rect(&ui, &laid, "m/a"), [110, 60, 490, 110], "stretched across");
        assert_eq!(rect(&ui, &laid, "m/b"), [110, 130, 490, 190], "30 + a quarter of 120");
        assert_eq!(rect(&ui, &laid, "m/c"), [110, 210, 210, 340], "40 + three quarters; its own width");
        assert!(laid.iter().all(|l| l.visible));
    }

    #[test]
    fn the_scale_follows_the_height_and_rounds_each_edge() {
        let (ui, laid) = lay(MENU, (1280, 720));
        // Two thirds of each number above, each edge rounded.
        assert_eq!(rect(&ui, &laid, "m"), [67, 33, 333, 233]);
        assert_eq!(rect(&ui, &laid, "m/b"), [73, 87, 327, 127]);
        let wide = MENU.replace("  shown\n", "  shown\n  scale width\n");
        let (ui, laid) = lay(&wide, (960, 1080));
        assert_eq!(rect(&ui, &laid, "m"), [50, 25, 250, 175], "half, from the width");
    }

    #[test]
    fn anchors_place_a_screen_on_any_of_nine_points() {
        for (point, wanted) in [
            ("top-left", [0, 0, 200, 100]),
            ("center", [860, 490, 1060, 590]),
            ("bottom-right", [1720, 980, 1920, 1080]),
            ("top 0 30", [860, 30, 1060, 130]),
            ("left -10 0", [-10, 490, 190, 590]),
        ] {
            let text = format!("lumel ui 1\nscreen s\n  anchor {point}\n  width 200\n  height 100\n");
            let (ui, laid) = lay(&text, (1920, 1080));
            assert_eq!(rect(&ui, &laid, "s"), wanted, "{point}");
            assert!(!laid[0].visible, "not shown");
        }
        // A wider picture than 16:9 keeps the height's scale: the canvas is wider.
        let (ui, laid) = lay("lumel ui 1\nscreen s\n  anchor right\n  width 200\n  height 100\n", (2560, 1080));
        assert_eq!(rect(&ui, &laid, "s"), [2360, 490, 2560, 590]);
    }

    #[test]
    fn a_row_with_text_sizes_to_its_text_and_aligns_across() {
        let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  width 1000\n  \
            height 100\n  layout row\n  align center\n  font f\n  size 14\ntext s/a\n  label \"AB\"\nbutton s/b\n  \
            label \"C\"\n  padding 5\n";
        let (ui, laid) = lay(text, (1920, 1080));
        // Each text is as big as the font says at 14 px; centred across the 100 high row.
        let (aw, ah) = text_adapter::measure(&ui.blocks, Some(&ui.fonts[0]), 14.0, "AB");
        let (cw, ch) = text_adapter::measure(&ui.blocks, Some(&ui.fonts[0]), 14.0, "C");
        assert!(aw > cw && cw > 0 && ah == ch && ah > 0, "{aw}x{ah} {cw}x{ch}");
        let middle = |h: i32| ((100 - h) as f32 / 2.0).round() as i32; // edges round to the nearest pixel
        let top = middle(ah);
        assert_eq!(rect(&ui, &laid, "s/a"), [0, top, aw, top + ah]);
        assert_eq!(laid[ui.find("s/a").unwrap()].text_at, (0, top));
        // "C" plus 5 all round, right after "AB", centred across.
        let top = middle(ch + 10);
        assert_eq!(rect(&ui, &laid, "s/b"), [aw, top, aw + cw + 10, top + ch + 10]);
        assert_eq!(laid[ui.find("s/b").unwrap()].text_at, (aw + 5, top + 5));
    }

    #[test]
    fn wrapped_text_takes_its_column_width_and_grows_down() {
        let text = "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  width 200\n  \
            padding 10\n  font f\n  size 20\n  shown\ntext s/a\n  label \"one two three four five six seven eight nine ten eleven twelve\"\n  \
            wrap on\n  line-height 30\n";
        let (ui, laid) = lay(text, (1920, 1080));
        let a = &laid[ui.find("s/a").unwrap()];
        assert_eq!((a.rect[0], a.rect[2]), (10, 190), "stretched across the column");
        let lines = (a.rect[3] - a.rect[1]) / 30;
        assert!(lines >= 3 && a.rect[3] - a.rect[1] == lines * 30, "{:?}: whole 30 px lines", a.rect);
        let (block, _) =
            text_adapter::styled(&ui.blocks, Some(&ui.fonts[0]), 20.0, a.text.as_ref().unwrap(), &a.text_look);
        assert!(block.size().0 <= 180 && block.lines.len() as i32 == lines);
        // Two lines at most, the second ended in dots: two lines tall.
        let (ui, laid) = lay(&text.replace("  wrap on\n", "  wrap on\n  max-lines 2\n  ellipsis on\n"), (1920, 1080));
        let a = &laid[ui.find("s/a").unwrap()];
        assert_eq!(a.rect[3] - a.rect[1], 60);
        // With no width to wrap at, it is one line as wide as it needs: the screen grows.
        let (ui, laid) = lay(&text.replace("  width 200\n", ""), (1920, 1080));
        let a = rect(&ui, &laid, "s/a");
        assert!(rect(&ui, &laid, "s")[2] > 200 && a[3] - a[1] == 30, "{a:?}");
    }

    #[test]
    fn percent_sizes_fixed_scale_ui_scale_and_show_width() {
        let text = "lumel ui 1\nscreen s\n  anchor top-left\n  width 50%\n  height 100%\n  layout row\n  shown\n\
            panel s/side\n  width 25%\n  show-width 1280\npanel s/main\n  grow 1\n";
        let (ui, laid) = lay(text, (1920, 1080));
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 960, 1080], "half the picture");
        assert_eq!(rect(&ui, &laid, "s/side"), [0, 0, 240, 1080], "a quarter of its parent, stretched across");
        assert_eq!(rect(&ui, &laid, "s/main"), [240, 0, 960, 1080]);
        // Narrower than 1280: the side panel is hidden and takes no room.
        let (ui, laid) = lay(text, (1100, 650));
        let side = &laid[ui.find("s/side").unwrap()];
        assert!(!side.visible && laid[0].visible, "hidden, the screen still shown");
        assert_eq!(rect(&ui, &laid, "s/main"), [0, 0, 550, 650]);
        // Fixed: 1920x1080 pixels are picture pixels at any size; ui-scale multiplies every screen.
        let fixed = "lumel ui 1\nscreen s\n  anchor top-left\n  width 200\n  height 100\n  scale fixed\n";
        let (ui, laid) = lay(fixed, (1280, 720));
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 200, 100]);
        let mut state = UiState::start(&ui);
        state.ui_scale = 150;
        let laid = layout(&ui, &state, (1280, 720), &Values::default());
        assert_eq!(laid[0].rect, [0, 0, 300, 150]);
        // Dpi: the screen's dots per inch over 96, at any picture size; ui-scale on top.
        let dpi = "lumel ui 1\nscreen s\n  anchor top-left\n  width 200\n  height 100\n  scale dpi\n";
        let (ui, laid) = lay(dpi, (1280, 720));
        assert_eq!(rect(&ui, &laid, "s"), [0, 0, 200, 100], "96 dpi: picture pixels");
        let mut state = UiState::start(&ui);
        state.dpi = 144;
        assert_eq!(layout(&ui, &state, (1280, 720), &Values::default())[0].rect, [0, 0, 300, 150]);
        state.ui_scale = 50;
        assert_eq!(layout(&ui, &state, (3840, 2160), &Values::default())[0].rect, [0, 0, 150, 75]);
    }

    #[test]
    fn values_fill_in() {
        let named = std::rc::Rc::new(vec![("crates".to_string(), "2".to_string())]);
        let v = Values { score: 7, steps: 60 * 75 + 59, coins_left: 3, fps: 144, named, ..Values::default() };
        assert_eq!(fill("{score} {time} {coins_left} {fps} {text_size}", &v, 150), "7 1:15 3 144 150%");
        assert_eq!(fill("{crates}/{doors}", &v, 100), "2/{doors}", "a value no script set yet stays as written");
        // 75.983 s: a pattern picks the units; the largest written holds the rest.
        let clocked = fill("{time:m:ss.ff} {time:s} {time:hh:mm:ss} {time:s.fff}x {time:", &v, 100);
        assert_eq!(clocked, "1:15.98 75 00:01:15 75.983x {time:");
        let hours = Values { steps: 60 * 3725, ..Values::default() };
        assert_eq!(fill("{time:h:mm:ss} {time:m:ss} {time}", &hours, 100), "1:02:05 62:05 62:05");
        // A value's text with braces in it is shown as it is, never filled in again.
        let named = std::rc::Rc::new(vec![("a".to_string(), "{b}".to_string()), ("b".to_string(), "x".to_string())]);
        let v = Values { named, ..v };
        assert_eq!(fill("{a} {b} {", &v, 100), "{b} x {");
    }

    #[test]
    fn a_value_is_found_by_name_even_through_an_index_made_for_other_values() {
        let pair = |n: &str, t: &str| (n.to_string(), t.to_string());
        let v = Values { named: std::rc::Rc::new(vec![pair("a", "1"), pair("b", "2")]), ..Values::default() };
        assert_eq!((v.text("a"), v.text("b"), v.text("c")), (Some("1"), Some("2"), None));
        // Other values keeping the first index (made at the first lookup): still right.
        let w = Values { named: std::rc::Rc::new(vec![pair("b", "3"), pair("c", "4")]), ..v.clone() };
        assert_eq!((w.text("a"), w.text("b"), w.text("c")), (None, Some("3"), Some("4")));
        // Values over them win.
        let o = Values { over: std::rc::Rc::new(vec![pair("b", "tip")]), ..w };
        assert_eq!((o.text("b"), o.text("c")), (Some("tip"), Some("4")));
    }
}
