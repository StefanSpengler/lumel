//! The pack: a game's files appended to its .exe, with an index and a footer
//! at the very end (why this layout: the `assets` module notes). Every
//! number is little-endian. From the end of the file:
//!
//! ```text
//! data     each file's bytes, back to back, in index order
//! index    meta: 4 texts (name, game, version, start), each u16 length + UTF-8
//!          u32 entry count, then per entry: u16 length + UTF-8 path,
//!          u64 offset (from the pack's start), u64 length, u32 CRC-32
//! zeros    so the whole file is a multiple of 8 bytes long (a signature
//!          appended later then needs no padding, and the footer stays found)
//! footer   44 bytes: u32 format version, u32 index CRC-32, u64 pack length
//!          (data to footer end), u64 index offset, u64 index length,
//!          u32 CRC-32 of the 32 bytes before it, then the magic "LUMELPAK"
//! ```
//!
//! Paths are `/`-separated, relative to the game's folder, in the case they
//! have on disk; lookups ignore case (Windows does). Entries are sorted by
//! their lowercase path, each path at most once.
//!
//! # A hostile pack
//!
//! Players run these files, so the reader trusts nothing: the footer and the
//! index each carry a CRC-32 and are checked before use; every offset and
//! length is checked in whole numbers (`checked_add`) against the bytes
//! that are really there; the index is at most [`MAX_INDEX`] bytes and its
//! entry count is bounded by its own length before anything is allocated;
//! each path must be a plain relative path (no drive, no leading `/`, no
//! `\`, `:`, `.` or `..` part, no control characters); entries must be
//! sorted with no duplicates; nothing may trail the last entry. A file's
//! bytes are checked against its CRC-32 on every read. Every failure is an
//! `Err` saying what is wrong, never a panic (`tests.rs` cuts, flips and
//! forges packs to hold this up).

use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path};

/// The last 8 bytes of a game made by `lumel export`.
pub const MAGIC: &[u8; 8] = b"LUMELPAK";
/// The format this reader reads and the writer writes.
pub const VERSION: u32 = 1;
/// Bytes in the footer.
pub const FOOTER: u64 = 44;
/// Largest index read (about 400 000 files).
pub const MAX_INDEX: u64 = 64 << 20;
/// Longest path or meta text, in bytes.
pub const MAX_TEXT: usize = 1024;

/// What the game is, from the index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    /// Shown to players: the window's title and the file's description.
    pub name: String,
    /// The save folder's name (Saved Games\Lumel\GAME), as running from the folder gives.
    pub game: String,
    /// `--version`, as given.
    pub version: String,
    /// The start scene's path in the pack.
    pub start: String,
}

/// One file in the pack.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// As on disk, `/`-separated, relative to the game's folder.
    pub path: String,
    /// From the pack's first byte.
    pub offset: u64,
    pub len: u64,
    pub crc: u32,
}

/// An opened pack: its index in memory, its files read on demand.
#[derive(Debug)]
pub struct Pack {
    file: File,
    /// Where the pack starts in the file.
    base: u64,
    /// Sorted by [`key`] of their path.
    entries: Vec<Entry>,
    pub meta: Meta,
}

impl Pack {
    /// Reads the footer and index of a pack whose footer ends at byte
    /// `end` of `file`. `Ok(None)`: no pack ends there (no magic).
    pub fn open(file: File, end: u64) -> Result<Option<Pack>, String> {
        if end < FOOTER {
            return Ok(None);
        }
        let footer = read_at(&file, end - FOOTER, FOOTER as usize).map_err(|e| format!("can't read its data: {e}"))?;
        if &footer[36..44] != MAGIC {
            return Ok(None);
        }
        let (version, index_crc) = (u32_at(&footer, 0), u32_at(&footer, 4));
        let (pack_len, index_offset, index_len) = (u64_at(&footer, 8), u64_at(&footer, 16), u64_at(&footer, 24));
        if crc32(&footer[..32]) != u32_at(&footer, 32) {
            return Err(damaged("its footer's checksum doesn't match"));
        }
        if version != VERSION {
            return Err(format!(
                "its data is in pack format {version}; this build reads format {VERSION} (export the game again)"
            ));
        }
        if pack_len < FOOTER || pack_len > end {
            return Err(damaged(&format!(
                "it says its data is {pack_len} bytes, but the file has {end} before its end"
            )));
        }
        let data_end = pack_len - FOOTER;
        if index_len > MAX_INDEX || index_offset.checked_add(index_len).map_or(true, |e| e > data_end) {
            return Err(damaged(&format!(
                "its index ({index_len} bytes at {index_offset}) is not inside its {data_end} bytes of data"
            )));
        }
        // The writer pads with fewer than 8 zeros, nothing else.
        let padding = data_end - index_offset - index_len;
        if padding >= 8 {
            return Err(damaged(&format!("its index ends {padding} bytes before its footer")));
        }
        let base = end - pack_len;
        let mut index = read_at(&file, base + index_offset, (index_len + padding) as usize)
            .map_err(|e| damaged(&format!("its index can't be read: {e}")))?;
        if index.drain(index_len as usize..).any(|b| b != 0) {
            return Err(damaged("the bytes after its index are not zeros"));
        }
        if crc32(&index) != index_crc {
            return Err(damaged("its index's checksum doesn't match"));
        }
        let (meta, entries) = parse_index(&index, index_offset).map_err(|e| damaged(&format!("its index: {e}")))?;
        Ok(Some(Pack { file, base, entries, meta }))
    }

