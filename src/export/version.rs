//! The version resource (`RT_VERSION`): what Explorer's Details tab and
//! installers read. A `VS_VERSIONINFO` tree after Microsoft's
//! "VS_VERSIONINFO structure" page: each node is a length, a value length,
//! a type (0 binary, 1 text), its key in UTF-16, then its value and its
//! children, each starting on a 4-byte boundary. Strings are in US English
//! (040904B0: language 0x0409, Unicode code page 1200).

use super::resources::{Id, Resource, LANGUAGE, RT_VERSION};

/// A version as the four numbers Windows keeps ("1.2" is 1.2.0.0).
pub fn numbers(version: &str) -> Result<[u16; 4], String> {
    let parts: Vec<&str> = version.split('.').collect();
    let bad = || format!("--version needs 1 to 4 numbers from 0 to 65535 joined by dots, like 1.2.0, got '{version}'");
    if parts.len() > 4 {
        return Err(bad());
    }
    let mut out = [0u16; 4];
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        out[i] = part.parse().map_err(|_| bad())?;
    }
    Ok(out)
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
}

fn pad4(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

/// One node: `value` is (bytes, length as wValueLength counts it, is text).
fn node(key: &str, value: Option<(Vec<u8>, usize, bool)>, children: &[Vec<u8>]) -> Vec<u8> {
    let (bytes, value_len, text) = value.unwrap_or((Vec::new(), 0, true));
    let mut out = vec![0, 0];
    out.extend_from_slice(&(value_len as u16).to_le_bytes());
    out.extend_from_slice(&(text as u16).to_le_bytes());
    out.extend_from_slice(&utf16z(key));
    pad4(&mut out);
    out.extend_from_slice(&bytes);
    for child in children {
        pad4(&mut out);
        out.extend_from_slice(child);
    }
    // The length counts no padding after the node's last byte.
    let len = out.len() as u16;
    out[..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn string(key: &str, value: &str) -> Vec<u8> {
    let bytes = utf16z(value);
    let chars = bytes.len() / 2;
    node(key, Some((bytes, chars, true)), &[])
}

/// The version resource of a game called `name`, file `file`, at `version` (if given).
pub fn resource(name: &str, version: Option<&str>, file: &str) -> Result<Resource, String> {
    let [a, b, c, d] = version.map(numbers).transpose()?.unwrap_or([0; 4]);
    let (high, low) = (((a as u32) << 16) | b as u32, ((c as u32) << 16) | d as u32);
    let mut fixed = Vec::with_capacity(52);
    // Signature, struct version 1.0, file and product version, flags mask,
    // flags, VOS_NT_WINDOWS32, VFT_APP, no subtype, no date.
    for v in [0xFEEF_04BD, 0x0001_0000, high, low, high, low, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0] {
        fixed.extend_from_slice(&u32::to_le_bytes(v));
    }
    let mut strings = vec![string("FileDescription", name), string("ProductName", name), string("InternalName", name)];
    strings.push(string("OriginalFilename", file));
    if let Some(v) = version {
        strings.push(string("FileVersion", v));
        strings.push(string("ProductVersion", v));
    }
    let table = node("040904B0", None, &strings);
    let string_info = node("StringFileInfo", None, &[table]);
    let translation = [0x0409u16, 1200].iter().flat_map(|v| v.to_le_bytes()).collect();
    let var_info = node("VarFileInfo", None, &[node("Translation", Some((translation, 4, false)), &[])]);
    let root = node("VS_VERSION_INFO", Some((fixed, 52, false)), &[string_info, var_info]);
    Ok(Resource { kind: Id::Num(RT_VERSION), name: Id::Num(1), lang: LANGUAGE, data: root })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_one_to_four_small_numbers() {
        assert_eq!(numbers("1.2.3").unwrap(), [1, 2, 3, 0]);
        assert_eq!(numbers("7").unwrap(), [7, 0, 0, 0]);
        assert_eq!(numbers("65535.0.0.1").unwrap(), [65535, 0, 0, 1]);
        for bad in ["", "1..2", "1.2.3.4.5", "v1", "1.65536", "-1", "1.2 beta"] {
            assert!(numbers(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn nodes_are_aligned_and_their_lengths_skip_the_padding() {
        let s = string("A", "xy");
        // 6 header bytes + "A\0" (4) = 10, padded to 12, then "xy\0" (6) = 18.
        assert_eq!(s.len(), 18);
        assert_eq!(&s[..6], &[18, 0, 3, 0, 1, 0]);
        let r = resource("Coin Hunt", Some("1.2.0"), "coin.exe").unwrap();
        assert_eq!(u16::from_le_bytes([r.data[0], r.data[1]]) as usize, r.data.len());
        // VS_FIXEDFILEINFO starts after the key, on a 4-byte boundary: 6 + 32 bytes of key = 38, so 40.
        assert_eq!(&r.data[40..44], &0xFEEF_04BDu32.to_le_bytes());
        assert_eq!(&r.data[48..52], &((1u32 << 16) | 2).to_le_bytes(), "1.2 in the high half");
    }
}
