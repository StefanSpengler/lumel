//! Buffers and buffer views (glTF 2.0 §3.6.1): the bytes every accessor
//! and embedded image reads. A buffer comes from the .glb's BIN chunk (the
//! first buffer, without a `uri`), a `data:` URI (base64), or a file next to
//! the model (a relative URI, percent-decoded, §3.2). Files are read only up
//! to the declared `byteLength`, which is capped, so a hostile file can't make
//! the loader read or hold more than [`MAX_BUFFER`] per buffer or
//! [`MAX_BUFFER_TOTAL`] for all of them.

use super::fields::{list, needed_index, needed_uint, string, uint};
use super::json::Json;
use std::borrow::Cow;
use std::path::Path;

/// The largest buffer or external image read, in bytes.
pub const MAX_BUFFER: u64 = 512 << 20;
/// The most bytes all of a model's buffers may hold together.
pub const MAX_BUFFER_TOTAL: u64 = 1 << 30;

/// A view: a byte range of one buffer, and its stride for vertex data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub buffer: usize,
    pub offset: usize,
    pub length: usize,
    /// `byteStride`: bytes from one element to the next, if the view sets it.
    pub stride: Option<usize>,
}

/// Every buffer's bytes and every view, checked against each other.
pub struct Data<'a> {
    pub buffers: Vec<Cow<'a, [u8]>>,
    pub views: Vec<View>,
}

impl Data<'_> {
    /// The bytes of view `v` (checked in range when loaded).
    pub fn bytes(&self, v: usize) -> &[u8] {
        let view = &self.views[v];
        &self.buffers[view.buffer][view.offset..view.offset + view.length]
    }
}

/// Reads the `buffers` and `bufferViews` of `root`. `bin` is the .glb's BIN
/// chunk, `dir` the folder external files are relative to (`None`: refuse them).
pub fn load<'a>(root: &Json, bin: Option<&'a [u8]>, dir: Option<&Path>) -> Result<Data<'a>, String> {
    // Every length is checked, and their sum, before any buffer is read.
    let mut total = 0u64;
    for (i, b) in list(root, "buffers")?.iter().enumerate() {
        let path = format!("buffers[{i}]");
        let length = needed_uint(b, "byteLength", &path)?;
        if length == 0 || length > MAX_BUFFER {
            return Err(format!("{path}.byteLength: {length} must be from 1 to {MAX_BUFFER}"));
        }
        total += length;
        if total > MAX_BUFFER_TOTAL {
            return Err(format!(
                "{path}: all buffers together are more than the {MAX_BUFFER_TOTAL} bytes a model may have"
            ));
        }
    }
    let mut buffers = Vec::new();
    for (i, b) in list(root, "buffers")?.iter().enumerate() {
        let path = format!("buffers[{i}]");
        let length = needed_uint(b, "byteLength", &path)? as usize;
        let bytes: Cow<[u8]> = match (string(b, "uri", &path)?, bin) {
            (Some(uri), _) => Cow::Owned(uri_bytes(uri, dir, &path, length as u64)?),
            // §4.4.3.2: only the first buffer may be the BIN chunk, which may be up to 3 bytes longer (padding).
            (None, Some(bin)) if i == 0 => Cow::Borrowed(bin),
            (None, _) => {
                return Err(format!("{path}: has no uri and is not the first buffer of a .glb with a BIN chunk"))
            }
        };
        if bytes.len() < length {
            return Err(format!("{path}: says {length} bytes but only {} are there", bytes.len()));
        }
        buffers.push(match bytes {
            Cow::Borrowed(b) => Cow::Borrowed(&b[..length]),
            Cow::Owned(mut b) => {
                b.truncate(length);
                Cow::Owned(b)
            }
        });
    }
    let mut views = Vec::new();
    for (i, v) in list(root, "bufferViews")?.iter().enumerate() {
        let path = format!("bufferViews[{i}]");
        let buffer = needed_index(v, "buffer", &path, buffers.len(), "buffer")?;
        let offset = uint(v, "byteOffset", &path)?.unwrap_or(0);
        let length = needed_uint(v, "byteLength", &path)?;
        let size = buffers[buffer].len() as u64;
        if length == 0 || offset.checked_add(length).map_or(true, |end| end > size) {
            return Err(format!(
                "{path}: bytes {offset} to {offset}+{length} are not inside buffer {buffer} ({size} bytes)"
            ));
        }
        // §3.6.1.2 (bufferView.byteStride): 4 to 252, a multiple of 4.
        let stride = uint(v, "byteStride", &path)?;
        if let Some(s) = stride.filter(|&s| !(4..=252).contains(&s) || s % 4 != 0) {
            return Err(format!("{path}.byteStride: {s} must be a multiple of 4 from 4 to 252"));
        }
        let (offset, length, stride) = (offset as usize, length as usize, stride.map(|s| s as usize));
        views.push(View { buffer, offset, length, stride });
    }
    Ok(Data { buffers, views })
}

