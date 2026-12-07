//! The `cmap` table: which glyph draws each character. Reads format 12 (all
//! of Unicode) when the font has it, else format 4 (the first 65,536
//! characters). Both become one sorted list of runs, so a lookup is a binary search.

use super::read::Table;

/// Characters `start..=end` map to glyphs `glyph, glyph + 1, ...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: u32,
    pub end: u32,
    pub glyph: u32,
}

/// The font's character map: sorted runs that never overlap.
#[derive(Clone, Debug, Default)]
pub struct Cmap {
    runs: Vec<Run>,
}

impl Cmap {
    /// The glyph for `c`, if the font maps it to one below `glyph_count`
    /// (glyph 0 is the font's "missing" glyph, so it counts as none).
    pub fn glyph(&self, c: char, glyph_count: usize) -> Option<u16> {
        let c = c as u32;
        let i = self.runs.partition_point(|r| r.end < c);
        let run = self.runs.get(i).filter(|r| r.start <= c)?;
        let g = run.glyph as u64 + (c - run.start) as u64;
        (g > 0 && g < glyph_count as u64).then_some(g as u16)
    }

    pub fn parse(t: Table) -> Result<Cmap, String> {
        let count = t.u16(2)? as usize;
        // Best first: Unicode full repertoire (format 12), then BMP (format 4).
        let (mut best12, mut best4) = (None, None);
        for i in 0..count {
            let rec = 4 + i * 8;
            let (platform, encoding, offset) = (t.u16(rec)?, t.u16(rec + 2)?, t.u32(rec + 4)? as usize);
            let unicode = platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10));
            if !unicode {
                continue;
            }
            match t.u16(offset)? {
                12 => best12 = best12.or(Some(offset)),
                4 => best4 = best4.or(Some(offset)),
                _ => {}
            }
        }
        let mut runs = match (best12, best4) {
            (Some(at), _) => format12(t.from(at)?)?,
            (None, Some(at)) => format4(t.from(at)?)?,
            (None, None) => {
                return Err(
                    "the cmap table has no Unicode map of format 4 or 12 (other formats are not supported)".into()
                )
            }
        };
        runs.sort_by_key(|r| r.start);
        if runs.windows(2).any(|w| w[0].end >= w[1].start) {
            return Err("the cmap table maps one character twice (its ranges overlap)".into());
        }
        Ok(Cmap { runs })
    }
}

/// Segments of `end`, `start`, `delta` and `range offset`, with 16-bit
/// glyph arithmetic; turned into runs one character at a time.
fn format4(t: Table) -> Result<Vec<Run>, String> {
    let segments = t.u16(6)? as usize / 2;
    let ends = 14;
    let starts = ends + segments * 2 + 2;
    let deltas = starts + segments * 2;
    let range_offsets = deltas + segments * 2;
    let mut runs: Vec<Run> = Vec::new();
    let mut previous_end = None;
    for s in 0..segments {
        let (end, start) = (t.u16(ends + s * 2)? as u32, t.u16(starts + s * 2)? as u32);
        let (delta, range) = (t.u16(deltas + s * 2)?, t.u16(range_offsets + s * 2)? as usize);
        if start > end {
            return Err(format!("the cmap format 4 segment {s} starts at {start} after its end {end}"));
        }
        // Sorted and apart, checked before expanding: at most 65,536 characters in all.
        if previous_end.is_some_and(|p| start <= p) {
            return Err("the cmap table maps one character twice (its ranges overlap)".into());
        }
        previous_end = Some(end);
        for c in start..=end {
            if c == 0xffff {
                break; // the closing segment
            }
            let glyph = if range == 0 {
                (c as u16).wrapping_add(delta)
            } else {
                let at = range_offsets + s * 2 + range + (c - start) as usize * 2;
                match t.u16(at)? {
                    0 => 0,
                    g => g.wrapping_add(delta),
                }
            };
            if glyph == 0 {
                continue;
            }
            match runs.last_mut() {
                Some(r) if r.end + 1 == c && r.glyph + (c - r.start) == glyph as u32 => r.end = c,
                _ => runs.push(Run { start: c, end: c, glyph: glyph as u32 }),
            }
        }
    }
    Ok(runs)
}

fn format12(t: Table) -> Result<Vec<Run>, String> {
    let groups = t.u32(12)? as usize;
    // Checked before reserving, so a huge count can't ask for memory the file doesn't back.
    t.slice(16, groups.saturating_mul(12))?;
    let mut runs = Vec::with_capacity(groups);
    for g in 0..groups {
        let at = 16 + g * 12;
        let (start, end, glyph) = (t.u32(at)?, t.u32(at + 4)?, t.u32(at + 8)?);
        if start > end || end > 0x10ffff {
            return Err(format!("the cmap format 12 group {g} has a bad range {start}..{end}"));
        }
        runs.push(Run { start, end, glyph });
    }
    Ok(runs)
}
