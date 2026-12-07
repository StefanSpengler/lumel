//! Reading big-endian numbers out of a font file without ever reading past
//! its end: every read is checked and fails with the table and the offset.

/// A window on one table's bytes. Offsets are from the start of the table.
#[derive(Clone, Copy)]
pub struct Table<'a> {
    pub tag: &'static str,
    pub bytes: &'a [u8],
}

impl<'a> Table<'a> {
    pub fn new(tag: &'static str, bytes: &'a [u8]) -> Self {
        Table { tag, bytes }
    }

    /// `len` bytes at `at`, or an error naming the table.
    pub fn slice(&self, at: usize, len: usize) -> Result<&'a [u8], String> {
        at.checked_add(len).and_then(|end| self.bytes.get(at..end)).ok_or_else(|| {
            format!("the {} table ends too early (needs {len} bytes at {at}, has {})", self.tag, self.bytes.len())
        })
    }

    /// The part of the table from `at` on, as its own window (offsets inside
    /// a table are often relative to a subtable).
    pub fn from(&self, at: usize) -> Result<Table<'a>, String> {
        let rest = self.bytes.get(at..).ok_or_else(|| {
            format!("the {} table points at {at}, past its end ({} bytes)", self.tag, self.bytes.len())
        })?;
        Ok(Table { tag: self.tag, bytes: rest })
    }

    pub fn u8(&self, at: usize) -> Result<u8, String> {
        Ok(self.slice(at, 1)?[0])
    }

    pub fn u16(&self, at: usize) -> Result<u16, String> {
        let b = self.slice(at, 2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn i16(&self, at: usize) -> Result<i16, String> {
        Ok(self.u16(at)? as i16)
    }

    pub fn u32(&self, at: usize) -> Result<u32, String> {
        let b = self.slice(at, 4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_big_endian_and_checked() {
        let t = Table::new("test", &[0x12, 0x34, 0xff, 0xfe, 0, 1]);
        assert_eq!(t.u16(0).unwrap(), 0x1234);
        assert_eq!(t.i16(2).unwrap(), -2);
        assert_eq!(t.u32(2).unwrap(), 0xfffe_0001);
        assert!(t.u32(4).unwrap_err().contains("the test table ends too early"));
        assert!(t.u16(usize::MAX).is_err(), "no overflow");
        assert_eq!(t.from(4).unwrap().u16(0).unwrap(), 1);
        assert!(t.from(7).is_err());
    }
}
