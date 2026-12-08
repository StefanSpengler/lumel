//! The handles in the studio: on the last selected object while editing
//! (none while playing), handed to the UI as lines, and a press on one
//! starting a drag that edits every selected object.
//!
//! Values for the `.ui`: line lists (each item "X1 Y1 X2 Y2 WIDTH" from
//! the view's corner): `hd_under` (a dark line under each piece so they
//! read on light and dark scenes), `hd_back` (far ring halves), and per
//! axis `hd_x` `hd_y` `hd_z` `hd_all` (the scale centre) at rest, with an
//! `h` after the name for the part under the mouse or dragged. The axis
//! letters' places `hl_N_x` `hl_N_y` and `hl_N_on` (N is x, y or z; shown on
//! the move and scale axes), and `tool`, `space` (world or local) and `snap`
//! (on or off) for the tool bar.

use super::handle_drag::{local_axes, HandleDrag, Start};
use super::handles::{self, Frame, Handles, Part, Seg, Tool};
use super::input::Input;
use super::look::{view_camera, view_rect};
use super::Studio;
use lumel::math::Vec3;

/// The line lists and how many items the `.ui` repeats of each, in drawing order.
const LISTS: [(&str, usize); 10] = [
    ("hd_under", 220),
    ("hd_back", 110),
    ("hd_x", 80),
    ("hd_xh", 80),
    ("hd_y", 80),
    ("hd_yh", 80),
    ("hd_z", 80),
    ("hd_zh", 80),
    ("hd_all", 2),
    ("hd_allh", 2),
];

impl Studio {
    /// The view as the handles see it (its camera, box and scale).
    pub(super) fn handle_frame(&self) -> Option<Frame> {
        let rect = view_rect(self)?;
        Some(Frame { camera: view_camera(self), rect, scale: self.state.dpi as f32 / 96.0 })
    }

    /// An object's place, turn and size as its file lines say (defaults where it has none).
    pub(super) fn start_of(&self, name: &str) -> Option<Start> {
        self.doc.file.objects.iter().any(|o| o.name == name).then_some(())?;
        let three = |keyword: &str, default: f32| {
            let n: Vec<f32> = self
                .doc
                .line(name, keyword)
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|w| w.parse().ok())
                .collect();
            match n[..] {
                [x, y, z] => Vec3::new(x, y, z),
                [v] => Vec3::splat(v),
                _ => Vec3::splat(default),
            }
        };
        Some(Start { name: name.to_string(), at: three("at", 0.0), turn: three("turn", 0.0), size: three("size", 1.0) })
    }

    /// The handles on the last selected object now, with their pieces.
    pub(super) fn handles(&self, frame: &Frame) -> Option<(Handles, Vec<Seg>)> {
        if self.playing.is_some() {
            return None;
        }
        let start = self.start_of(self.selected.last()?)?;
        let local = self.local || self.tool == Tool::Scale;
        let axes =
            if local { local_axes(start.turn) } else { [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)] };
        let h = Handles::new(frame, start.at, axes, self.tool)?;
        let segs = handles::segments(&h, frame);
        Some((h, segs))
    }

    /// Where part `name` of the handles is now (picture pixels), for run files:
    /// `x` `y` `z` (move axes), `plane-x`.., `ring-x`.., `scale-x`.., `scale-all`.
    pub fn handle_point(&self, name: &str) -> Option<[i16; 2]> {
        let axis = |w: &str| ["x", "y", "z"].iter().position(|a| *a == w);
        let part = match name.split_once('-') {
            None => Part::Axis(axis(name)?),
            Some(("plane", a)) => Part::Plane(axis(a)?),
            Some(("ring", a)) => Part::Ring(axis(a)?),
            Some(("scale", "all")) => Part::ScaleAll,
            Some(("scale", a)) => Part::Scale(axis(a)?),
            _ => return None,
        };
        let frame = self.handle_frame()?;
        let (_, segs) = self.handles(&frame)?;
        let mine: Vec<&Seg> = segs.iter().filter(|s| s.part == part && !s.back).collect();
        let mid = |s: &Seg| [(s.a[0] + s.b[0]) / 2.0, (s.a[1] + s.b[1]) / 2.0];
        let at = match part {
            Part::Plane(_) => {
                let n = mine.len().max(1) as f32;
                [mine.iter().map(|s| s.a[0]).sum::<f32>() / n, mine.iter().map(|s| s.a[1]).sum::<f32>() / n]
            }
            Part::Ring(_) => mid(mine.get(mine.len() / 2)?),
            Part::Scale(_) => mid(mine.last()?),
            _ => mid(mine.first()?),
        };
        Some([(frame.rect[0] as f32 + at[0] * frame.scale) as i16, (frame.rect[1] as f32 + at[1] * frame.scale) as i16])
    }

    /// A snap menu choice: `move 0.5`, `turn 15` or `size 0.1` (snapping turns on with it).
    pub(super) fn set_snap_step(&mut self, arg: &str) {
        use super::prefs::{SNAP_MOVE, SNAP_SIZE, SNAP_TURN};
        let Some((what, n)) = arg.split_once(' ') else { return };
        let Some(n) = n.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else { return };
        let snap = &mut self.prefs.snap;
        match what {
            "move" => snap.moves = n.clamp(SNAP_MOVE[1], SNAP_MOVE[2]),
            "turn" => snap.turns = n.clamp(SNAP_TURN[1], SNAP_TURN[2]),
            "size" => snap.sizes = n.clamp(SNAP_SIZE[1], SNAP_SIZE[2]),
            _ => return,
        }
        snap.on = true;
    }

    /// The mouse in UI pixels from the view's corner.
    fn mouse_in(&self, frame: &Frame) -> Option<[f32; 2]> {
        let [x, y] = self.state.pointer?;
        Some([(x as f32 - frame.rect[0] as f32) / frame.scale, (y as f32 - frame.rect[1] as f32) / frame.scale])
    }

    /// A press in the view: on a handle it starts a drag (and is no pick).
    pub(super) fn grab_handle(&mut self) -> bool {
        let Some(frame) = self.handle_frame() else { return false };
        let (Some((h, segs)), Some(at)) = (self.handles(&frame), self.mouse_in(&frame)) else { return false };
        let Some(part) = handles::pick(&segs, at) else { return false };
        let objects = self.selected.iter().filter_map(|n| self.start_of(n)).collect();
        let local = self.local || self.tool == Tool::Scale;
        self.handle_drag = Some(HandleDrag { part, handles: h, from: at, objects, local });
        true
    }

    /// While a handle is dragged: every selected object follows the mouse; letting go ends the undo step.
    pub(super) fn drag_handle(&mut self, input: &Input) {
        let Some(drag) = &self.handle_drag else { return };
        if input.release || self.playing.is_some() {
            self.handle_drag = None;
            self.doc.end_merge();
            return;
        }
        let Some(frame) = self.handle_frame() else { return };
        let Some(to) = self.mouse_in(&frame) else { return };
        let snapping = self.prefs.snap.on != input.ctrl;
        let step = snapping.then_some(match drag.part {
            Part::Axis(_) | Part::Plane(_) => self.prefs.snap.moves,
            Part::Ring(_) => self.prefs.snap.turns,
            Part::Scale(_) | Part::ScaleAll => self.prefs.snap.sizes,
        });
        let lines = drag.lines(&frame, to, step);
        if lines.is_empty() {
            return;
        }
        match self.doc.set_many(&lines, Some("handle")) {
            Ok(()) => self.rebuild(),
            Err(e) => self.say("error", e),
        }
    }
}