    /// Every file, sorted by lowercase path.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entry for a loader's path (`a/../b.png` and `B.PNG` find `b.png`).
    pub fn find(&self, path: &Path) -> Option<&Entry> {
        let key = key(path)?;
        self.entries.binary_search_by(|e| e.path.to_lowercase().cmp(&key)).ok().map(|i| &self.entries[i])
    }

    /// The bytes of `entry`, checked against its CRC-32.
    pub fn read(&self, entry: &Entry) -> io::Result<Vec<u8>> {
        let bytes = read_at(&self.file, self.base + entry.offset, entry.len as usize)?;
        if crc32(&bytes) != entry.crc {
            let what = format!("{} in the game's data is damaged (its checksum doesn't match)", entry.path);
            return Err(io::Error::new(io::ErrorKind::InvalidData, what));
        }
        Ok(bytes)
    }
}

fn damaged(why: &str) -> String {
    format!("the game's data is damaged or cut short: {why}. Download or copy the game again")
}

/// The lookup key of a path: `/`-joined lowercase parts with `.` and `..`
/// resolved; `None` for an absolute path or one that climbs above the root.
pub fn key(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::Normal(part) => parts.push(part.to_str()?.to_lowercase()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether `path` is one a pack may hold: plain `/`-separated parts.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_TEXT
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.chars().any(|c| c.is_control() || c == '\\' || c == ':')
        })
}

/// A cursor over the index that never reads past its end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len());
        let end = end.ok_or_else(|| format!("it ends at byte {} in the middle of a field", self.bytes.len()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32_at(self.take(4)?, 0))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64_at(self.take(8)?, 0))
    }
    fn text(&mut self) -> Result<String, String> {
        let n = self.u16()? as usize;
        if n > MAX_TEXT {
            return Err(format!("a text of {n} bytes at byte {} (at most {MAX_TEXT})", self.at));
        }
        let at = self.at;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| format!("the text at byte {at} is not UTF-8"))
    }
}

/// Smallest entry: an empty path's length, offset, length, CRC.
const MIN_ENTRY: usize = 2 + 8 + 8 + 4;

