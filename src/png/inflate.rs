//! Inflate (RFC 1951): undoes deflate, all three kinds of block (stored,
//! fixed codes, own codes), so PNG files from any program can be read.
//!
//! How it is fast (the libdeflate way, written here from the RFC):
//! - Bits come from a 64-bit buffer filled 8 bytes at a time, so one fill
//!   covers a whole length + distance pair (at most 48 bits).
//! - Codes are read through tables, not bit by bit: one look-up of the
//!   next 11 bits (8 for distances) gives the symbol and its length; longer
//!   codes take a second look-up in a small table of their own. A literal
//!   entry whose code is short enough also carries the literal after it,
//!   so most look-ups write two bytes.
//! - Back-references copy 8 bytes at a time (a repeating pattern when the
//!   distance is under 8), into an output sized once from the expected size.
//!
//! Damaged data gives the same results as the plain bit-at-a-time reader
//! this replaced (`tests/old_inflate.rs` keeps it; the tests compare them on
//! thousands of damaged streams): bits read past the end are zeros that are
//! never allowed to count.

use super::{DIST_BASE, DIST_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

/// The order in which code-length code lengths are stored.
const CODE_LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Bits of the first look-up for literals and lengths, and for distances.
const LITERAL_BITS: u32 = 11;
const DISTANCE_BITS: u32 = 8;

// A table entry is a u32: bits 0-4 how many bits the entry uses up, bits
// 5-7 its kind, bits 8-15 a small number (extra bits, a pair's first code's
// length, or a second table's bits), bits 16-31 a value (literal bytes, a
// base, or a second table's start).
const KIND: u32 = 7 << 5;
const LITERAL: u32 = 0;
const PAIR: u32 = 1 << 5;
const BASE: u32 = 2 << 5;
const END: u32 = 3 << 5;
const SUB: u32 = 4 << 5;
const NOTHING: u32 = 5 << 5;
const LENGTH_OUT_OF_RANGE: u32 = 6 << 5;

const ENDS_EARLY: &str = "the compressed data ends early";

/// Decompresses a raw deflate stream. Fails on broken data, or if the
/// result would grow past `limit` bytes.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut bits = Bits { data, pos: 0, buffer: 0, count: 0 };
    // Deflate unpacks to at most 1032 times its size; sizing the output to
    // that (or the limit) means it is made once and never grows.
    let size = limit.min(data.len().saturating_mul(1032).saturating_add(258));
    let mut out = Out { bytes: vec![0; size], pos: 0, limit };
    let (mut literals, mut distances) = (Vec::new(), Vec::new());
    loop {
        let last = bits.read(1)? == 1;
        match bits.read(2)? {
            0 => stored(&mut bits, &mut out)?,
            1 => {
                let mut lengths = [8u8; 288];
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                build_literals(&lengths, &mut literals)?;
                build(&[5; 30], DISTANCE_BITS, &mut distances, distance_entry)?;
                codes(&mut bits, &mut out, &literals, &distances)?;
            }
            2 => {
                own_codes(&mut bits, &mut literals, &mut distances)?;
                codes(&mut bits, &mut out, &literals, &distances)?;
            }
            _ => return Err("the compressed data has a block of unknown kind".into()),
        }
        if last {
            out.bytes.truncate(out.pos);
            return Ok(out.bytes);
        }
    }
}

/// Reads bits from the lowest bit of each byte up, through a 64-bit buffer.
/// Past the end of `data` it reads zeros; [`Bits::overrun`] says whether
/// any of them were used.
struct Bits<'a> {
    data: &'a [u8],
    /// The next byte to put in the buffer (can pass the end by the zeros put in).
    pos: usize,
    /// The next `count` bits, lowest first; bits above them are 0 or the bits after them.
    buffer: u64,
    count: u32,
}

