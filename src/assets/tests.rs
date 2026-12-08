//! Packs written and read back, then cut, flipped and forged: every broken
//! pack is an `Err` (or no pack at all), never a panic or wrong bytes.

use super::pack::{self, crc32, key, Meta, Pack, FOOTER, MAGIC};
use std::path::{Path, PathBuf};

/// A folder of its own for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel-pack-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn meta() -> Meta {
    Meta { name: "Coin Hunt".into(), game: "Coin Hunt".into(), version: "1.2.0".into(), start: "hub.scene".into() }
}

/// `prefix` then a pack of three files, as one file; its bytes.
fn packed(dir: &Path, prefix: &[u8]) -> Vec<u8> {
    let files = [("hub.scene", "lumel scene 1\n"), ("scripts/Hub.script", "-- hub\n"), ("sounds/a.wav", "RIFF....")];
    let mut list = Vec::new();
    for (path, text) in files {
        let disk = dir.join(path.replace('/', "_"));
        std::fs::write(&disk, text).unwrap();
        list.push((path.to_string(), disk));
    }
    let mut out = prefix.to_vec();
    let len = pack::write(&mut out, prefix.len() as u64, &meta(), &list).unwrap();
    assert_eq!(out.len() as u64, prefix.len() as u64 + len);
    assert_eq!(out.len() % 8, 0, "the file ends on a multiple of 8");
    out
}

fn open(dir: &Path, bytes: &[u8]) -> Result<Option<Pack>, String> {
    let file = dir.join("game.bin");
    std::fs::write(&file, bytes).unwrap();
    let len = bytes.len() as u64;
    Pack::open(std::fs::File::open(&file).unwrap(), len)
}

