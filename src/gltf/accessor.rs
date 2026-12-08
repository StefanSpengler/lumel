//! Accessors (glTF 2.0 §3.6.2): typed elements read out of a buffer view,
//! every component type, `normalized` integers, interleaved views
//! (`byteStride`), accessors without a view (all zeros) and sparse
//! accessors (§3.6.2.3). Every range is checked with whole-number maths
//! before a byte is read (§3.6.2.4's fit rule), counts are capped, and a
//! float that is NaN or infinite is an error (it would poison every pixel).

use super::data::Data;
use super::fields::{at, list, needed_index, needed_uint, object, string, uint};
use super::json::Json;
use std::collections::HashMap;
use std::rc::Rc;

/// The most elements one accessor may have.
pub const MAX_ELEMENTS: u64 = 1 << 24;

/// Component types (§3.6.2.2) by their glTF code.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Kind {
    fn of(code: u64) -> Option<Kind> {
        Some(match code {
            5120 => Kind::I8,
            5121 => Kind::U8,
            5122 => Kind::I16,
            5123 => Kind::U16,
            5125 => Kind::U32,
            5126 => Kind::F32,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Kind::I8 | Kind::U8 => 1,
            Kind::I16 | Kind::U16 => 2,
            Kind::U32 | Kind::F32 => 4,
        }
    }

    /// One component at `b` as a float; `normalized` integers map to 0..1 or
    /// -1..1 by the equations of §3.11 (`max(c / 127, -1)` and so on).
    fn read(self, b: &[u8], normalized: bool) -> f32 {
        match (self, normalized) {
            (Kind::I8, false) => b[0] as i8 as f32,
            (Kind::I8, true) => (b[0] as i8 as f32 / 127.0).max(-1.0),
            (Kind::U8, false) => b[0] as f32,
            (Kind::U8, true) => b[0] as f32 / 255.0,
            (Kind::I16, false) => i16::from_le_bytes([b[0], b[1]]) as f32,
            (Kind::I16, true) => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).max(-1.0),
            (Kind::U16, false) => u16::from_le_bytes([b[0], b[1]]) as f32,
            (Kind::U16, true) => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
            (Kind::U32, _) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            (Kind::F32, _) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
    }

    fn read_u32(self, b: &[u8]) -> u32 {
        match self {
            Kind::U8 => b[0] as u32,
            Kind::U16 => u16::from_le_bytes([b[0], b[1]]) as u32,
            _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
    }
}

/// Which component types an attribute allows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Allow {
    /// Floats only (POSITION and NORMAL in the core spec).
    Float,
    /// Floats, or normalized unsigned bytes and shorts (TEXCOORD_n, §3.7.2.1).
    FloatOrUnorm,
    /// Any type, normalized or not (KHR_mesh_quantization).
    Any,
}

/// One accessor's header, checked.
struct Header {
    kind: Kind,
    normalized: bool,
    count: usize,
    width: usize,
}

fn header(a: &Json, path: &str, widths: &[(&str, usize)]) -> Result<Header, String> {
    let code = needed_uint(a, "componentType", path)?;
    let kind = Kind::of(code).ok_or(format!("{}: {code} is not a glTF component type", at(path, "componentType")))?;
    let name = string(a, "type", path)?.ok_or(format!("{}: is missing", at(path, "type")))?;
    let Some(&(_, width)) = widths.iter().find(|(n, _)| *n == name) else {
        let names: Vec<&str> = widths.iter().map(|(n, _)| *n).collect();
        return Err(format!("{}: is {name}, here it must be {}", at(path, "type"), names.join(" or ")));
    };
    let count = needed_uint(a, "count", path)?;
    if count == 0 || count > MAX_ELEMENTS {
        return Err(format!("{}: {count} must be from 1 to {MAX_ELEMENTS}", at(path, "count")));
    }
    let normalized = super::fields::boolean(a, "normalized", path)?.unwrap_or(false);
    // §3.6.2.1: normalized MUST NOT be true for FLOAT or UNSIGNED_INT.
    if normalized && matches!(kind, Kind::F32 | Kind::U32) {
        return Err(format!("{}: can't be true for {code}", at(path, "normalized")));
    }
    Ok(Header { kind, normalized, count: count as usize, width })
}

