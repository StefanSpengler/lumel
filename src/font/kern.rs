//! Kerning: how much closer (or further) two glyphs sit than their advances
//! say. From GPOS pair adjustment (lookup type 2, formats 1 and 2, also
//! inside extension lookups) under any `kern` feature, which is where modern
//! fonts keep it; else from the old `kern` table (format 0). Only the first
//! glyph's horizontal advance change is used. Lookups add up; inside one
//! lookup the first subtable that covers the pair decides.

use super::read::Table;

#[derive(Clone, Debug, Default)]
pub struct Kerning {
    /// `kern` format 0: (left << 16 | right, value), sorted.
    pairs: Vec<(u32, i16)>,
    /// GPOS: each kern lookup's pair subtables, in lookup order.
    lookups: Vec<Vec<PairTable>>,
}

#[derive(Clone, Debug)]
enum PairTable {
    /// Format 1: per covered first glyph, (second glyph, value) sorted by second glyph.
    Glyphs { coverage: Ranges, sets: Vec<Vec<(u16, i16)>> },
    /// Format 2: a value per (class of first, class of second).
    Classes { coverage: Ranges, first: Ranges, second: Ranges, columns: usize, values: Vec<i16> },
}

/// Sorted glyph ranges (start, end, value): a coverage index or a class.
#[derive(Clone, Debug, Default)]
struct Ranges(Vec<(u16, u16, u16)>);

impl Ranges {
    /// For coverage: the index of `g`; for a class table: its class.
    fn find(&self, g: u16) -> Option<usize> {
        let i = self.0.partition_point(|r| r.1 < g);
        let &(start, _, value) = self.0.get(i).filter(|r| r.0 <= g)?;
        Some(value as usize + (g - start) as usize)
    }

    fn class(&self, g: u16) -> usize {
        let i = self.0.partition_point(|r| r.1 < g);
        self.0.get(i).filter(|r| r.0 <= g).map_or(0, |r| r.2 as usize)
    }
}

impl Kerning {
    /// The adjustment in font units between `left` and `right`.
    pub fn get(&self, left: u16, right: u16) -> i16 {
        if !self.lookups.is_empty() {
            let mut sum = 0i32;
            for lookup in &self.lookups {
                for table in lookup {
                    if let Some(v) = table.get(left, right) {
                        sum += v as i32;
                        break;
                    }
                }
            }
            return sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
        let key = (left as u32) << 16 | right as u32;
        self.pairs.binary_search_by_key(&key, |p| p.0).map_or(0, |i| self.pairs[i].1)
    }

    /// Reads the font's kerning: GPOS if it has kern lookups, else `kern`.
    pub fn parse(gpos: Option<Table>, kern: Option<Table>) -> Result<Kerning, String> {
        let lookups = match gpos {
            Some(t) => parse_gpos(t)?,
            None => Vec::new(),
        };
        let pairs = match kern {
            Some(t) if lookups.is_empty() => parse_kern(t)?,
            _ => Vec::new(),
        };
        Ok(Kerning { pairs, lookups })
    }
}

impl PairTable {
    /// The value when this subtable covers the pair; None lets the next subtable try.
    fn get(&self, left: u16, right: u16) -> Option<i16> {
        match self {
            PairTable::Glyphs { coverage, sets } => {
                let set = sets.get(coverage.find(left)?)?;
                set.binary_search_by_key(&right, |p| p.0).ok().map(|i| set[i].1)
            }
            PairTable::Classes { coverage, first, second, columns, values } => {
                coverage.find(left)?;
                let (a, b) = (first.class(left), second.class(right));
                // A class past the table's counts is a font mistake: no adjustment.
                Some(if b < *columns { values.get(a * columns + b).copied().unwrap_or(0) } else { 0 })
            }
        }
    }
}

fn parse_kern(t: Table) -> Result<Vec<(u32, i16)>, String> {
    if t.u16(0)? != 0 {
        return Ok(Vec::new()); // Apple's kern layout (version 1) is not read
    }
    let mut pairs: Vec<(u32, i16)> = Vec::new();
    let mut at = 4;
    for _ in 0..t.u16(2)? {
        let coverage = t.u16(at + 4)?;
        let count = t.u16(at + 6)? as usize;
        // The length field can't hold big subtables, so the pair count decides where it ends.
        let size = 14 + count * 6;
        let (format, horizontal, minimum, cross) = (coverage >> 8, coverage & 1, coverage & 2, coverage & 4);
        if format == 0 && horizontal != 0 && minimum == 0 && cross == 0 {
            t.slice(at, size)?;
            for p in 0..count {
                let r = at + 14 + p * 6;
                let key = (t.u16(r)? as u32) << 16 | t.u16(r + 2)? as u32;
                pairs.push((key, t.i16(r + 4)?));
            }
        }
        at += if format == 0 { size } else { t.u16(at + 2)? as usize };
    }
    pairs.sort_by_key(|p| p.0);
    // The same pair in two subtables adds up.
    pairs.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 = a.1.saturating_add(b.1);
        }
        same
    });
    Ok(pairs)
}