#[test]
fn a_pack_reads_back_by_any_spelling_of_its_paths() {
    let dir = folder("back");
    let bytes = packed(&dir, b"MZ not really a program");
    let pack = open(&dir, &bytes).unwrap().expect("a pack");
    assert_eq!(pack.meta, meta());
    let read = |p: &str| pack.find(Path::new(p)).map(|e| pack.read(e).unwrap());
    assert_eq!(read("hub.scene").unwrap(), b"lumel scene 1\n");
    for spelling in
        ["scripts/hub.script", "./scripts/HUB.SCRIPT", "sounds/../scripts/Hub.script", "scripts\\hub.script"]
    {
        assert_eq!(read(spelling).unwrap(), b"-- hub\n", "{spelling}");
    }
    for outside in ["../hub.scene", "/hub.scene", "C:/hub.scene", "scripts", "", "nothing.png"] {
        assert!(read(outside).is_none(), "{outside}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cut_pack_is_never_read() {
    let dir = folder("cut");
    let prefix = vec![7u8; 100];
    let bytes = packed(&dir, &prefix);
    for len in 0..bytes.len() {
        // Cut anywhere, the footer is gone or doesn't add up.
        let opened = open(&dir, &bytes[..len]);
        assert!(!matches!(opened, Ok(Some(_))), "a pack cut to {len} of {} bytes opened", bytes.len());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_flipped_byte_is_caught() {
    let dir = folder("flip");
    let prefix = vec![7u8; 64];
    let bytes = packed(&dir, &prefix);
    let whole = open(&dir, &bytes).unwrap().unwrap();
    let data_end = whole.entries().iter().map(|e| e.offset + e.len).max().unwrap() as usize + prefix.len();
    for at in prefix.len()..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 0x10;
        match open(&dir, &bad) {
            // A data byte: the index is fine, the file's own checksum catches it.
            Ok(Some(pack)) => {
                assert!(at < data_end, "byte {at} after the data changed and the pack still opened");
                let broken = pack.entries().iter().filter(|e| pack.read(e).is_err()).count();
                assert_eq!(broken, 1, "byte {at}");
            }
            Ok(None) => assert!(at >= bytes.len() - MAGIC.len(), "only a changed magic hides the pack ({at})"),
            Err(e) => assert!(e.contains("damaged"), "{e}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pack with this index (any bytes) and `data` zero bytes before it, with
/// right checksums: what a forger who knows the format can make.
fn forged(index: &[u8], data: u64, version: u32, pack_len_change: i64, index_len_change: i64) -> Vec<u8> {
    let mut out = vec![0u8; data as usize];
    out.extend_from_slice(index);
    let pack_len = (out.len() as u64 + FOOTER).wrapping_add_signed(pack_len_change);
    let mut footer = Vec::new();
    footer.extend_from_slice(&version.to_le_bytes());
    footer.extend_from_slice(&crc32(index).to_le_bytes());
    footer.extend_from_slice(&pack_len.to_le_bytes());
    footer.extend_from_slice(&data.to_le_bytes());
    footer.extend_from_slice(&(index.len() as u64).wrapping_add_signed(index_len_change).to_le_bytes());
    footer.extend_from_slice(&crc32(&footer).to_le_bytes());
    footer.extend_from_slice(MAGIC);
    out.extend_from_slice(&footer);
    out
}

fn text(out: &mut Vec<u8>, t: &str) {
    out.extend_from_slice(&(t.len() as u16).to_le_bytes());
    out.extend_from_slice(t.as_bytes());
}

/// An index whose start is "a" and whose entries are (path, offset, len).
fn index(entries: &[(&str, u64, u64)]) -> Vec<u8> {
    let mut out = Vec::new();
    for t in ["n", "g", "1", "a"] {
        text(&mut out, t);
    }
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for &(path, offset, len) in entries {
        text(&mut out, path);
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out
}

#[test]
fn a_forged_index_is_refused_with_a_reason() {
    let dir = folder("forged");
    assert!(open(&dir, &forged(&index(&[("a", 0, 4)]), 4, 1, 0, 0)).unwrap().is_some(), "the honest one opens");
    let mut huge_count = index(&[]);
    huge_count.truncate(huge_count.len() - 4);
    huge_count.extend_from_slice(&u32::MAX.to_le_bytes());
    let mut trailing = index(&[("a", 0, 4)]);
    trailing.push(0);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("can't fit", forged(&huge_count, 4, 1, 0, 0)),
        ("run past", forged(&index(&[("a", 0, 5)]), 4, 1, 0, 0)),
        ("run past", forged(&index(&[("a", u64::MAX, 2)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("../a", 0, 1), ("a", 0, 1)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("/a", 0, 1)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("a", 0, 1), ("b\\..\\c", 0, 1)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("a", 0, 1), ("c:x", 0, 1)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("a", 0, 1), ("b/./c", 0, 1)]), 4, 1, 0, 0)),
        ("plain relative", forged(&index(&[("a", 0, 1), ("b\u{0}", 0, 1)]), 4, 1, 0, 0)),
        ("named twice", forged(&index(&[("a", 0, 1), ("A", 0, 1)]), 4, 1, 0, 0)),
        ("out of order", forged(&index(&[("b", 0, 1), ("a", 0, 1)]), 4, 1, 0, 0)),
        ("follow the last", forged(&trailing, 4, 1, 0, 0)),
        ("start scene", forged(&index(&[("b", 0, 1)]), 4, 1, 0, 0)),
        ("pack format 2", forged(&index(&[("a", 0, 4)]), 4, 2, 0, 0)),
        ("before its end", forged(&index(&[("a", 0, 4)]), 4, 1, 1_000_000, 0)),
        ("not inside", forged(&index(&[("a", 0, 4)]), 4, 1, -3, 0)),
        ("not inside", forged(&index(&[("a", 0, 4)]), 4, 1, 0, i64::MAX)),
        ("in the middle of a field", forged(&index(&[("a", 0, 4)])[..9], 4, 1, 0, 0)),
    ];
    for (why, bytes) in cases {
        match open(&dir, &bytes) {
            Err(e) => assert!(e.contains(why), "wanted '{why}', got: {e}"),
            Ok(p) => panic!("wanted '{why}', it opened: {:?}", p.map(|p| p.meta)),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_forged_save_folder_name_is_refused() {
    let dir = folder("game-name");
    for game in ["../../Windows", "C:\\Users", "a/b", ""] {
        let mut index = Vec::new();
        for t in ["n", game, "1", "a"] {
            text(&mut index, t);
        }
        index.extend_from_slice(&1u32.to_le_bytes());
        text(&mut index, "a");
        index.extend_from_slice(&[0; 20]);
        let err = open(&dir, &forged(&index, 4, 1, 0, 0)).unwrap_err();
        assert!(err.contains("save folder"), "{game}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keys_ignore_case_and_never_leave_the_root() {
    assert_eq!(key(Path::new("Sounds/../Scripts/./A.script")).as_deref(), Some("scripts/a.script"));
    assert_eq!(key(Path::new("a\\B.png")).as_deref(), Some("a/b.png"));
    for outside in ["..", "../a", "a/../..", "/a", "C:\\a", "\\\\server\\a", "", "."] {
        assert_eq!(key(Path::new(outside)), None, "{outside}");
    }
}

#[test]
fn crc32_is_the_standard_one() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
    // Eight at a time gives what one at a time gives, for every length and alignment.
    let bytes: Vec<u8> = (0..100u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let slow = |b: &[u8]| {
        !b.iter().fold(!0u32, |c, &x| {
            (0..8).fold(c ^ x as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })
        })
    };
    for start in 0..9 {
        for end in start..bytes.len() {
            assert_eq!(crc32(&bytes[start..end]), slow(&bytes[start..end]));
        }
    }
}

/// Copies this test program (a real Windows program) with `change` applied to its bytes.
#[cfg(windows)]
fn program(dir: &Path, change: impl Fn(&mut Vec<u8>)) -> PathBuf {
    let mut bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    change(&mut bytes);
    let path = dir.join("game.exe");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[cfg(windows)]
#[test]
fn a_program_is_plain_packed_signed_or_cut_off() {
    use super::pe;
    let dir = folder("exe");
    let layout = |b: &[u8]| pe::layout(&b[..4096]).unwrap();
    let plain = program(&dir, |_| {});
    assert!(super::find(&plain).unwrap().is_none(), "a program without a pack is plain");
    let with_pack = |b: &mut Vec<u8>| {
        let pack = packed(&folder("exe-files"), b"");
        b.extend_from_slice(&pack);
    };
    let found = super::find(&program(&dir, with_pack)).unwrap().expect("a pack at the end");
    assert_eq!(found.meta, meta());
    // signtool appends a certificate table and points the security directory at it.
    let signed = program(&dir, |b| {
        with_pack(b);
        let (at, size) = (b.len() as u32, 16u32);
        b.extend_from_slice(&[0x5a; 16]);
        let dirs = layout(b).optional + pe::at::DIRECTORIES + 8 * pe::DIR_SECURITY;
        b[dirs..dirs + 4].copy_from_slice(&at.to_le_bytes());
        b[dirs + 4..dirs + 8].copy_from_slice(&size.to_le_bytes());
    });
    assert_eq!(super::find(&signed).unwrap().expect("a pack before the signature").meta, meta());
    let cut = program(&dir, |b| {
        with_pack(b);
        b.truncate(b.len() - 10);
    });
    assert!(super::find(&cut).unwrap_err().contains("damaged or cut short"));
    let gui_without_pack = program(&dir, |b| {
        let at = layout(b).optional + pe::at::SUBSYSTEM;
        b[at..at + 2].copy_from_slice(&pe::SUBSYSTEM_GUI.to_le_bytes());
    });
    assert!(super::find(&gui_without_pack).unwrap_err().contains("no complete pack"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(dir.with_file_name(format!("lumel-pack-exe-files-{}", std::process::id())));
}
