//! Reading a SPIR-V module for what the pipeline around it must match: its
//! stage, the descriptors it binds (binding, kind, array size), its vertex
//! inputs by HLSL semantic, and a compute shader's group size. The module is
//! compiled with `-fspv-reflect`, which names each input's semantic; those
//! names (and the Google extensions carrying them) are taken out again here,
//! so the driver never needs `VK_GOOGLE_hlsl_functionality1`.

use crate::sys::vulkan::*;

/// One descriptor the module uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub binding: u32,
    /// `DESCRIPTOR_*` (constant buffers come out as uniform buffers).
    pub kind: u32,
    pub count: u32,
}

#[derive(Debug, Default)]
pub struct Reflected {
    /// The module without the semantic names.
    pub words: Vec<u32>,
    /// `STAGE_VERTEX`, `STAGE_FRAGMENT` or `STAGE_COMPUTE`.
    pub stage: u32,
    pub bindings: Vec<Binding>,
    /// Vertex inputs: semantic (upper case, a trailing 0 dropped) and location.
    pub inputs: Vec<(String, u32)>,
    pub local_size: [u32; 3],
}

impl Reflected {
    /// The location of vertex input `semantic` (`POSITION`, `TEXCOORD`, ...).
    pub fn location(&self, semantic: &str) -> Option<u32> {
        self.inputs.iter().find(|(s, _)| s == semantic).map(|i| i.1)
    }
}

const OP_EXTENSION: u32 = 10;
const OP_ENTRY_POINT: u32 = 15;
const OP_EXECUTION_MODE: u32 = 16;
const OP_TYPE_IMAGE: u32 = 25;
const OP_TYPE_SAMPLER: u32 = 26;
const OP_TYPE_SAMPLED_IMAGE: u32 = 27;
const OP_TYPE_ARRAY: u32 = 28;
const OP_TYPE_RUNTIME_ARRAY: u32 = 29;
const OP_TYPE_STRUCT: u32 = 30;
const OP_TYPE_POINTER: u32 = 32;
const OP_CONSTANT: u32 = 43;
const OP_VARIABLE: u32 = 59;
const OP_DECORATE: u32 = 71;
const OP_DECORATE_ID: u32 = 332;
const OP_DECORATE_STRING: u32 = 5632;
const OP_MEMBER_DECORATE_STRING: u32 = 5633;
const OP_TYPE_ACCELERATION_STRUCTURE: u32 = 5341;
const DECORATION_LOCATION: u32 = 30;
const DECORATION_BINDING: u32 = 33;
const DECORATION_USER_SEMANTIC: u32 = 5635;
const MODE_LOCAL_SIZE: u32 = 17;
const STORAGE_INPUT: u32 = 1;
const STORAGE_UNIFORM: u32 = 2;
const STORAGE_STORAGE_BUFFER: u32 = 12;
const DIM_BUFFER: u32 = 5;