fn parse_gpos(t: Table) -> Result<Vec<Vec<PairTable>>, String> {
    let t = Table::new("GPOS", t.bytes);
    if t.u16(0)? != 1 {
        return Err(format!("the GPOS table has version {}, only 1 is known", t.u16(0)?));
    }
    let features = t.from(t.u16(6)? as usize)?;
    let lookup_list = t.from(t.u16(8)? as usize)?;
    let mut indices = Vec::new();
    for f in 0..features.u16(0)? as usize {
        let rec = 2 + f * 6;
        if features.slice(rec, 4)? != b"kern" {
            continue;
        }
        let feature = features.from(features.u16(rec + 4)? as usize)?;
        for i in 0..feature.u16(2)? as usize {
            indices.push(feature.u16(4 + i * 2)?);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    let mut lookups = Vec::new();
    let mut budget = MAX_VALUES;
    for index in indices {
        if index >= lookup_list.u16(0)? {
            return Err(format!("the GPOS kern feature names lookup {index}, which doesn't exist"));
        }
        let lookup = lookup_list.from(lookup_list.u16(2 + index as usize * 2)? as usize)?;
        let kind = lookup.u16(0)?;
        let mut tables = Vec::new();
        for s in 0..lookup.u16(4)? as usize {
            let mut sub = lookup.from(lookup.u16(6 + s * 2)? as usize)?;
            let mut sub_kind = kind;
            if kind == 9 {
                // Extension: the real subtable sits behind a 32-bit offset.
                sub_kind = sub.u16(2)?;
                sub = sub.from(sub.u32(4)? as usize)?;
            }
            if sub_kind == 2 {
                tables.push(pair_table(sub, &mut budget).map_err(|e| format!("GPOS lookup {index}: {e}"))?);
            }
        }
        if !tables.is_empty() {
            lookups.push(tables);
        }
    }
    Ok(lookups)
}

/// Bytes of a value record with these format bits.
fn record_size(format: u16) -> usize {
    (format & 0xff).count_ones() as usize * 2
}

/// Where the X advance sits in a value record, if it has one.
fn x_advance_at(format: u16) -> Option<usize> {
    (format & 4 != 0).then(|| (format & 3).count_ones() as usize * 2)
}

/// Most kerning values a font may store (all subtables together): a small
/// file can point many offsets at one big table, so the count is capped
/// before memory is asked for.
pub const MAX_VALUES: usize = 4_000_000;

/// Takes `n` values from what is left of [`MAX_VALUES`].
fn spend(budget: &mut usize, n: usize) -> Result<(), String> {
    *budget = budget.checked_sub(n).ok_or(format!("its kerning has more than {MAX_VALUES} values"))?;
    Ok(())
}

fn pair_table(t: Table, budget: &mut usize) -> Result<PairTable, String> {
    let format = t.u16(0)?;
    let coverage = coverage(t.from(t.u16(2)? as usize)?)?;
    let (f1, f2) = (t.u16(4)?, t.u16(6)?);
    let pair = 2 + record_size(f1) + record_size(f2);
    let value = |at: usize| -> Result<i16, String> {
        match x_advance_at(f1) {
            Some(o) => t.i16(at + o),
            None => Ok(0),
        }
    };
    match format {
        1 => {
            let mut sets = Vec::new();
            for s in 0..t.u16(8)? as usize {
                let set = t.from(t.u16(10 + s * 2)? as usize)?;
                let count = set.u16(0)? as usize;
                set.slice(2, count * pair)?;
                spend(budget, count)?;
                let mut pairs = Vec::with_capacity(count);
                for p in 0..count {
                    let r = 2 + p * pair;
                    let v = match x_advance_at(f1) {
                        Some(o) => set.i16(r + 2 + o)?,
                        None => 0,
                    };
                    pairs.push((set.u16(r)?, v));
                }
                pairs.sort_by_key(|p| p.0);
                sets.push(pairs);
            }
            Ok(PairTable::Glyphs { coverage, sets })
        }
        2 => {
            let first = class_def(t.from(t.u16(8)? as usize)?)?;
            let second = class_def(t.from(t.u16(10)? as usize)?)?;
            let (rows, columns) = (t.u16(12)? as usize, t.u16(14)? as usize);
            let size = pair - 2;
            if x_advance_at(f1).is_none() {
                // No advance changes at all: nothing to keep (every pair reads 0).
                return Ok(PairTable::Classes { coverage, first, second, columns, values: Vec::new() });
            }
            t.slice(16, rows * columns * size)?;
            spend(budget, rows * columns)?;
            let mut values = Vec::with_capacity(rows * columns);
            for i in 0..rows * columns {
                values.push(value(16 + i * size)?);
            }
            Ok(PairTable::Classes { coverage, first, second, columns, values })
        }
        other => Err(format!("pair adjustment format {other} is not known")),
    }
}

fn coverage(t: Table) -> Result<Ranges, String> {
    let count = t.u16(2)? as usize;
    let mut out = Vec::with_capacity(count);
    match t.u16(0)? {
        1 => {
            for i in 0..count {
                let g = t.u16(4 + i * 2)?;
                out.push((g, g, i as u16));
            }
        }
        2 => {
            for i in 0..count {
                let r = 4 + i * 6;
                out.push((t.u16(r)?, t.u16(r + 2)?, t.u16(r + 4)?));
            }
        }
        other => return Err(format!("coverage format {other} is not known")),
    }
    sorted(out, "coverage")
}

fn class_def(t: Table) -> Result<Ranges, String> {
    let mut out = Vec::new();
    match t.u16(0)? {
        1 => {
            let start = t.u16(2)?;
            for i in 0..t.u16(4)? {
                let g = start.checked_add(i).ok_or("a class table runs past glyph 65535")?;
                out.push((g, g, t.u16(6 + i as usize * 2)?));
            }
        }
        2 => {
            for i in 0..t.u16(2)? as usize {
                let r = 4 + i * 6;
                out.push((t.u16(r)?, t.u16(r + 2)?, t.u16(r + 4)?));
            }
        }
        other => return Err(format!("class table format {other} is not known")),
    }
    sorted(out, "class")
}

/// Ranges sorted by glyph, refusing backwards or overlapping ones.
fn sorted(mut ranges: Vec<(u16, u16, u16)>, what: &str) -> Result<Ranges, String> {
    ranges.sort_by_key(|r| r.0);
    if ranges.iter().any(|r| r.0 > r.1) || ranges.windows(2).any(|w| w[0].1 >= w[1].0) {
        return Err(format!("a {what} table has ranges that run backwards or overlap"));
    }
    Ok(Ranges(ranges))
}