impl Bits<'_> {
    /// Fills the buffer to at least 56 bits.
    #[inline(always)]
    fn refill(&mut self) {
        if let Some(word) = self.data.get(self.pos..self.pos + 8) {
            let word = u64::from_le_bytes(word.try_into().unwrap());
            self.buffer |= word << self.count;
            self.pos += (63 - self.count as usize) >> 3;
            self.count |= 56;
        } else {
            self.refill_slowly();
        }
    }

    #[cold]
    fn refill_slowly(&mut self) {
        while self.count <= 56 {
            let byte = self.data.get(self.pos).copied().unwrap_or(0);
            self.buffer |= (byte as u64) << self.count;
            self.pos += 1;
            self.count += 8;
        }
    }

    /// Whether more bits were used than `data` has.
    #[inline(always)]
    fn overrun(&self) -> bool {
        self.pos > self.data.len() && (self.pos - self.data.len()) * 8 > self.count as usize
    }

    #[inline(always)]
    fn consume(&mut self, n: u32) {
        self.buffer >>= n;
        self.count -= n;
    }

    /// The next `n` bits (at most 32), for headers.
    fn read(&mut self, n: u32) -> Result<u32, String> {
        if self.count < n {
            self.refill();
        }
        let value = (self.buffer & ((1u64 << n) - 1)) as u32;
        self.consume(n);
        if self.overrun() {
            return Err(ENDS_EARLY.into());
        }
        Ok(value)
    }
}

/// The output so far: `bytes[..pos]`, never more than `limit`.
struct Out {
    bytes: Vec<u8>,
    pos: usize,
    limit: usize,
}

impl Out {
    /// Makes room for `n` more bytes, or says the data is too big.
    #[cold]
    fn grow(&mut self, n: usize) -> Result<(), String> {
        if self.pos + n > self.limit {
            return Err(too_big(self.limit));
        }
        let size = (self.bytes.len() * 2).max(self.pos + n).min(self.limit);
        self.bytes.resize(size, 0);
        Ok(())
    }
}

fn too_big(limit: usize) -> String {
    format!("the compressed data unpacks to more than the expected {limit} bytes")
}

fn stored(bits: &mut Bits, out: &mut Out) -> Result<(), String> {
    // Skip to the next whole byte, and hand back the whole bytes still buffered.
    bits.consume(bits.count & 7);
    let at = bits.pos - (bits.count / 8) as usize;
    (bits.buffer, bits.count) = (0, 0);
    let head = bits.data.get(at..at + 4).ok_or(ENDS_EARLY)?;
    let (length, check) = (u16::from_le_bytes([head[0], head[1]]), u16::from_le_bytes([head[2], head[3]]));
    if length != !check {
        return Err("a stored block has a broken length".into());
    }
    let length = length as usize;
    let bytes = bits.data.get(at + 4..at + 4 + length).ok_or(ENDS_EARLY)?;
    if out.pos + length > out.bytes.len() {
        out.grow(length)?;
    }
    out.bytes[out.pos..out.pos + length].copy_from_slice(bytes);
    out.pos += length;
    bits.pos = at + 4 + length;
    Ok(())
}

/// Builds the look-up table of a canonical Huffman code from its code
/// lengths: `first` bits looked up at once, longer codes in second tables.
/// `entry(symbol)` gives a symbol's entry without its length. Codes that
/// are left unused (an incomplete code) look up as `NOTHING`.
fn build(lengths: &[u8], first: u32, table: &mut Vec<u32>, entry: impl Fn(usize) -> u32) -> Result<(), String> {
    let mut counts = [0u16; 16];
    for &length in lengths {
        counts[length as usize] += 1;
    }
    counts[0] = 0;
    let mut left = 1i32;
    for &count in &counts[1..] {
        left = left * 2 - count as i32;
        if left < 0 {
            return Err("the compressed data has impossible code lengths".into());
        }
    }
    let longest = (1..16).rev().find(|&l| counts[l] > 0).unwrap_or(0) as u32;
    let mut next = [0u32; 16];
    let mut code = 0u32;
    for length in 1..16 {
        code = (code + counts[length - 1] as u32) << 1;
        next[length] = code;
    }
    table.clear();
    table.resize(1 << first, NOTHING);
    let second = longest.saturating_sub(first);
    for (symbol, &length) in lengths.iter().enumerate().filter(|(_, &l)| l != 0) {
        let length = length as u32;
        let code = next[length as usize];
        next[length as usize] += 1;
        // Deflate sends codes first bit first; the table is indexed by the bits as they arrive.
        let reversed = (code.reverse_bits() >> (32 - length)) as usize;
        let value = entry(symbol) | length;
        if length <= first {
            for i in (reversed..1 << first).step_by(1 << length) {
                table[i] = value;
            }
        } else {
            let prefix = reversed & ((1 << first) - 1);
            let start = if table[prefix] & KIND == SUB {
                (table[prefix] >> 16) as usize
            } else {
                let start = table.len();
                table.resize(start + (1 << second), NOTHING);
                table[prefix] = SUB | second << 8 | (start as u32) << 16;
                start
            };
            for i in (reversed >> first..1 << second).step_by(1 << (length - first)) {
                table[start + i] = value;
            }
        }
    }
    Ok(())
}