/// A literal string's text (NUL-terminated, packed little-endian into words).
fn string(words: &[u32]) -> String {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take_while(|&b| b != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[derive(Clone, Copy)]
enum Type {
    Image {
        dim: u32,
        sampled: u32,
    },
    Sampler,
    SampledImage,
    Array(u32, u32),
    Runtime(u32),
    Struct,
    /// To the type of this id.
    Pointer(u32),
    Structure,
}

pub fn reflect(words: &[u32]) -> Result<Reflected, String> {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return Err("not SPIR-V".into());
    }
    let bound = words[3] as usize;
    let mut types: Vec<Option<Type>> = vec![None; bound];
    let mut constants = vec![0u32; bound];
    let mut bindings = vec![None::<u32>; bound];
    let mut locations = vec![None::<u32>; bound];
    let mut semantics: Vec<Option<String>> = vec![None; bound];
    let mut variables: Vec<(u32, u32, u32)> = Vec::new(); // (type, id, storage)
    let mut out = Reflected { words: words[..5].to_vec(), ..Default::default() };
    let mut at = 5;
    while at < words.len() {
        let (count, op) = ((words[at] >> 16) as usize, words[at] & 0xffff);
        if count == 0 || at + count > words.len() {
            return Err(format!("a broken instruction at word {at}"));
        }
        let i = &words[at..at + count];
        let id = |k: usize| i.get(k).copied().unwrap_or(0) as usize;
        let mut keep = true;
        match op {
            OP_EXTENSION if string(&i[1..]).starts_with("SPV_GOOGLE_") => keep = false,
            OP_DECORATE_STRING | OP_MEMBER_DECORATE_STRING => {
                if op == OP_DECORATE_STRING && i.get(2) == Some(&DECORATION_USER_SEMANTIC) && id(1) < bound {
                    semantics[id(1)] = Some(string(&i[3..]));
                }
                keep = false;
            }
            OP_DECORATE_ID if i.get(2) == Some(&5634) => keep = false, // HlslCounterBufferGOOGLE
            OP_ENTRY_POINT => {
                out.stage = match i[1] {
                    0 => STAGE_VERTEX,
                    4 => STAGE_FRAGMENT,
                    5 => STAGE_COMPUTE,
                    m => return Err(format!("execution model {m} isn't drawn here")),
                }
            }
            OP_EXECUTION_MODE if i.get(2) == Some(&MODE_LOCAL_SIZE) && count >= 6 => {
                out.local_size = [i[3], i[4], i[5]];
            }
            OP_DECORATE if id(1) < bound => match i.get(2) {
                Some(&DECORATION_BINDING) => bindings[id(1)] = i.get(3).copied(),
                Some(&DECORATION_LOCATION) => locations[id(1)] = i.get(3).copied(),
                _ => {}
            },
            OP_TYPE_IMAGE if id(1) < bound => types[id(1)] = Some(Type::Image { dim: i[3], sampled: i[7] }),
            OP_TYPE_SAMPLER if id(1) < bound => types[id(1)] = Some(Type::Sampler),
            OP_TYPE_SAMPLED_IMAGE if id(1) < bound => types[id(1)] = Some(Type::SampledImage),
            OP_TYPE_ARRAY if id(1) < bound => types[id(1)] = Some(Type::Array(i[2], i[3])),
            OP_TYPE_RUNTIME_ARRAY if id(1) < bound => types[id(1)] = Some(Type::Runtime(i[2])),
            OP_TYPE_STRUCT if id(1) < bound => types[id(1)] = Some(Type::Struct),
            OP_TYPE_POINTER if id(1) < bound => types[id(1)] = Some(Type::Pointer(i[3])),
            OP_TYPE_ACCELERATION_STRUCTURE if id(1) < bound => types[id(1)] = Some(Type::Structure),
            OP_CONSTANT if id(2) < bound && count >= 4 => constants[id(2)] = i[3],
            OP_VARIABLE if count >= 4 => variables.push((i[1], i[2], i[3])),
            _ => {}
        }
        if keep {
            out.words.extend_from_slice(i);
        }
        at += count;
    }
    let get = |t: u32| types.get(t as usize).copied().flatten();
    for (ty, id, storage) in variables {
        let id = id as usize;
        if storage == STORAGE_INPUT {
            if let (Some(s), Some(l)) = (&semantics[id], locations[id]) {
                let mut s = s.to_uppercase();
                if s.len() > 1 && s.ends_with('0') && !s.ends_with("00") {
                    s.pop();
                }
                out.inputs.push((s, l));
            }
            continue;
        }
        let Some(binding) = bindings[id] else { continue };
        let Some(Type::Pointer(mut t)) = get(ty) else { continue };
        let mut count = 1;
        loop {
            match get(t) {
                Some(Type::Array(e, len)) => {
                    count *= constants[len as usize].max(1);
                    t = e;
                }
                Some(Type::Runtime(e)) => t = e,
                _ => break,
            }
        }
        let kind = match get(t) {
            Some(Type::Image { dim: DIM_BUFFER, sampled: 2 }) => DESCRIPTOR_STORAGE_TEXEL_BUFFER,
            Some(Type::Image { dim: DIM_BUFFER, .. }) => DESCRIPTOR_UNIFORM_TEXEL_BUFFER,
            Some(Type::Image { sampled: 2, .. }) => DESCRIPTOR_STORAGE_IMAGE,
            Some(Type::Image { .. }) => DESCRIPTOR_SAMPLED_IMAGE,
            Some(Type::Sampler) => DESCRIPTOR_SAMPLER,
            Some(Type::SampledImage) => 1, // VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER
            Some(Type::Struct) if storage == STORAGE_UNIFORM => DESCRIPTOR_UNIFORM_BUFFER,
            Some(Type::Struct) if storage == STORAGE_STORAGE_BUFFER => DESCRIPTOR_STORAGE_BUFFER,
            Some(Type::Structure) => DESCRIPTOR_ACCELERATION_STRUCTURE,
            _ => return Err(format!("binding {binding} has a type this reader doesn't know")),
        };
        out.bindings.push(Binding { binding, kind, count });
    }
    out.bindings.sort_by_key(|b| b.binding);
    out.inputs.sort_by_key(|i| i.1);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_unpack_little_endian_to_the_nul() {
        let w = [u32::from_le_bytes(*b"POSI"), u32::from_le_bytes(*b"TION"), 0];
        assert_eq!(string(&w), "POSITION");
    }

    #[test]
    fn real_shaders_bind_their_registers() {
        // Only where a SPIR-V compiler is on this PC (`spirv.rs`).
        if super::super::spirv::dxc().is_none() && std::env::var_os("LUMEL_SPIRV").is_none() {
            eprintln!("spirv skipped: no compiler");
            return;
        }
        let vs = super::super::spirv::load("vs_scene", false).expect("vs_scene compiles");
        assert_eq!(vs.stage, STAGE_VERTEX);
        // POSITION, NORMAL, TEXCOORD and the instance's OBJECT number all have places.
        for s in ["POSITION", "NORMAL", "OBJECT"] {
            assert!(vs.location(s).is_some(), "{s}: {:?}", vs.inputs);
        }
        // b0 (the frame's constants) and t96 (object rows, a typed buffer).
        assert!(
            vs.bindings.contains(&Binding { binding: 0, kind: DESCRIPTOR_UNIFORM_BUFFER, count: 1 }),
            "{:?}",
            vs.bindings
        );
        let rows = Binding { binding: 32 + 96, kind: DESCRIPTOR_UNIFORM_TEXEL_BUFFER, count: 1 };
        assert!(vs.bindings.contains(&rows), "{:?}", vs.bindings);
        let cs = super::super::spirv::load("cs_bloom_down", false).expect("cs_bloom_down compiles");
        assert_eq!(cs.stage, STAGE_COMPUTE);
        assert!(cs.local_size.iter().all(|&n| n >= 1), "{:?}", cs.local_size);
        assert!(
            cs.bindings.iter().any(|b| b.binding == 143 && b.kind == DESCRIPTOR_STORAGE_IMAGE),
            "{:?}",
            cs.bindings
        );
        // The semantic names are gone from the module the driver gets.
        let again = reflect(&vs.words).expect("the stripped module still reads");
        assert!(again.inputs.is_empty() && again.bindings == vs.bindings, "{:?}", again.inputs);
    }
}