fn parse_index(index: &[u8], data_end: u64) -> Result<(Meta, Vec<Entry>), String> {
    let mut r = Reader { bytes: index, at: 0 };
    let meta = Meta { name: r.text()?, game: r.text()?, version: r.text()?, start: r.text()? };
    // It names the save folder: one plain part, never a way to another folder.
    if !valid_path(&meta.game) || meta.game.contains('/') {
        return Err(format!("its save folder '{}' is not one plain name", meta.game.escape_debug()));
    }
    let count = r.u32()? as usize;
    if count > (index.len() - r.at) / MIN_ENTRY {
        return Err(format!("{count} files can't fit in {} bytes", index.len()));
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    let mut last_key = String::new();
    for i in 0..count {
        let path = r.text()?;
        if !valid_path(&path) {
            return Err(format!("file {i}'s path '{}' is not a plain relative path", path.escape_debug()));
        }
        let (offset, len, crc) = (r.u64()?, r.u64()?, r.u32()?);
        if offset.checked_add(len).map_or(true, |end| end > data_end) {
            return Err(format!("{path}'s {len} bytes at {offset} run past the data ({data_end} bytes)"));
        }
        let key = path.to_lowercase();
        if i > 0 && key <= last_key {
            return Err(format!("{path} is out of order or named twice"));
        }
        last_key.clone_from(&key);
        entries.push(Entry { path, offset, len, crc });
    }
    if r.at != index.len() {
        return Err(format!("{} bytes follow the last file", index.len() - r.at));
    }
    let start_found = entries.binary_search_by(|e| e.path.to_lowercase().cmp(&meta.start.to_lowercase())).is_ok();
    if !start_found {
        return Err(format!("its start scene '{}' is not in it", meta.start.escape_debug()));
    }
    Ok((meta, entries))
}

/// Writes a pack holding `files` (path in the pack, bytes source) after
/// `written` bytes already in `out`. Returns the pack's length.
pub fn write(
    out: &mut impl Write,
    written: u64,
    meta: &Meta,
    files: &[(String, std::path::PathBuf)],
) -> Result<u64, String> {
    let mut sorted: Vec<&(String, std::path::PathBuf)> = files.iter().collect();
    sorted.sort_by_key(|(path, _)| path.to_lowercase());
    for pair in sorted.windows(2) {
        if pair[0].0.to_lowercase() == pair[1].0.to_lowercase() {
            return Err(format!("{} and {} are the same name in the pack", pair[0].0, pair[1].0));
        }
    }
    let bad_text = [&meta.name, &meta.game, &meta.version, &meta.start].into_iter().find(|t| t.len() > MAX_TEXT);
    if let Some(t) = bad_text {
        return Err(format!("'{t}' is longer than {MAX_TEXT} bytes"));
    }
    let io = |e: io::Error| format!("can't write the game: {e}");
    let mut index = Vec::new();
    for text in [&meta.name, &meta.game, &meta.version, &meta.start] {
        put_text(&mut index, text);
    }
    index.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
    let mut at = 0u64;
    for (path, source) in sorted {
        if !valid_path(path) {
            return Err(format!("'{path}' can't be a path in the pack"));
        }
        let bytes = std::fs::read(source).map_err(|e| format!("can't read {}: {e}", source.display()))?;
        out.write_all(&bytes).map_err(io)?;
        put_text(&mut index, path);
        index.extend_from_slice(&at.to_le_bytes());
        index.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        index.extend_from_slice(&crc32(&bytes).to_le_bytes());
        at += bytes.len() as u64;
    }
    if index.len() as u64 > MAX_INDEX {
        return Err(format!("the index is {} bytes, more than the {MAX_INDEX} a pack may have", index.len()));
    }
    let index_offset = at;
    out.write_all(&index).map_err(io)?;
    let unpadded = written + at + index.len() as u64 + FOOTER;
    let padding = (8 - unpadded % 8) % 8;
    out.write_all(&vec![0; padding as usize]).map_err(io)?;
    let pack_len = at + index.len() as u64 + padding + FOOTER;
    let mut footer = Vec::with_capacity(FOOTER as usize);
    footer.extend_from_slice(&VERSION.to_le_bytes());
    footer.extend_from_slice(&crc32(&index).to_le_bytes());
    footer.extend_from_slice(&pack_len.to_le_bytes());
    footer.extend_from_slice(&index_offset.to_le_bytes());
    footer.extend_from_slice(&(index.len() as u64).to_le_bytes());
    footer.extend_from_slice(&crc32(&footer).to_le_bytes());
    footer.extend_from_slice(MAGIC);
    out.write_all(&footer).map_err(io)?;
    Ok(pack_len)
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u16).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

pub(super) fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

/// Exactly `len` bytes at `offset`, without moving a shared cursor (safe from any thread).
pub(super) fn read_at(file: &File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut out = vec![0; len];
    let mut done = 0;
    while done < len {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(file, &mut out[done..], offset + done as u64)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, &mut out[done..], offset + done as u64)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file ends early"));
        }
        done += n;
    }
    Ok(out)
}

/// CRC-32 (IEEE 802.3, as zip and PNG use), eight bytes per step.
pub fn crc32(bytes: &[u8]) -> u32 {
    static TABLES: std::sync::OnceLock<[[u32; 256]; 8]> = std::sync::OnceLock::new();
    let t = TABLES.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        for (i, slot) in t[0].iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        for i in 0..256 {
            for k in 1..8 {
                t[k][i] = (t[k - 1][i] >> 8) ^ t[0][(t[k - 1][i] & 0xff) as usize];
            }
        }
        t
    });
    let mut crc = !0u32;
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let lo = crc ^ u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        crc = t[7][(lo & 0xff) as usize]
            ^ t[6][((lo >> 8) & 0xff) as usize]
            ^ t[5][((lo >> 16) & 0xff) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][c[4] as usize]
            ^ t[2][c[5] as usize]
            ^ t[1][c[6] as usize]
            ^ t[0][c[7] as usize];
    }
    for &b in chunks.remainder() {
        crc = t[0][((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}
