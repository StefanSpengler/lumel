//! Huffman tables (ITU T.81 Annex C, the canonical codes of a DHT segment)
//! and the bit reader of entropy-coded data (F.2.2.5: a 0xFF data byte is
//! followed by a stuffed 0x00; any other byte after 0xFF is a marker, where
//! the data ends and only zero bits follow).

/// One Huffman table: per code length 1 to 16, the largest code of that
/// length (or -1) and where its symbols start (F.2.2.3's MAXCODE, VALPTR).
#[derive(Clone, Debug, Default)]
pub struct Table {
    max_code: [i32; 17],
    first_code: [i32; 17],
    first_symbol: [usize; 17],
    symbols: Vec<u8>,
}

impl Table {
    /// A table from a DHT's 16 counts and its symbols; refuses a set of counts
    /// that has more codes of some length than there is room for.
    pub fn new(counts: &[u8; 16], symbols: &[u8]) -> Result<Table, String> {
        let mut t = Table { max_code: [-1; 17], symbols: symbols.to_vec(), ..Table::default() };
        let (mut code, mut k) = (0i32, 0usize);
        for len in 1..=16 {
            let n = counts[len - 1] as usize;
            t.first_symbol[len] = k;
            t.first_code[len] = code;
            if n > 0 {
                code += n as i32;
                if code > 1 << len {
                    return Err(format!("a Huffman table has too many codes of length {len}"));
                }
                t.max_code[len] = code - 1;
            }
            k += n;
            code <<= 1;
        }
        Ok(t)
    }
}

/// Reads bits from entropy-coded data, starting at `pos`.
pub struct Bits<'a> {
    data: &'a [u8],
    pub pos: usize,
    acc: u32,
    count: u32,
    /// A marker was reached: only zero bits are left.
    pub at_marker: bool,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Bits<'a> {
        Bits { data, pos, acc: 0, count: 0, at_marker: false }
    }

    fn fill(&mut self) {
        while self.count <= 24 {
            let mut byte = 0;
            if !self.at_marker && self.pos < self.data.len() {
                byte = self.data[self.pos];
                if byte == 0xFF {
                    match self.data.get(self.pos + 1) {
                        Some(0) => self.pos += 2,
                        _ => {
                            self.at_marker = true;
                            byte = 0;
                        }
                    }
                } else {
                    self.pos += 1;
                }
            }
            self.acc |= (byte as u32) << (24 - self.count);
            self.count += 8;
        }
    }

    /// The next `n` bits (0 to 16) as a number.
    pub fn take(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        self.fill();
        let value = self.acc >> (32 - n);
        self.acc <<= n;
        self.count -= n;
        value
    }

    /// One symbol of `table` (F.2.2.3, DECODE).
    pub fn symbol(&mut self, table: &Table) -> Result<u8, String> {
        let mut code = 0i32;
        for len in 1..=16 {
            code = (code << 1) | self.take(1) as i32;
            if code <= table.max_code[len] {
                let at = table.first_symbol[len] + (code - table.first_code[len]) as usize;
                return table.symbols.get(at).copied().ok_or_else(|| "a Huffman code points past its table".into());
            }
        }
        Err(format!("a Huffman code that no table has, near byte {}", self.pos))
    }

    /// `n` bits as a signed value (F.2.2.1, EXTEND).
    pub fn signed(&mut self, n: u32) -> i32 {
        let v = self.take(n) as i32;
        if n > 0 && v < 1 << (n - 1) {
            v - (1 << n) + 1
        } else {
            v
        }
    }

    /// At a restart interval's end: drops the bits left and steps over the
    /// RSTn marker `n` (E.1.4), which must be next.
    pub fn restart(&mut self, n: u8) -> Result<(), String> {
        (self.acc, self.count, self.at_marker) = (0, 0, false);
        match self.data.get(self.pos..self.pos + 2) {
            Some([0xFF, m]) if *m == 0xD0 + n => {
                self.pos += 2;
                Ok(())
            }
            _ => Err(format!("restart marker {n} is missing at byte {}", self.pos)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_codes_decode_and_stuffed_bytes_read_as_ff() {
        // Lengths: one code of 1 bit (symbol 7), two of 2 bits (8, 9): codes 0, 10, 11.
        let mut counts = [0u8; 16];
        (counts[0], counts[1]) = (1, 2);
        let table = Table::new(&counts, &[7, 8, 9]).unwrap();
        // Bits 0 10 11 then 0xFF stuffed: 0101_1111 1111_1111 (0x00 skipped).
        let data = [0b0101_1111, 0xFF, 0x00, 0xFF, 0xD9];
        let mut bits = Bits::new(&data, 0);
        let got: Vec<u8> = (0..3).map(|_| bits.symbol(&table).unwrap()).collect();
        assert_eq!(got, [7, 8, 9]);
        assert_eq!(bits.take(3), 0b111);
        assert_eq!(bits.take(8), 0xFF, "the stuffed byte is one 0xFF");
        assert_eq!(bits.take(8), 0, "past the marker only zeros come");
        assert!(bits.at_marker);
        assert_eq!(bits.pos, 3, "it stops at the marker");
    }

    #[test]
    fn extend_and_bad_tables() {
        let data = [0b0110_0000];
        let mut bits = Bits::new(&data, 0);
        assert_eq!(bits.signed(3), -4, "011 in 3 bits is 3 - 7");
        let mut counts = [0u8; 16];
        counts[0] = 3;
        assert!(Table::new(&counts, &[1, 2, 3]).unwrap_err().contains("too many codes of length 1"));
    }
}
