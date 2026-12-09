//! Deflate compression (RFC 1951): repeated runs become back-references
//! (LZ77) and everything is written with the fixed Huffman codes. Simple,
//! and it makes rendered pictures several times smaller than storing them.

use super::{DIST_BASE, DIST_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

/// How far back a match may point.
const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
/// Earlier positions tried per match; more compresses a little better, slower.
const MAX_CHAIN: usize = 32;
/// No earlier position. Positions are kept as u32 (half the memory, so the
/// chains stay in cache); a PNG's data is far below 4 GB.
const NONE: u32 = u32::MAX;

/// Compresses `data` into one raw deflate block.
pub fn deflate(data: &[u8]) -> Vec<u8> {
    assert!(data.len() < NONE as usize, "deflate takes less than 4 GB");
    let mut out = BitWriter::default();
    out.write(1, 1); // the last block
    out.write(1, 2); // fixed Huffman codes
    let mut seen = Seen { head: vec![NONE; 1 << HASH_BITS], prev: vec![NONE; WINDOW] };
    let mut i = 0;
    while i < data.len() {
        let (length, distance) = seen.longest_match(data, i);
        if length >= MIN_MATCH {
            out.length(length);
            out.distance(distance);
            for k in i..i + length {
                seen.insert(data, k);
            }
            i += length;
        } else {
            out.symbol(data[i] as u16);
            seen.insert(data, i);
            i += 1;
        }
    }
    out.symbol(256); // end of block
    out.finish()
}

/// Earlier positions, chained by the hash of the 3 bytes starting there.
struct Seen {
    /// The latest position for each hash.
    head: Vec<u32>,
    /// For a position (modulo the window), the position before it with the same hash.
    prev: Vec<u32>,
}

impl Seen {
    fn insert(&mut self, data: &[u8], i: usize) {
        if i + MIN_MATCH <= data.len() {
            let h = hash(&data[i..]);
            self.prev[i % WINDOW] = self.head[h];
            self.head[h] = i as u32;
        }
    }

    /// The longest earlier run matching the bytes at `i`: (length, distance).
    fn longest_match(&self, data: &[u8], i: usize) -> (usize, usize) {
        if i + MIN_MATCH > data.len() {
            return (0, 0);
        }
        let limit = MAX_MATCH.min(data.len() - i);
        let here = &data[i..i + limit];
        let (mut best, mut best_distance) = (0, 0);
        let mut next = self.head[hash(here)];
        for _ in 0..MAX_CHAIN {
            // Only positions inside the window; their `prev` entries are still theirs.
            let candidate = next as usize;
            if next == NONE || i - candidate > WINDOW {
                break;
            }
            // A longer run must also match at `best` (`candidate < i`, so
            // `there` is longer than `here`): most candidates stop at that one byte.
            let there = &data[candidate..];
            if there[best] == here[best] {
                let length = common(there, here);
                if length > best {
                    (best, best_distance) = (length, i - candidate);
                    if length == limit {
                        break;
                    }
                }
            }
            next = self.prev[candidate % WINDOW];
        }
        (best, best_distance)
    }
}

/// How many bytes `there` and `here` share from their starts (at most
/// `here.len()`; `there` is at least as long), eight at a time.
fn common(there: &[u8], here: &[u8]) -> usize {
    let mut n = 0;
    while n + 8 <= here.len() {
        let word = |s: &[u8]| u64::from_le_bytes(s[n..n + 8].try_into().expect("eight bytes"));
        let differ = word(there) ^ word(here);
        if differ != 0 {
            return n + (differ.trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    n + there[n..].iter().zip(&here[n..]).take_while(|(a, b)| a == b).count()
}

fn hash(bytes: &[u8]) -> usize {
    let v = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
    (v.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
}

/// Writes bits from the lowest bit of each byte up, as deflate wants.
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl BitWriter {
    fn write(&mut self, value: u32, bits: u32) {
        self.buffer |= (value as u64) << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.out.push(self.buffer as u8);
            self.buffer >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code, which deflate stores with its first bit first.
    fn code(&mut self, code: u32, bits: u32) {
        self.write(code.reverse_bits() >> (32 - bits), bits);
    }

    /// A literal byte (0-255) or end of block (256) in the fixed code.
    fn symbol(&mut self, symbol: u16) {
        let s = symbol as u32;
        match symbol {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }

    fn length(&mut self, length: usize) {
        // The last code whose shortest length fits (the table is sorted).
        let i = LENGTH_BASE.partition_point(|&base| base as usize <= length) - 1;
        self.symbol(257 + i as u16);
        self.write((length - LENGTH_BASE[i] as usize) as u32, LENGTH_EXTRA[i] as u32);
    }

    fn distance(&mut self, distance: usize) {
        let i = DIST_BASE.partition_point(|&base| base as usize <= distance) - 1;
        self.code(i as u32, 5);
        self.write((distance - DIST_BASE[i] as usize) as u32, DIST_EXTRA[i] as u32);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.buffer as u8);
        }
        self.out
    }
}