/// Hands the handles to the UI: their lines, the axis letters and the tool bar's state.
pub fn publish(s: &mut Studio, frame: Option<&Frame>) {
    s.set_pub("tool", s.tool.name());
    s.set_pub("space", if s.local { "local" } else { "world" });
    s.set_pub("snap", if s.prefs.snap.on { "on" } else { "off" });
    let snap = s.prefs.snap;
    s.set_pub("snap_move", format!("{}", snap.moves));
    s.set_pub("snap_turn", format!("{}", snap.turns));
    s.set_pub("snap_size", format!("{}", snap.sizes));
    let shown = frame.and_then(|f| s.handles(f).map(|(h, segs)| (f, h, segs)));
    let Some((frame, h, segs)) = shown else {
        for (name, _) in LISTS {
            s.set_list(name, Vec::new());
        }
        for n in ["x", "y", "z"] {
            s.set_pub(&format!("hl_{n}_on"), "0");
        }
        return;
    };
    let hot = match &s.handle_drag {
        Some(d) => Some(d.part),
        None if s.flying => None,
        None => s.mouse_in(frame).and_then(|at| handles::pick(&segs, at)),
    };
    let text = |seg: &Seg, width: f32| {
        let n = |v: f32| format!("{}", (v * 10.0).round() / 10.0);
        format!("{} {} {} {} {}", n(seg.a[0]), n(seg.a[1]), n(seg.b[0]), n(seg.b[1]), n(width))
    };
    // Lists by colour: under, back, then each axis (x, y, z, all) at rest and hot.
    let mut lists: Vec<Vec<String>> = vec![Vec::new(); LISTS.len()];
    for seg in &segs {
        let is_hot = hot == Some(seg.part);
        let width = if is_hot { seg.width + 1.0 } else { seg.width };
        if seg.back {
            lists[1].push(text(seg, width));
            continue;
        }
        lists[0].push(text(seg, width + 2.5));
        let axis = match seg.part {
            Part::Axis(k) | Part::Plane(k) | Part::Ring(k) | Part::Scale(k) => k,
            Part::ScaleAll => 3,
        };
        lists[2 + axis * 2 + is_hot as usize].push(text(seg, width));
    }
    for ((name, most), list) in LISTS.into_iter().zip(lists) {
        s.set_list(name, list.into_iter().take(most));
    }
    // The axis letters, past the move and scale tips.
    for (k, n) in ["x", "y", "z"].into_iter().enumerate() {
        let tip = (h.tool != Tool::Rotate).then(|| frame.screen(h.pivot + h.axes[k] * (h.metres * 1.22))).flatten();
        let [x0, y0] = [frame.rect[0] as f32 / frame.scale, frame.rect[1] as f32 / frame.scale];
        match tip {
            Some([x, y]) => {
                s.set_pub(&format!("hl_{n}_x"), format!("{}", (x0 + x - 8.0).round()));
                s.set_pub(&format!("hl_{n}_y"), format!("{}", (y0 + y - 8.0).round()));
                s.set_pub(&format!("hl_{n}_on"), "1");
            }
            None => s.set_pub(&format!("hl_{n}_on"), "0"),
        }
    }
}