/// The separate files a model's buffers and images name (decoded, relative
/// to the model), in the order the file lists them; `data:` URIs are inside it.
pub fn files(root: &Json) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for kind in ["buffers", "images"] {
        for (i, item) in list(root, kind)?.iter().enumerate() {
            let path = format!("{kind}[{i}]");
            let Some(uri) = string(item, "uri", &path)?.filter(|u| !u.starts_with("data:")) else { continue };
            let name = percent_decoded(uri).ok_or(format!("{path}.uri: bad %-escape in '{uri}'"))?;
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    Ok(out)
}

/// The bytes a URI names: a `data:` URI's base64, or the first `limit`
/// bytes of a file relative to `dir`.
pub fn uri_bytes(uri: &str, dir: Option<&Path>, path: &str, limit: u64) -> Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest.split_once(";base64,").ok_or(format!("{path}.uri: a data URI must be base64"))?;
        return base64(data).map_err(|e| format!("{path}.uri: {e}"));
    }
    let name = percent_decoded(uri).ok_or(format!("{path}.uri: bad %-escape in '{uri}'"))?;
    let scheme = name.split_once(':').is_some_and(|(s, _)| !s.contains(['/', '\\']));
    if scheme || name.starts_with(['/', '\\']) {
        return Err(format!("{path}.uri: '{uri}' must be a file path relative to the model"));
    }
    let dir =
        dir.ok_or(format!("{path}.uri: '{uri}' is a separate file, which a .glb read from memory can't reach"))?;
    let file = dir.join(&name);
    let cant = |e: std::io::Error| format!("{path}.uri: can't read {}: {e}", file.display());
    crate::assets::read_at_most(&file, limit.min(MAX_BUFFER)).map_err(cant)
}

/// RFC 3986 percent-decoding of a URI path (`%20` is a space).
fn percent_decoded(uri: &str) -> Option<String> {
    let (bytes, mut out, mut i) = (uri.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok().filter(|_| hex.bytes().all(|b| b.is_ascii_hexdigit()))?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Standard base64 (RFC 4648 §4), `=` padding optional.
pub fn base64(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut acc, mut bits) = (0u32, 0);
    for (i, c) in text.bytes().enumerate() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(format!("base64 character {i} ('{}') is not base64", c.escape_ascii())),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if bits >= 6 {
        return Err("base64 ends with a stray character".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::json::parse;
    use super::*;

    #[test]
    fn a_models_separate_files_are_listed_once() {
        let root = parse(
            br#"{"buffers":[{"byteLength":4,"uri":"a%20b.bin"},{"byteLength":4,"uri":"data:,;base64,AAAA"}],
                "images":[{"uri":"tex/c.png"},{"uri":"a%20b.bin"},{"bufferView":0}]}"#,
        )
        .unwrap();
        assert_eq!(files(&root).unwrap(), ["a b.bin", "tex/c.png"]);
    }

    #[test]
    fn base64_and_percent_escapes_decode() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64("").unwrap(), b"");
        assert!(base64("aGV*").unwrap_err().contains("character 3"));
        assert!(base64("aGVsb").unwrap_err().contains("stray"));
        assert_eq!(percent_decoded("my%20model%2Bx.bin").as_deref(), Some("my model+x.bin"));
        assert_eq!(percent_decoded("bad%2"), None);
        assert_eq!(percent_decoded("bad%+1"), None);
    }

    #[test]
    fn views_must_stay_inside_their_buffer() {
        let data = |views: &str| {
            let text = format!(
                r#"{{"buffers":[{{"byteLength":8,"uri":"data:,;base64,AAAAAAAAAAA="}}],"bufferViews":[{views}]}}"#
            );
            load(&parse(text.as_bytes()).unwrap(), None, None).map(|d| d.views)
        };
        assert_eq!(data(r#"{"buffer":0,"byteOffset":4,"byteLength":4,"byteStride":4}"#).unwrap()[0].stride, Some(4));
        let err = data(r#"{"buffer":0,"byteOffset":4,"byteLength":5}"#).unwrap_err();
        assert!(err.contains("bufferViews[0]: bytes 4 to 4+5 are not inside buffer 0 (8 bytes)"), "{err}");
        let huge = data(r#"{"buffer":0,"byteOffset":18446744073709551615,"byteLength":1}"#).unwrap_err();
        assert!(huge.contains("must be a whole number") || huge.contains("not inside"), "{huge}");
        assert!(data(r#"{"buffer":0,"byteLength":4,"byteStride":6}"#).unwrap_err().contains("multiple of 4"));
        assert!(data(r#"{"buffer":1,"byteLength":4}"#).unwrap_err().contains("buffer 1 is not there"));
    }

    #[test]
    fn buffers_check_their_length_and_where_they_come_from() {
        let buffers = |json: &str, bin: Option<&[u8]>| load(&parse(json.as_bytes()).unwrap(), bin, None).map(|_| ());
        assert!(buffers(r#"{"buffers":[{"byteLength":9,"uri":"data:,;base64,AAAA"}]}"#, None)
            .unwrap_err()
            .contains("says 9 bytes but only 3"));
        assert!(buffers(r#"{"buffers":[{"byteLength":0}]}"#, Some(&[0; 4])).unwrap_err().contains("from 1 to"));
        assert!(buffers(r#"{"buffers":[{"byteLength":99999999999}]}"#, None).unwrap_err().contains("from 1 to"));
        assert!(buffers(r#"{"buffers":[{"byteLength":4}]}"#, None).unwrap_err().contains("has no uri"));
        assert!(buffers(r#"{"buffers":[{"byteLength":4}]}"#, Some(&[0; 7])).is_ok(), "the BIN chunk may be padded");
        for uri in ["http://x/a.bin", "/etc/a.bin", "C:/a.bin", "\\\\server\\a"] {
            let json = format!(r#"{{"buffers":[{{"byteLength":4,"uri":"{}"}}]}}"#, uri.replace('\\', "\\\\"));
            assert!(buffers(&json, None).unwrap_err().contains("relative to the model"), "{uri}");
        }
        let json = r#"{"buffers":[{"byteLength":4,"uri":"a.bin"}]}"#;
        assert!(buffers(json, None).unwrap_err().contains("read from memory"));
    }
}