/// The literal/length table, with two literals in one entry where both codes fit.
fn build_literals(lengths: &[u8], table: &mut Vec<u32>) -> Result<(), String> {
    build(lengths, LITERAL_BITS, table, |symbol| match symbol {
        0..=255 => LITERAL | (symbol as u32) << 16,
        256 => END,
        257..=285 => BASE | (LENGTH_EXTRA[symbol - 257] as u32) << 8 | (LENGTH_BASE[symbol - 257] as u32) << 16,
        _ => LENGTH_OUT_OF_RANGE,
    })?;
    let single: Vec<u32> = table[..1 << LITERAL_BITS].to_vec();
    for (i, &first) in single.iter().enumerate() {
        let length = first & 31;
        if first & KIND != LITERAL {
            continue;
        }
        // The bits after the first code index the table with zeros above
        // them: right whenever the second code fits in those bits.
        let then = single[i >> length];
        let both = length + (then & 31);
        if then & KIND == LITERAL && both <= LITERAL_BITS {
            table[i] = PAIR | both | length << 8 | (first >> 16) << 16 | (then >> 16) << 24;
        }
    }
    Ok(())
}

fn distance_entry(symbol: usize) -> u32 {
    match symbol {
        0..=29 => BASE | (DIST_EXTRA[symbol] as u32) << 8 | (DIST_BASE[symbol] as u32) << 16,
        _ => NOTHING, // only fixed codes have 30 and 31, and they mean nothing
    }
}

/// The entry for the next code in the buffer (its bits not used up yet).
#[inline(always)]
fn look_up(table: &[u32], first: u32, buffer: u64) -> u32 {
    let entry = table[(buffer & ((1 << first) - 1)) as usize];
    if entry & KIND != SUB {
        return entry;
    }
    let second = (buffer >> first) & ((1 << ((entry >> 8) & 0xff)) - 1);
    table[(entry >> 16) as usize + second as usize]
}

/// Literals, lengths and distances until the end-of-block symbol.
fn codes(bits: &mut Bits, out: &mut Out, literals: &[u32], distances: &[u32]) -> Result<(), String> {
    loop {
        bits.refill();
        let entry = look_up(literals, LITERAL_BITS, bits.buffer);
        let used = entry & 31;
        match entry & KIND {
            LITERAL => {
                bits.consume(used);
                if bits.overrun() {
                    return Err(ENDS_EARLY.into());
                }
                if out.pos == out.bytes.len() {
                    out.grow(1)?;
                }
                out.bytes[out.pos] = (entry >> 16) as u8;
                out.pos += 1;
            }
            PAIR => {
                if bits.pos > bits.data.len() || out.pos + 2 > out.bytes.len() {
                    // Near either end: one literal at a time, so running out of
                    // bits and of room are found in the same order as one by one.
                    let first = (entry >> 8) & 0xff;
                    for (bits_used, byte) in [(first, entry >> 16), (used - first, entry >> 24)] {
                        bits.consume(bits_used);
                        if bits.overrun() {
                            return Err(ENDS_EARLY.into());
                        }
                        if out.pos == out.bytes.len() {
                            out.grow(1)?;
                        }
                        out.bytes[out.pos] = byte as u8;
                        out.pos += 1;
                    }
                    continue;
                }
                bits.consume(used);
                out.bytes[out.pos] = (entry >> 16) as u8;
                out.bytes[out.pos + 1] = (entry >> 24) as u8;
                out.pos += 2;
            }
            BASE => {
                let extra = (entry >> 8) & 0xff;
                let length = (entry >> 16) as usize + ((bits.buffer >> used) & ((1 << extra) - 1)) as usize;
                bits.consume(used + extra);
                let entry = look_up(distances, DISTANCE_BITS, bits.buffer);
                let used = entry & 31;
                if entry & KIND != BASE {
                    return Err(nothing_or_end(bits));
                }
                let extra = (entry >> 8) & 0xff;
                let distance = (entry >> 16) as usize + ((bits.buffer >> used) & ((1 << extra) - 1)) as usize;
                bits.consume(used + extra);
                if bits.overrun() {
                    return Err(ENDS_EARLY.into());
                }
                if distance > out.pos {
                    return Err("the compressed data points back before its start".into());
                }
                copy_match(out, distance, length)?;
            }
            END => {
                bits.consume(used);
                if bits.overrun() {
                    return Err(ENDS_EARLY.into());
                }
                return Ok(());
            }
            LENGTH_OUT_OF_RANGE => {
                bits.consume(used);
                if bits.overrun() {
                    return Err(ENDS_EARLY.into());
                }
                return Err("the compressed data has a length code out of range".into());
            }
            _ => return Err(nothing_or_end(bits)),
        }
    }
}

