//! A tiny glTF writer for tests: builds the JSON and one binary buffer piece
//! by piece, then writes a .glb, or a .gltf with the buffer as a base64 data
//! URI or a separate .bin. Fields are written as JSON fragments, so a test
//! can put anything (even something broken) into any object.

/// A model being written.
#[derive(Clone, Default)]
pub struct Writer {
    pub bin: Vec<u8>,
    pub views: Vec<String>,
    pub accessors: Vec<String>,
    pub meshes: Vec<String>,
    pub nodes: Vec<String>,
    pub materials: Vec<String>,
    pub textures: Vec<String>,
    pub images: Vec<String>,
    pub samplers: Vec<String>,
    /// Root nodes of scene 0 (when empty: every node is listed in no scene).
    pub roots: Vec<usize>,
    /// Extra top-level fields, as `"key": value` fragments.
    pub extra: Vec<String>,
}

/// Floats as little-endian bytes.
pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Writer {
    /// Appends `bytes` to the buffer (4-byte aligned) as a new view; its index.
    pub fn view(&mut self, bytes: &[u8], stride: Option<usize>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let stride = stride.map_or(String::new(), |s| format!(r#","byteStride":{s}"#));
        let (offset, length) = (self.bin.len(), bytes.len());
        self.views.push(format!(r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{length}{stride}}}"#));
        self.bin.extend_from_slice(bytes);
        self.views.len() - 1
    }

    /// An accessor written as given (`fields` without braces); its index.
    pub fn accessor(&mut self, fields: &str) -> usize {
        self.accessors.push(format!("{{{fields}}}"));
        self.accessors.len() - 1
    }

    /// Floats in a view of their own, as an accessor of `kind` ("VEC3").
    pub fn floats(&mut self, values: &[f32], kind: &str) -> usize {
        let width = match kind {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "MAT4" => 16,
            _ => 4,
        };
        let view = self.view(&f32_bytes(values), None);
        let count = values.len() / width;
        self.accessor(&format!(r#""bufferView":{view},"componentType":5126,"count":{count},"type":"{kind}""#))
    }

    /// Triangle indices as unsigned shorts.
    pub fn indices(&mut self, values: &[u16]) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, None);
        let count = values.len();
        self.accessor(&format!(r#""bufferView":{view},"componentType":5123,"count":{count},"type":"SCALAR""#))
    }

    pub fn mesh(&mut self, primitives: &[String]) -> usize {
        self.meshes.push(format!(r#"{{"primitives":[{}]}}"#, primitives.join(",")));
        self.meshes.len() - 1
    }

    pub fn node(&mut self, fields: &str) -> usize {
        self.nodes.push(format!("{{{fields}}}"));
        self.nodes.len() - 1
    }

    pub fn material(&mut self, fields: &str) -> usize {
        self.materials.push(format!("{{{fields}}}"));
        self.materials.len() - 1
    }

    /// A PNG image in the buffer and a texture showing it; the texture's index.
    pub fn png_texture(&mut self, png: &[u8]) -> usize {
        let view = self.view(png, None);
        self.images.push(format!(r#"{{"bufferView":{view},"mimeType":"image/png"}}"#));
        let image = self.images.len() - 1;
        self.textures.push(format!(r#"{{"source":{image}}}"#));
        self.textures.len() - 1
    }

    /// The JSON, the buffer at `uri` (none: the .glb's BIN chunk).
    pub fn json(&self, uri: Option<&str>) -> String {
        let array = |key: &str, items: &[String]| match items.is_empty() {
            true => String::new(),
            false => format!(r#","{key}":[{}]"#, items.join(",")),
        };
        let uri = uri.map_or(String::new(), |u| format!(r#","uri":"{u}""#));
        let buffer = format!(r#","buffers":[{{"byteLength":{}{uri}}}]"#, self.bin.len().max(4));
        let roots: Vec<String> = self.roots.iter().map(|r| r.to_string()).collect();
        let scenes = match roots.is_empty() {
            true => String::new(),
            false => format!(r#","scene":0,"scenes":[{{"nodes":[{}]}}]"#, roots.join(",")),
        };
        let extra: String = self.extra.iter().map(|e| format!(",{e}")).collect();
        format!(
            r#"{{"asset":{{"version":"2.0"}}{buffer}{}{}{}{}{}{}{}{}{}{scenes}{extra}}}"#,
            array("bufferViews", &self.views),
            array("accessors", &self.accessors),
            array("meshes", &self.meshes),
            array("nodes", &self.nodes),
            array("materials", &self.materials),
            array("textures", &self.textures),
            array("images", &self.images),
            array("samplers", &self.samplers),
            ""
        )
    }

    /// The buffer, padded to at least 4 bytes and a multiple of 4.
    fn padded_bin(&self) -> Vec<u8> {
        let mut bin = self.bin.clone();
        bin.resize(bin.len().max(4).next_multiple_of(4), 0);
        bin
    }

    /// A .glb file: header, JSON chunk (space padded), BIN chunk.
    pub fn glb(&self) -> Vec<u8> {
        let mut json = self.json(None).into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let bin = self.padded_bin();
        let mut out = b"glTF".to_vec();
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
        for (kind, data) in [(b"JSON", &json), (b"BIN\0", &bin)] {
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
        }
        out
    }

    /// A .gltf file with the buffer inside as a base64 data URI.
    pub fn gltf_embedded(&self) -> Vec<u8> {
        let uri = format!("data:application/octet-stream;base64,{}", base64(&self.padded_bin()));
        self.json(Some(&uri)).into_bytes()
    }
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for k in 0..4 {
            out.push(match k <= chunk.len() {
                true => ABC[(n >> (18 - 6 * k) & 63) as usize] as char,
                false => '=',
            });
        }
    }
    out
}

/// A unit cube's 24 corners (4 per face, centred on the origin, side 1), its
/// normals, UVs and 36 indices, faces wound counter-clockwise from outside.
pub fn cube() -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<u16>) {
    let (mut p, mut n, mut uv, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    for (normal, right, up) in faces {
        let base = (p.len() / 3) as u16;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            for k in 0..3 {
                p.push(0.5 * (normal[k] + su * right[k] + sv * up[k]));
            }
            n.extend_from_slice(&normal);
            uv.extend_from_slice(&[(su + 1.0) / 2.0, (1.0 - sv) / 2.0]);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (p, n, uv, idx)
}
