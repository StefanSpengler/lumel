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
const NONE: usize = usize::MAX;

/// Compresses `data` into one raw deflate block.
pub fn deflate(data: &[u8]) -> Vec<u8> {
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
    head: Vec<usize>,
    /// For a position (modulo the window), the position before it with the same hash.
    prev: Vec<usize>,
}

impl Seen {
    fn insert(&mut self, data: &[u8], i: usize) {
        if i + MIN_MATCH <= data.len() {
            let h = hash(&data[i..]);
            self.prev[i % WINDOW] = self.head[h];
            self.head[h] = i;
        }
    }

    /// The longest earlier run matching the bytes at `i`: (length, distance).
    fn longest_match(&self, data: &[u8], i: usize) -> (usize, usize) {
        if i + MIN_MATCH > data.len() {
            return (0, 0);
        }
        let limit = MAX_MATCH.min(data.len() - i);
        let (mut best, mut best_distance) = (0, 0);
        let mut candidate = self.head[hash(&data[i..])];
        for _ in 0..MAX_CHAIN {
            // Only positions inside the window; their `prev` entries are still theirs.
            if candidate == NONE || i - candidate > WINDOW {
                break;
            }
            let length = data[candidate..].iter().zip(&data[i..i + limit]).take_while(|(a, b)| a == b).count();
            if length > best {
                (best, best_distance) = (length, i - candidate);
                if length == limit {
                    break;
                }
            }
            candidate = self.prev[candidate % WINDOW];
        }
        (best, best_distance)
    }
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
        let i = LENGTH_BASE.iter().rposition(|&base| base as usize <= length).expect("length of at least 3");
        self.symbol(257 + i as u16);
        self.write((length - LENGTH_BASE[i] as usize) as u32, LENGTH_EXTRA[i] as u32);
    }

    fn distance(&mut self, distance: usize) {
        let i = DIST_BASE.iter().rposition(|&base| base as usize <= distance).expect("distance of at least 1");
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
