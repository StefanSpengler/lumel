//! Drags: a panel's edge resizes it (within the sizes in `prefs.rs`), and a
//! field's caption (X, Y, Z...) changes its number by the row's step per
//! pixel. A whole drag is one edit, so one undo takes it back.

use super::prefs;
use super::Studio;

/// A drag under way.
#[derive(Clone, Debug, PartialEq)]
pub enum Drag {
    /// Which edge (left, right, output) and its size when the drag began.
    Edge(&'static str, f32),
    /// Property row K, field I, and the number when the drag began.
    Scrub(usize, usize, f32),
}

impl Studio {
    pub(super) fn dragged(&mut self, path: &str, dx: f32, dy: f32) {
        let scale = self.state.dpi as f32 / 96.0;
        let (dx, dy) = (dx / scale, dy / scale);
        let edge = |name: &str| path.ends_with(&format!("/{name}"));
        if self.drag.is_none() {
            // From the width shown (a small window may show the panels narrower than set).
            let (left, right) = self.side_widths();
            self.drag = if edge("left_edge") {
                Some(Drag::Edge("left", left))
            } else if edge("right_edge") {
                Some(Drag::Edge("right", right))
            } else if edge("out_edge") {
                // Dragging the edge of folded panels opens them again.
                self.prefs.bottom_folded = false;
                Some(Drag::Edge("output", self.prefs.output_height))
            } else {
                scrub_of(path).and_then(|(k, i)| {
                    let start = self.props.get(k)?.fields.get(i)?.1.parse::<f32>().ok()?;
                    Some(Drag::Scrub(k, i, start))
                })
            };
        }
        match self.drag.clone() {
            Some(Drag::Edge("left", start)) => {
                self.prefs.objects_width = (start + dx).clamp(prefs::OBJECTS[1], prefs::OBJECTS[2]).round()
            }
            Some(Drag::Edge("right", start)) => {
                self.prefs.props_width = (start - dx).clamp(prefs::PROPS[1], prefs::PROPS[2]).round()
            }
            Some(Drag::Edge(_, start)) => {
                self.prefs.output_height = (start - dy).clamp(prefs::OUTPUT[1], prefs::OUTPUT[2]).round()
            }
            Some(Drag::Scrub(k, i, start)) => {
                let Some(row) = self.props.get(k) else { return };
                let mut value = round(start + dx * row.step, row.step);
                // A number the file takes only in a range stays in it (metallic 0 to 1...).
                if let Some(p) = lumel::control::object_value::ObjectValue::from_name(&row.keyword) {
                    let (lo, hi, above) = p.range(i);
                    value = value.clamp(if above { lo + row.step } else { lo }, hi);
                }
                let merge = format!("{} {}", row.keyword, k);
                if let Some((keyword, rest)) = Self::row_line(row, i, &format_number(value)) {
                    self.edit(&keyword, &rest, Some(&merge));
                }
            }
            None => {}
        }
    }

    pub(super) fn dropped(&mut self) {
        self.doc.end_merge();
        self.drag = None;
    }
}

/// Property row and field of a caption's path (`.../prow@K/axI`), from 0.
fn scrub_of(path: &str) -> Option<(usize, usize)> {
    let mut parts = path.rsplit('/');
    let i = parts.next()?.strip_prefix("ax")?.parse::<usize>().ok()?;
    let k = parts.find_map(|p| p.rsplit_once('@').and_then(|(_, k)| k.parse::<usize>().ok()))?;
    Some((k.checked_sub(1)?, i.checked_sub(1)?))
}

/// `v` to the precision a drag step of `step` gives.
fn round(v: f32, step: f32) -> f32 {
    let places = (-step.log10()).ceil().max(0.0) as i32;
    let f = 10f32.powi(places);
    (v * f).round() / f
}

/// A number as a scene file would write it.
fn format_number(v: f32) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    format!("{v}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_name_their_row_and_field() {
        assert_eq!(scrub_of("studio/props/list/prow@3/fields/ax2"), Some((2, 1)));
        assert_eq!(scrub_of("studio/props/list/prow@3/fields/name"), None);
        assert_eq!(round(1.23456, 0.01), 1.23);
        assert_eq!(format_number(round(-0.0001, 0.01)), "0");
    }
}
