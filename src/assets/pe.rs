//! The layout of a Windows .exe (PE32+, after Microsoft's "PE Format"
//! page): where its sections end, its subsystem, its data directories and
//! where a signature sits. The pack reader uses it to tell a plain lumel.exe
//! from a game whose data was cut off; `lumel export` uses it to add the
//! icon and version resources. Every offset is checked against the bytes
//! given, so a broken file is an `Err`, never a panic.

/// `IMAGE_SUBSYSTEM_WINDOWS_GUI`: started without a console.
pub const SUBSYSTEM_GUI: u16 = 2;
/// `IMAGE_DIRECTORY_ENTRY_RESOURCE`.
pub const DIR_RESOURCE: usize = 2;
/// `IMAGE_DIRECTORY_ENTRY_SECURITY`: a file offset (not an address) to the signature.
pub const DIR_SECURITY: usize = 4;

/// One section header.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub name: [u8; 8],
    pub virtual_size: u32,
    pub address: u32,
    pub raw_size: u32,
    pub raw_at: u32,
}

/// What `lumel export` and the pack reader need from the headers.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Offset of the optional header.
    pub optional: usize,
    /// Offset of the first section header.
    pub section_table: usize,
    pub sections: Vec<Section>,
    pub file_align: u32,
    pub section_align: u32,
    pub headers_size: u32,
    pub subsystem: u16,
    /// Each data directory's (address, size).
    pub dirs: Vec<(u32, u32)>,
    /// Where the last section's bytes end: anything after is appended data.
    pub image_end: u64,
}

/// Offsets inside a PE32+ optional header.
pub mod at {
    pub const SUBSYSTEM: usize = 68;
    pub const SIZE_OF_INITIALIZED_DATA: usize = 8;
    pub const SIZE_OF_IMAGE: usize = 56;
    pub const CHECKSUM: usize = 64;
    pub const DIRECTORY_COUNT: usize = 108;
    pub const DIRECTORIES: usize = 112;
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    let s = b.get(at..at + 2).ok_or(format!("the headers end before byte {}", at + 2))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    let s = b.get(at..at + 4).ok_or(format!("the headers end before byte {}", at + 4))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Reads the headers in `head` (the file's first bytes, at least its headers).
pub fn layout(head: &[u8]) -> Result<Layout, String> {
    if head.get(..2) != Some(b"MZ") {
        return Err("it is not a Windows program (no MZ)".into());
    }
    let pe = u32_at(head, 0x3c)? as usize;
    if head.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Err("it is not a Windows program (no PE header)".into());
    }
    let count = u16_at(head, pe + 6)? as usize;
    let optional = pe + 24;
    let optional_size = u16_at(head, pe + 20)? as usize;
    if u16_at(head, optional)? != 0x20b {
        return Err("it is not a 64-bit Windows program (PE32+)".into());
    }
    let dir_count = (u32_at(head, optional + at::DIRECTORY_COUNT)? as usize).min(16);
    let dirs = (0..dir_count)
        .map(|i| {
            Ok((
                u32_at(head, optional + at::DIRECTORIES + 8 * i)?,
                u32_at(head, optional + at::DIRECTORIES + 8 * i + 4)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let section_table = optional + optional_size;
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let h = section_table + 40 * i;
        let name: [u8; 8] = head.get(h..h + 8).ok_or("the section table is cut off")?.try_into().expect("8 bytes");
        sections.push(Section {
            name,
            virtual_size: u32_at(head, h + 8)?,
            address: u32_at(head, h + 12)?,
            raw_size: u32_at(head, h + 16)?,
            raw_at: u32_at(head, h + 20)?,
        });
    }
    let image_end = sections.iter().map(|s| s.raw_at as u64 + s.raw_size as u64).max().unwrap_or(0);
    Ok(Layout {
        optional,
        section_table,
        sections,
        file_align: u32_at(head, optional + 36)?,
        section_align: u32_at(head, optional + 32)?,
        headers_size: u32_at(head, optional + 60)?,
        subsystem: u16_at(head, optional + at::SUBSYSTEM)?,
        dirs,
        image_end: image_end.max(u32_at(head, optional + 60)? as u64),
    })
}

impl Layout {
    /// Where a signature (`signtool`) starts, if the file has one: it then
    /// ends the file, and a pack sits just before it.
    pub fn signature(&self) -> Option<(u64, u64)> {
        self.dirs.get(DIR_SECURITY).filter(|d| d.0 != 0 && d.1 != 0).map(|&(at, size)| (at as u64, size as u64))
    }

    /// The file offset of `address` (an RVA) inside a section, with the bytes left in that section.
    pub fn file_offset(&self, address: u32) -> Option<(u64, u64)> {
        let s = self.sections.iter().find(|s| address >= s.address && address - s.address < s.raw_size)?;
        Some(((address - s.address + s.raw_at) as u64, (s.raw_size - (address - s.address)) as u64))
    }
}