/// The most numbers (floats) all of a model's vertex accessors may decode to
/// together: 256 MiB, room for about 8 million vertices with normals and UVs.
const MAX_NUMBERS: usize = 1 << 26;

/// Vertex accessors read through [`floats`], each decoded once however many
/// primitives and nodes use it, and all of them together under [`MAX_NUMBERS`].
pub struct Reads<'a> {
    root: &'a Json,
    data: &'a Data<'a>,
    done: HashMap<(usize, usize), Rc<Vec<f32>>>,
    numbers: usize,
}

impl<'a> Reads<'a> {
    pub fn new(root: &'a Json, data: &'a Data<'a>) -> Reads<'a> {
        Reads { root, data, done: HashMap::new(), numbers: 0 }
    }

    /// [`floats`] of accessor `a`, from the earlier read if there was one.
    pub fn get(&mut self, a: usize, widths: &[(&str, usize)], allow: Allow) -> Result<Rc<Vec<f32>>, String> {
        let key = (a, widths[0].1);
        if let Some(done) = self.done.get(&key) {
            return Ok(done.clone());
        }
        // Counted from `count` before decoding, so nothing past the cap is allocated.
        let count = list(self.root, "accessors")?[a].get("count").and_then(|c| match c {
            Json::Num(n) if *n >= 0.0 => Some(*n as usize),
            _ => None,
        });
        self.numbers = self.numbers.saturating_add(count.unwrap_or(0).saturating_mul(widths[0].1));
        if self.numbers > MAX_NUMBERS {
            return Err(format!("accessors[{a}]: reading it takes the model past {MAX_NUMBERS} vertex numbers"));
        }
        let values = Rc::new(floats(self.root, self.data, a, widths, allow)?.0);
        self.done.insert(key, values.clone());
        Ok(values)
    }
}

/// Reads accessor `index` as floats, `width` per element, for an attribute
/// of one of the `widths` types ("VEC3", 3) whose component types `allow` says.
pub fn floats(
    root: &Json,
    data: &Data,
    index: usize,
    widths: &[(&str, usize)],
    allow: Allow,
) -> Result<(Vec<f32>, usize), String> {
    let path = format!("accessors[{index}]");
    let a = &list(root, "accessors")?[index];
    let h = header(a, &path, widths)?;
    let ok = match allow {
        Allow::Float => h.kind == Kind::F32,
        Allow::FloatOrUnorm => h.kind == Kind::F32 || (h.normalized && matches!(h.kind, Kind::U8 | Kind::U16)),
        Allow::Any => true,
    };
    if !ok {
        return Err(format!(
            "{path}: this attribute can't use component type {:?} (normalized {})",
            h.kind, h.normalized
        ));
    }
    let mut out = vec![0.0f32; h.count * h.width];
    if let Some((bytes, stride)) = elements(a, data, &path, &h)? {
        let size = h.kind.size();
        for (e, element) in out.chunks_exact_mut(h.width).enumerate() {
            for (c, value) in element.iter_mut().enumerate() {
                let at = e * stride + c * size;
                *value = h.kind.read(&bytes[at..at + size], h.normalized);
            }
        }
    }
    if let Some(sparse) = object(a, "sparse", &path)? {
        let sparse_path = at(&path, "sparse");
        let (indices, values) = sparse_parts(data, sparse, &sparse_path, &h)?;
        let size = h.kind.size();
        for (k, &i) in indices.iter().enumerate() {
            for c in 0..h.width {
                let at = (k * h.width + c) * size;
                out[i as usize * h.width + c] = h.kind.read(&values[at..at + size], h.normalized);
            }
        }
    }
    if let Some(bad) = out.iter().position(|v| !v.is_finite()) {
        return Err(format!("{path}: element {} is not a finite number", bad / h.width));
    }
    Ok((out, h.width))
}

/// Reads accessor `index` as triangle indices (§3.7.2.1: SCALAR, unsigned
/// byte, short or int, not normalized, from a view without a stride).
pub fn indices(root: &Json, data: &Data, index: usize) -> Result<Vec<u32>, String> {
    let path = format!("accessors[{index}]");
    let a = &list(root, "accessors")?[index];
    let h = header(a, &path, &[("SCALAR", 1)])?;
    if !matches!(h.kind, Kind::U8 | Kind::U16 | Kind::U32) || h.normalized || object(a, "sparse", &path)?.is_some() {
        return Err(format!("{path}: indices must be unsigned bytes, shorts or ints, not normalized, not sparse"));
    }
    let Some((bytes, stride)) = elements(a, data, &path, &h)? else {
        return Err(format!("{path}: indices need a bufferView"));
    };
    if data.views[needed_uint(a, "bufferView", &path)? as usize].stride.is_some() {
        return Err(format!("{path}: the bufferView of indices must not have a byteStride"));
    }
    Ok((0..h.count).map(|e| h.kind.read_u32(&bytes[e * stride..])).collect())
}

/// The bytes from the accessor's first element on and its stride, or `None`
/// without a bufferView (all zeros), checked so every element fits (§3.6.2.4).
fn elements<'d>(a: &Json, data: &'d Data, path: &str, h: &Header) -> Result<Option<(&'d [u8], usize)>, String> {
    let Some(view) = super::fields::index(a, "bufferView", path, data.views.len(), "bufferView")? else {
        return Ok(None);
    };
    let size = h.kind.size();
    let offset = uint(a, "byteOffset", path)?.unwrap_or(0);
    let element = (size * h.width) as u64;
    let stride = data.views[view].stride.map_or(element, |s| s as u64);
    if offset % size as u64 != 0 || stride % size as u64 != 0 || stride < element {
        return Err(format!(
            "{path}: byteOffset {offset} and stride {stride} must be multiples of {size} and fit one element"
        ));
    }
    let length = data.views[view].length as u64;
    let needed = offset.checked_add(stride * (h.count as u64 - 1) + element);
    if needed.map_or(true, |n| n > length) {
        return Err(format!(
            "{path}: {} elements from byte {offset} don't fit in bufferView {view} ({length} bytes)",
            h.count
        ));
    }
    Ok(Some((&data.bytes(view)[offset as usize..], stride as usize)))
}

