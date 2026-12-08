//! The binary glTF container (.glb, glTF 2.0 §4.4): a 12-byte header, a
//! JSON chunk, then an optional BIN chunk; chunks of other types are
//! skipped, as the spec asks. Every length is checked against the file
//! before it is used, and errors name the byte offset.

const MAGIC: u32 = 0x4654_6C67; // "glTF"
const JSON: u32 = 0x4E4F_534A; // "JSON"
const BIN: u32 = 0x004E_4942; // "BIN\0"

/// Whether `bytes` start like a .glb file (the magic word).
pub fn is_glb(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && word(bytes, 0) == MAGIC
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

/// The JSON chunk and the BIN chunk (if any) of a .glb file.
pub fn split(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), String> {
    if bytes.len() < 12 || !is_glb(bytes) {
        return Err("GLB byte 0: not a .glb file (it must start with 'glTF' and a 12-byte header)".into());
    }
    let (version, length) = (word(bytes, 4), word(bytes, 8) as usize);
    if version != 2 {
        return Err(format!("GLB byte 4: version {version}; only glTF 2 is supported"));
    }
    if length != bytes.len() {
        return Err(format!("GLB byte 8: the header says {length} bytes but the file has {}", bytes.len()));
    }
    let (mut json, mut bin) = (None, None);
    let mut at = 12;
    while at < length {
        if length - at < 8 {
            return Err(format!("GLB byte {at}: a chunk header is cut off"));
        }
        let (size, kind) = (word(bytes, at) as usize, word(bytes, at + 4));
        let start = at + 8;
        if size > length - start {
            return Err(format!("GLB byte {at}: a chunk of {size} bytes runs past the end of the file"));
        }
        // §4.4.3: each chunk starts and ends on a 4-byte boundary.
        if size % 4 != 0 {
            return Err(format!("GLB byte {at}: a chunk of {size} bytes is not padded to 4 bytes"));
        }
        let data = &bytes[start..start + size];
        match (kind, json.is_none()) {
            (JSON, true) if at == 12 => json = Some(data),
            (_, true) => return Err(format!("GLB byte {at}: the first chunk must be the JSON chunk")),
            (JSON, false) => return Err(format!("GLB byte {at}: a second JSON chunk")),
            (BIN, false) if bin.is_none() => bin = Some(data),
            (BIN, false) => return Err(format!("GLB byte {at}: a second BIN chunk")),
            _ => {} // unknown chunk types are skipped (§4.4.3.1)
        }
        at = start + size;
    }
    let json = json.ok_or("GLB byte 12: there is no JSON chunk")?;
    Ok((json, bin))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn glb(chunks: &[(u32, &[u8])]) -> Vec<u8> {
        let body: Vec<u8> = chunks
            .iter()
            .flat_map(|(kind, data)| {
                let mut c = (data.len() as u32).to_le_bytes().to_vec();
                c.extend_from_slice(&kind.to_le_bytes());
                c.extend_from_slice(data);
                c
            })
            .collect();
        let mut out = MAGIC.to_le_bytes().to_vec();
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(12 + body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn splits_json_and_bin_and_skips_unknown_chunks() {
        let file = glb(&[(JSON, b"{}  "), (0x1234, b"skip"), (BIN, &[1, 2, 3, 4])]);
        assert_eq!(split(&file).unwrap(), (&b"{}  "[..], Some(&[1u8, 2, 3, 4][..])));
        assert_eq!(split(&glb(&[(JSON, b"{}  ")])).unwrap().1, None);
    }

    #[test]
    fn broken_containers_say_where() {
        let good = glb(&[(JSON, b"{}  "), (BIN, &[0; 8])]);
        let mut short = good.clone();
        short.truncate(30);
        let mut big = good.clone();
        big[24..28].copy_from_slice(&1000u32.to_le_bytes());
        let mut v1 = good.clone();
        v1[4] = 1;
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (b"glTF".to_vec(), "GLB byte 0: not a .glb"),
            (v1, "GLB byte 4: version 1"),
            (short, "GLB byte 8: the header says 40 bytes but the file has 30"),
            (big, "GLB byte 24: a chunk of 1000 bytes runs past"),
            (glb(&[(BIN, &[0; 4])]), "GLB byte 12: the first chunk must be the JSON chunk"),
            (glb(&[(JSON, b"{} ")]), "not padded to 4 bytes"),
            (glb(&[(JSON, b"{}  "), (BIN, &[0; 4]), (BIN, &[0; 4])]), "GLB byte 36: a second BIN chunk"),
            (glb(&[]), "GLB byte 12: there is no JSON chunk"),
        ];
        for (file, wanted) in cases {
            let err = split(&file).unwrap_err();
            assert!(err.contains(wanted), "{err} (wanted {wanted})");
        }
    }
}
