//! Marks: lines and labels in the world that scripts draw to see what they
//! do (`draw_line`, `draw_box`, `draw_text`). They are drawn over the
//! finished picture like the boxes overlay (`render::overlay`), ignore
//! depth, and last one step: the game clears them before its scripts run.

use crate::math::Vec3;

/// The most lines and labels one step may hold (a script that draws in a loop meets this, not the memory).
pub const MAX_MARKS: usize = 10_000;

/// This step's marks.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    /// From, to and color (`0x00RRGGBB`) of each line.
    pub lines: Vec<(Vec3, Vec3, u32)>,
    /// Where each label sits and its text.
    pub labels: Vec<(Vec3, String)>,
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.labels.is_empty()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.labels.clear();
    }

    /// Whether another mark fits ([`MAX_MARKS`]).
    pub fn has_room(&self) -> bool {
        self.lines.len() + self.labels.len() < MAX_MARKS
    }
}
