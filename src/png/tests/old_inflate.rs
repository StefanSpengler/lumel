//! Inflate (RFC 1951): undoes deflate, all three kinds of block (stored,
//! fixed codes, own codes), so PNG files from any program can be read.
//! (Test only: the bit-at-a-time inflate as it was before it was made fast,
//! kept frozen as the reference the fast one must match.)

use super::super::{DIST_BASE, DIST_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

/// The order in which code-length code lengths are stored.
const CODE_LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Decompresses a raw deflate stream. Fails on broken data, or if the
/// result would grow past `limit` bytes.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut bits = Bits { data, pos: 0, buffer: 0, count: 0 };
    // Deflate unpacks to at most about 1032 times its size; reserving that
    // (or the limit) up front means the buffer never doubles past what is needed.
    let mut out = Vec::with_capacity(limit.min(data.len().saturating_mul(1032)));
    loop {
        let last = bits.read(1)? == 1;
        match bits.read(2)? {
            0 => stored(&mut bits, &mut out, limit)?,
            1 => {
                let mut lengths = [8u8; 288];
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                let literals = Huffman::new(&lengths)?;
                codes(&mut bits, &mut out, &literals, &Huffman::new(&[5; 30])?, limit)?;
            }
            2 => {
                let (literals, distances) = own_codes(&mut bits)?;
                codes(&mut bits, &mut out, &literals, &distances, limit)?;
            }
            _ => return Err("the compressed data has a block of unknown kind".into()),
        }
        if last {
            return Ok(out);
        }
    }
}

/// Reads bits from the lowest bit of each byte up.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    buffer: u32,
    count: u32,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Result<u32, String> {
        while self.count < n {
            let byte = *self.data.get(self.pos).ok_or("the compressed data ends early")?;
            self.pos += 1;
            self.buffer |= (byte as u32) << self.count;
            self.count += 8;
        }
        let value = self.buffer & ((1u32 << n) - 1);
        self.buffer >>= n;
        self.count -= n;
        Ok(value)
    }
}

fn too_big(limit: usize) -> String {
    format!("the compressed data unpacks to more than the expected {limit} bytes")
}

fn stored(bits: &mut Bits, out: &mut Vec<u8>, limit: usize) -> Result<(), String> {
    (bits.buffer, bits.count) = (0, 0); // skip to the next whole byte
    let (length, check) = (bits.read(16)? as usize, bits.read(16)? as usize);
    if length != !check & 0xffff {
        return Err("a stored block has a broken length".into());
    }
    let bytes = bits.data.get(bits.pos..bits.pos + length).ok_or("the compressed data ends early")?;
    if out.len() + length > limit {
        return Err(too_big(limit));
    }
    out.extend_from_slice(bytes);
    bits.pos += length;
    Ok(())
}

/// A canonical Huffman code: how many codes have each length, and the
/// symbols in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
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
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate().filter(|(_, &l)| l != 0) {
            symbols[offsets[length as usize] as usize] = symbol as u16;
            offsets[length as usize] += 1;
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for &count in &self.counts[1..] {
            code |= bits.read(1)? as i32;
            let count = count as i32;
            if code - count < first {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("the compressed data has a code that means nothing".into())
    }
}

/// Literals, lengths and distances until the end-of-block symbol.
fn codes(
    bits: &mut Bits,
    out: &mut Vec<u8>,
    literals: &Huffman,
    distances: &Huffman,
    limit: usize,
) -> Result<(), String> {
    loop {
        let symbol = literals.decode(bits)? as usize;
        if symbol < 256 {
            if out.len() == limit {
                return Err(too_big(limit));
            }
            out.push(symbol as u8);
            continue;
        }
        if symbol == 256 {
            return Ok(());
        }
        let i = symbol - 257;
        let (Some(&base), Some(&extra)) = (LENGTH_BASE.get(i), LENGTH_EXTRA.get(i)) else {
            return Err("the compressed data has a length code out of range".into());
        };
        let length = base as usize + bits.read(extra as u32)? as usize;
        let d = distances.decode(bits)? as usize;
        let (Some(&base), Some(&extra)) = (DIST_BASE.get(d), DIST_EXTRA.get(d)) else {
            return Err("the compressed data has a distance code out of range".into());
        };
        let distance = base as usize + bits.read(extra as u32)? as usize;
        if distance > out.len() {
            return Err("the compressed data points back before its start".into());
        }
        if out.len() + length > limit {
            return Err(too_big(limit));
        }
        let start = out.len() - distance;
        for k in 0..length {
            out.push(out[start + k]);
        }
    }
}

/// A block's own codes, described at its start.
fn own_codes(bits: &mut Bits) -> Result<(Huffman, Huffman), String> {
    let (literal_count, distance_count) = (bits.read(5)? as usize + 257, bits.read(5)? as usize + 1);
    let code_count = bits.read(4)? as usize + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err("the compressed data has too many codes".into());
    }
    let mut code_lengths = [0u8; 19];
    for &i in &CODE_LENGTH_ORDER[..code_count] {
        code_lengths[i] = bits.read(3)? as u8;
    }
    let length_code = Huffman::new(&code_lengths)?;
    let total = literal_count + distance_count;
    let mut lengths: Vec<u8> = Vec::with_capacity(total);
    while lengths.len() < total {
        let (value, repeat) = match length_code.decode(bits)? {
            symbol @ 0..=15 => (symbol as u8, 1),
            16 => (*lengths.last().ok_or("the compressed data repeats a length before any")?, 3 + bits.read(2)?),
            17 => (0, 3 + bits.read(3)?),
            _ => (0, 11 + bits.read(7)?),
        };
        if lengths.len() + repeat as usize > total {
            return Err("the compressed data describes too many code lengths".into());
        }
        lengths.extend(std::iter::repeat(value).take(repeat as usize));
    }
    if lengths[256] == 0 {
        return Err("the compressed data has no end-of-block code".into());
    }
    Ok((Huffman::new(&lengths[..literal_count])?, Huffman::new(&lengths[literal_count..])?))
}
