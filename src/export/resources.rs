//! Windows resources in the exported .exe, after Microsoft's "PE Format"
//! page (".rsrc Section"): the three-level directory (type, name, language)
//! read from lumel.exe so nothing it has is lost, then written again with
//! the game's icon and version into a new section after the last one, with
//! the program switched to the Windows GUI subsystem (no console window)
//! and any signature dropped (a changed file's signature is void).
//!
//! Section layout written: every directory (named entries first, sorted
//! case-blind, then IDs ascending, as the loader's binary search expects),
//! then the names (u16 length + UTF-16), then the data entries (16 bytes:
//! RVA, size, code page, reserved), then each resource's bytes, 8-aligned.

use lumel::assets::pe::{self, at, Layout};

pub const RT_ICON: u16 = 3;
pub const RT_GROUP_ICON: u16 = 14;
pub const RT_VERSION: u16 = 16;
/// US English, the language Windows' own tools write by default.
pub const LANGUAGE: u16 = 0x0409;

/// A resource type or name: a number or a name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Id {
    /// Sorts first, by its uppercase form.
    Name(String),
    Num(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub kind: Id,
    pub name: Id,
    pub lang: u16,
    pub data: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    let s = b.get(at..at + 2).ok_or("its resources run past the file")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    let s = b.get(at..at + 4).ok_or("its resources run past the file")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The resources already in `exe`.
pub fn read(exe: &[u8], layout: &Layout) -> Result<Vec<Resource>, String> {
    let Some(&(address, size)) = layout.dirs.get(pe::DIR_RESOURCE).filter(|d| d.0 != 0 && d.1 != 0) else {
        return Ok(Vec::new());
    };
    let (start, left) = layout.file_offset(address).ok_or("its resource directory is outside its sections")?;
    let section =
        exe.get(start as usize..(start + left.min(size as u64)) as usize).ok_or("its resources are cut off")?;
    // (offset of a directory, the ids above it); three levels, no loops possible.
    let mut out = Vec::new();
    let id = |raw: u32| -> Result<Id, String> {
        if raw & 0x8000_0000 == 0 {
            return Ok(Id::Num(raw as u16));
        }
        let at = (raw & 0x7fff_ffff) as usize;
        let len = u16_at(section, at)? as usize;
        let units: Vec<u16> = (0..len).map(|i| u16_at(section, at + 2 + 2 * i)).collect::<Result<_, _>>()?;
        Ok(Id::Name(String::from_utf16_lossy(&units)))
    };
    let entries = |dir: usize| -> Result<Vec<(u32, u32)>, String> {
        let count = u16_at(section, dir + 12)? as usize + u16_at(section, dir + 14)? as usize;
        (0..count).map(|i| Ok((u32_at(section, dir + 16 + 8 * i)?, u32_at(section, dir + 20 + 8 * i)?))).collect()
    };
    let subdir = |to: u32| -> Result<usize, String> {
        match to & 0x8000_0000 {
            0 => Err("a resource directory ends early".to_string()),
            _ => Ok((to & 0x7fff_ffff) as usize),
        }
    };
    for (kind, to) in entries(0)? {
        for (name, to) in entries(subdir(to)?)? {
            for (lang, to) in entries(subdir(to)?)? {
                let entry = to as usize;
                let (rva, len) = (u32_at(section, entry)?, u32_at(section, entry + 4)?);
                let (at, left) = layout.file_offset(rva).ok_or("a resource is outside the file's sections")?;
                let data = exe.get(at as usize..(at + left.min(len as u64)) as usize).ok_or("a resource is cut off")?;
                out.push(Resource { kind: id(kind)?, name: id(name)?, lang: lang as u16, data: data.to_vec() });
            }
        }
    }
    Ok(out)
}

/// A name in the tree with its resources, one per language.
type Named<'a> = (&'a Id, Vec<&'a Resource>);

/// The bytes of a resource section at `address` holding `resources`.
pub fn section(resources: &[Resource], address: u32) -> Vec<u8> {
    let mut sorted: Vec<&Resource> = resources.iter().collect();
    let order = |id: &Id| match id {
        Id::Name(n) => Id::Name(n.to_uppercase()),
        Id::Num(n) => Id::Num(*n),
    };
    sorted.sort_by_key(|r| (order(&r.kind), order(&r.name), r.lang));
    // Types, each with its names, each with its resources (one per language).
    let mut tree: Vec<(&Id, Vec<Named>)> = Vec::new();
    for r in sorted {
        match tree.last_mut() {
            Some((kind, names)) if **kind == r.kind => match names.last_mut() {
                Some((name, langs)) if **name == r.name => langs.push(r),
                _ => names.push((&r.name, vec![r])),
            },
            _ => tree.push((&r.kind, vec![(&r.name, vec![r])])),
        }
    }
    let dir_size = |n: usize| 16 + 8 * n;
    // Where each directory goes: the root, the types', then the names'.
    let mut size = dir_size(tree.len());
    let (mut type_dirs, mut name_dirs) = (Vec::new(), Vec::new());
    for (_, names) in &tree {
        type_dirs.push(size);
        size += dir_size(names.len());
    }
    for (_, names) in &tree {
        let mut dirs = Vec::new();
        for (_, langs) in names {
            dirs.push(size);
            size += dir_size(langs.len());
        }
        name_dirs.push(dirs);
    }
    let mut out = vec![0u8; size];
    // Names after the directories.
    let name_at = |out: &mut Vec<u8>, id: &Id| -> u32 {
        match id {
            Id::Num(n) => *n as u32,
            Id::Name(text) => {
                let at = out.len() as u32;
                let units: Vec<u16> = text.encode_utf16().collect();
                out.extend_from_slice(&(units.len() as u16).to_le_bytes());
                units.iter().for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
                0x8000_0000 | at
            }
        }
    };
    let header = |out: &mut [u8], at: usize, ids: &[&Id]| {
        let named = ids.iter().filter(|id| matches!(id, Id::Name(_))).count() as u16;
        out[at + 12..at + 14].copy_from_slice(&named.to_le_bytes());
        out[at + 14..at + 16].copy_from_slice(&(ids.len() as u16 - named).to_le_bytes());
    };
    let put = |out: &mut [u8], at: usize, a: u32, b: u32| {
        out[at..at + 4].copy_from_slice(&a.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&b.to_le_bytes());
    };
    let kinds: Vec<&Id> = tree.iter().map(|(k, _)| *k).collect();
    header(&mut out, 0, &kinds);
    let mut leaves = Vec::new();
    for (t, (kind, names)) in tree.iter().enumerate() {
        let id = name_at(&mut out, kind);
        put(&mut out, 16 + 8 * t, id, 0x8000_0000 | type_dirs[t] as u32);
        header(&mut out, type_dirs[t], &names.iter().map(|(n, _)| *n).collect::<Vec<_>>());
        for (n, (name, langs)) in names.iter().enumerate() {
            let id = name_at(&mut out, name);
            put(&mut out, type_dirs[t] + 16 + 8 * n, id, 0x8000_0000 | name_dirs[t][n] as u32);
            let dir = name_dirs[t][n];
            out[dir + 14..dir + 16].copy_from_slice(&(langs.len() as u16).to_le_bytes());
            for (l, r) in langs.iter().enumerate() {
                leaves.push((dir + 16 + 8 * l, *r));
            }
        }
    }
    out.resize(out.len().next_multiple_of(4), 0);
    let entries_at = out.len();
    out.resize(entries_at + 16 * leaves.len(), 0);
    for (i, (slot, r)) in leaves.into_iter().enumerate() {
        let entry = entries_at + 16 * i;
        put(&mut out, slot, r.lang as u32, entry as u32);
        out.resize(out.len().next_multiple_of(8), 0);
        let data_at = address + out.len() as u32;
        put(&mut out, entry, data_at, r.data.len() as u32);
        out.extend_from_slice(&r.data);
    }
    out
}

fn align(n: u64, to: u32) -> u64 {
    n.next_multiple_of(to.max(1) as u64)
}

/// `exe` with `resources` as its resources, in a new last section, as a GUI program.
pub fn with_resources(exe: &[u8], resources: &[Resource]) -> Result<Vec<u8>, String> {
    let layout = pe::layout(exe)?;
    let h = layout.section_table + 40 * layout.sections.len();
    let first_data = layout.sections.iter().map(|s| s.raw_at as usize).filter(|&a| a > 0).min().unwrap_or(usize::MAX);
    if h + 40 > (layout.headers_size as usize).min(first_data) || exe[h..h + 40].iter().any(|&b| b != 0) {
        return Err("lumel.exe has no room in its headers for another section".into());
    }
    if layout.dirs.len() <= pe::DIR_SECURITY {
        return Err("lumel.exe has too few data directories".into());
    }
    let end =
        layout.sections.iter().map(|s| s.address as u64 + s.virtual_size.max(s.raw_size) as u64).max().unwrap_or(0);
    let address = align(end, layout.section_align) as u32;
    let data = section(resources, address);
    // Whatever followed the sections (a signature, old data) is left out.
    let mut out = exe[..layout.image_end as usize].to_vec();
    let raw_at = align(out.len() as u64, layout.file_align);
    let raw_size = align(data.len() as u64, layout.file_align);
    out.resize(raw_at as usize, 0);
    out.extend_from_slice(&data);
    out.resize((raw_at + raw_size) as usize, 0);
    let taken = layout.sections.iter().any(|s| &s.name == b".rsrc\0\0\0");
    let name = if taken { b".rsrc2\0\0" } else { b".rsrc\0\0\0" };
    // Name, virtual size and address, raw size and offset, no relocations or
    // line numbers (two pointers, two u16 counts), initialized read-only data.
    let mut header = name.to_vec();
    for v in [data.len() as u32, address, raw_size as u32, raw_at as u32, 0, 0, 0, 0x4000_0040] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    out[h..h + 40].copy_from_slice(&header);
    let o = layout.optional;
    let set = |out: &mut [u8], at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let pe_header = o - 24;
    out[pe_header + 6..pe_header + 8].copy_from_slice(&(layout.sections.len() as u16 + 1).to_le_bytes());
    let initialized = u32::from_le_bytes(out[o + at::SIZE_OF_INITIALIZED_DATA..][..4].try_into().expect("4 bytes"));
    set(&mut out, o + at::SIZE_OF_INITIALIZED_DATA, initialized.wrapping_add(raw_size as u32));
    set(&mut out, o + at::SIZE_OF_IMAGE, align(address as u64 + data.len() as u64, layout.section_align) as u32);
    set(&mut out, o + at::CHECKSUM, 0);
    let dir = |i: usize| o + at::DIRECTORIES + 8 * i;
    set(&mut out, dir(pe::DIR_RESOURCE), address);
    set(&mut out, dir(pe::DIR_RESOURCE) + 4, data.len() as u32);
    set(&mut out, dir(pe::DIR_SECURITY), 0);
    set(&mut out, dir(pe::DIR_SECURITY) + 4, 0);
    out[o + at::SUBSYSTEM..o + at::SUBSYSTEM + 2].copy_from_slice(&pe::SUBSYSTEM_GUI.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_written_read_back_the_same() {
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let named = |s: &str| Id::Name(s.into());
        let resources = vec![
            Resource { kind: Id::Num(RT_VERSION), name: Id::Num(1), lang: LANGUAGE, data: vec![1, 2, 3] },
            Resource { kind: Id::Num(RT_ICON), name: Id::Num(2), lang: LANGUAGE, data: vec![9; 70] },
            Resource { kind: Id::Num(RT_ICON), name: Id::Num(1), lang: 0, data: vec![8; 5] },
            Resource { kind: named("Data"), name: named("zeta"), lang: 7, data: vec![] },
            Resource { kind: named("Data"), name: named("Alpha"), lang: 7, data: vec![4] },
        ];
        let out = with_resources(&exe, &resources).unwrap();
        let layout = pe::layout(&out).unwrap();
        assert_eq!(layout.subsystem, pe::SUBSYSTEM_GUI);
        assert_eq!(layout.sections.len(), pe::layout(&exe).unwrap().sections.len() + 1);
        let back = read(&out, &layout).unwrap();
        let mut sorted = resources.clone();
        let key = |id: &Id| match id {
            Id::Name(n) => (0, n.to_uppercase(), 0),
            Id::Num(n) => (1, String::new(), *n),
        };
        sorted.sort_by_key(|r| (key(&r.kind), key(&r.name), r.lang));
        assert_eq!(back, sorted, "named types first, names case-blind, then IDs");
        // Done again on the result, the old resources are kept and replaced in a second section.
        let again = with_resources(&out, &back).unwrap();
        let layout = pe::layout(&again).unwrap();
        assert_eq!(read(&again, &layout).unwrap(), sorted);
        assert_eq!(&layout.sections.last().unwrap().name, b".rsrc2\0\0");
    }
}