/// The error for a code that is in no table. A bit-at-a-time reader gives
/// up on it after 15 bits, so with fewer left it runs out of data first.
#[cold]
fn nothing_or_end(bits: &Bits) -> String {
    let left = (bits.data.len() * 8 + bits.count as usize).saturating_sub(bits.pos * 8);
    match left < 15 {
        true => ENDS_EARLY.into(),
        false => "the compressed data has a code that means nothing".into(),
    }
}

/// Copies `length` bytes from `distance` back.
#[inline(always)]
fn copy_match(out: &mut Out, distance: usize, length: usize) -> Result<(), String> {
    let (pos, bytes) = (out.pos, &mut out.bytes);
    let end = pos + length;
    if end + 8 > bytes.len() {
        if end > bytes.len() {
            out.grow(length)?;
        }
        let bytes = &mut out.bytes;
        for i in pos..end {
            bytes[i] = bytes[i - distance];
        }
        out.pos = end;
        return Ok(());
    }
    // Every chunk ends at most 7 bytes past `end`, which the check above leaves room for.
    let from = pos - distance;
    if distance >= 8 {
        let (mut s, mut d) = (from, pos);
        while d < end {
            let word: [u8; 8] = bytes[s..s + 8].try_into().unwrap();
            bytes[d..d + 8].copy_from_slice(&word);
            s += 8;
            d += 8;
        }
    } else if distance == 1 {
        let byte = bytes[from];
        bytes[pos..end].fill(byte);
    } else {
        // The pattern repeats every `distance` bytes: write it 8 at a time,
        // stepping by a whole number of repeats.
        let pattern: [u8; 8] = std::array::from_fn(|k| bytes[from + k % distance]);
        let step = 8 / distance * distance;
        let mut d = pos;
        while d < end {
            bytes[d..d + 8].copy_from_slice(&pattern);
            d += step;
        }
    }
    out.pos = end;
    Ok(())
}

/// A block's own codes, described at its start.
fn own_codes(bits: &mut Bits, literals: &mut Vec<u32>, distances: &mut Vec<u32>) -> Result<(), String> {
    let (literal_count, distance_count) = (bits.read(5)? as usize + 257, bits.read(5)? as usize + 1);
    let code_count = bits.read(4)? as usize + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err("the compressed data has too many codes".into());
    }
    let mut code_lengths = [0u8; 19];
    for &i in &CODE_LENGTH_ORDER[..code_count] {
        code_lengths[i] = bits.read(3)? as u8;
    }
    let mut length_code = Vec::new();
    build(&code_lengths, 7, &mut length_code, |symbol| (symbol as u32) << 16)?;
    let total = literal_count + distance_count;
    let mut lengths = [0u8; 286 + 30];
    let mut n = 0;
    while n < total {
        bits.refill();
        let entry = length_code[(bits.buffer & 127) as usize];
        if entry == NOTHING {
            return Err(nothing_or_end(bits));
        }
        bits.consume(entry & 31);
        if bits.overrun() {
            return Err(ENDS_EARLY.into());
        }
        let (value, repeat) = match entry >> 16 {
            symbol @ 0..=15 => (symbol as u8, 1),
            16 => {
                let last = *lengths[..n].last().ok_or("the compressed data repeats a length before any")?;
                (last, 3 + bits.read(2)?)
            }
            17 => (0, 3 + bits.read(3)?),
            _ => (0, 11 + bits.read(7)?),
        };
        let repeat = repeat as usize;
        if n + repeat > total {
            return Err("the compressed data describes too many code lengths".into());
        }
        lengths[n..n + repeat].fill(value);
        n += repeat;
    }
    if lengths[256] == 0 {
        return Err("the compressed data has no end-of-block code".into());
    }
    build_literals(&lengths[..literal_count], literals)?;
    build(&lengths[literal_count..total], DISTANCE_BITS, distances, distance_entry)
}