/// A sparse accessor's indices (strictly increasing, each below the count)
/// and its packed values.
fn sparse_parts<'d>(data: &'d Data, s: &Json, path: &str, h: &Header) -> Result<(Vec<u32>, &'d [u8]), String> {
    let count = needed_uint(s, "count", path)?;
    if count == 0 || count > h.count as u64 {
        return Err(format!("{}: {count} must be from 1 to the accessor's count {}", at(path, "count"), h.count));
    }
    let count = count as usize;
    let part = |key: &str| object(s, key, path)?.ok_or(format!("{}: is missing", at(path, key)));
    let (ip, vp) = (at(path, "indices"), at(path, "values"));
    let (i, v) = (part("indices")?, part("values")?);
    let range = |o: &Json, p: &str, bytes: usize| -> Result<&'d [u8], String> {
        let view = needed_index(o, "bufferView", p, data.views.len(), "bufferView")?;
        let offset = uint(o, "byteOffset", p)?.unwrap_or(0);
        let all = data.bytes(view);
        let end = offset.checked_add(bytes as u64).filter(|&e| e <= all.len() as u64);
        end.map(|e| &all[offset as usize..e as usize])
            .ok_or(format!("{p}: {bytes} bytes from {offset} don't fit in bufferView {view}"))
    };
    let code = needed_uint(i, "componentType", &ip)?;
    let kind = Kind::of(code).filter(|k| matches!(k, Kind::U8 | Kind::U16 | Kind::U32));
    let kind = kind.ok_or(format!("{}: {code} must be an unsigned byte, short or int", at(&ip, "componentType")))?;
    let index_bytes = range(i, &ip, count * kind.size())?;
    let indices: Vec<u32> = (0..count).map(|k| kind.read_u32(&index_bytes[k * kind.size()..])).collect();
    for (k, pair) in indices.windows(2).enumerate() {
        if pair[1] <= pair[0] {
            return Err(format!("{ip}: index {} ({}) is not above the one before it", k + 1, pair[1]));
        }
    }
    if let Some(&last) = indices.last().filter(|&&l| l as usize >= h.count) {
        return Err(format!("{ip}: index {last} is past the accessor's {} elements", h.count));
    }
    let values = range(v, &vp, count * h.width * h.kind.size())?;
    Ok((indices, values))
}
