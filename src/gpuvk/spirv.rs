//! Shaders for Vulkan: the same HLSL as Direct3D (`src/gpu/shaders.hlsl`
//! and `src/gpu12/ray_shadows.hlsl`), compiled to SPIR-V by DXC, then read
//! for what each entry point binds (`reflect.rs`).
//!
//! Where the SPIR-V comes from, first that exists:
//! 1. `LUMEL_SPIRV`: a folder of precompiled `<entry>.spv` files.
//! 2. A cache folder in TEMP (`lumel-spirv/<key>/`), keyed by the sources,
//!    the flags and the compiler, filled on first use by DXC: `LUMEL_DXC`,
//!    else the documented default
//!    `%LOCALAPPDATA%\lumel-tools\dxc-2026-11-26\x\bin\x64\dxc.exe` (a DXC
//!    1.8+ release built with SPIR-V output; the Windows SDK's is not). DXC is
//!    a tool for building, never shipped; without it Vulkan is off and says why.
//!
//! The registers map to one descriptor set's bindings: b`n` -> n,
//! s`n` -> 16 + n, t`n` -> 32 + n, u`n` -> 140 + n ([`binding`]). Constant
//! buffers keep Direct3D's packing (`-fvk-use-dx-layout`), so the constant
//! structs in `gpu::constants` are written as they are. HLSL 2018 rules,
//! as `d3dcompiler` reads the file.

use super::reflect::{reflect, Reflected};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The SPIR-V `build.rs` compiled (empty when it found no dxc with SPIR-V), and its flags.
const EMBEDDED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/vk_spirv.rs"));
#[cfg(test)]
const EMBEDDED_FLAGS: &[&str] = include!(concat!(env!("OUT_DIR"), "/vk_spirv_flags.rs"));
const SCENE_SOURCE: &str = include_str!("../gpu/shaders.hlsl");
const RAYS_SOURCE: &str = include_str!("../gpu12/ray_shadows.hlsl");
const TAA_SOURCE: &str = include_str!("../gpu/taa.hlsl");
const DOF_SOURCE: &str = include_str!("../gpu/dof.hlsl");
const BOUNCE_SOURCE: &str = include_str!("../gpu12/bounce_rays.hlsl");
/// Entry points that come from the ray query files (shader model 6.5).
const RAY_ENTRIES: [&str; 2] = ["cs_ray_shadow", "cs_bounce_rays"];

/// The source file `entry` is in.
fn source_of(entry: &str) -> &'static str {
    match entry {
        "cs_bounce_rays" => BOUNCE_SOURCE,
        _ if RAY_ENTRIES.contains(&entry) => RAYS_SOURCE,
        "ps_taa_resolve" | "ps_taa_sharpen" => TAA_SOURCE,
        _ if entry.starts_with("ps_dof_") => DOF_SOURCE,
        _ => SCENE_SOURCE,
    }
}

pub const B_SHIFT: u32 = 0;
pub const S_SHIFT: u32 = 16;
pub const T_SHIFT: u32 = 32;
pub const U_SHIFT: u32 = 140;
/// Bindings a set can have: up to u15.
pub const BINDINGS: usize = 156;

/// A register's binding: `kind` is 'b', 's', 't' or 'u'.
pub const fn binding(kind: char, register: u32) -> u32 {
    register
        + match kind {
            'b' => B_SHIFT,
            's' => S_SHIFT,
            't' => T_SHIFT,
            _ => U_SHIFT,
        }
}

const FLAGS: [&str; 21] = [
    "-nologo",
    "-spirv",
    // Every module's entry point is called `main`, whatever its HLSL name.
    "-fspv-entrypoint-name=main",
    "-fspv-target-env=vulkan1.2",
    "-HV",
    "2018",
    "-O3",
    "-fvk-use-dx-layout",
    "-fspv-reflect",
    "-fvk-b-shift",
    "0",
    "0",
    "-fvk-s-shift",
    "16",
    "0",
    "-fvk-t-shift",
    "32",
    "0",
    "-fvk-u-shift",
    "140",
    "0",
];

/// The compiler: `LUMEL_DXC`, else the documented default; `None` when neither is a file.
pub fn dxc() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LUMEL_DXC") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = Path::new(&local).join(r"lumel-tools\dxc-2026-11-26\x\bin\x64\dxc.exe");
    p.is_file().then_some(p)
}

/// FNV-1a over bytes.
fn fnv(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn profile(entry: &str) -> String {
    let model = if RAY_ENTRIES.contains(&entry) { "6_5" } else { "6_0" };
    format!("{}_{model}", &entry[..2])
}

/// Where the SPIR-V files are read from or compiled into.
fn folder() -> Result<(PathBuf, Option<PathBuf>), String> {
    if let Some(dir) = std::env::var_os("LUMEL_SPIRV") {
        return Ok((PathBuf::from(dir), None));
    }
    let dxc = dxc().ok_or(
        "no SPIR-V compiler: set LUMEL_DXC to a dxc.exe built with SPIR-V (DXC 1.8+ release), or LUMEL_SPIRV to compiled shaders",
    )?;
    let size = std::fs::metadata(&dxc).map(|m| m.len()).unwrap_or(0);
    let mut key = fnv(0xcbf2_9ce4_8422_2325, SCENE_SOURCE.as_bytes());
    key = fnv(key, RAYS_SOURCE.as_bytes());
    key = fnv(key, TAA_SOURCE.as_bytes());
    key = fnv(key, DOF_SOURCE.as_bytes());
    key = fnv(key, BOUNCE_SOURCE.as_bytes());
    key = fnv(key, FLAGS.join(" ").as_bytes());
    key = fnv(key, dxc.to_string_lossy().as_bytes());
    key = fnv(key, &size.to_le_bytes());
    Ok((std::env::temp_dir().join("lumel-spirv").join(format!("{key:016x}")), Some(dxc)))
}

/// True when `entry` reads bounce light's distance tiles (the scene's and the probes' shaders),
/// so a card that can't filter 32-bit float images needs it compiled with the manual blend.
fn reads_distance_tiles(entry: &str) -> bool {
    let text = source_of(entry);
    std::ptr::eq(text, SCENE_SOURCE) || std::ptr::eq(text, BOUNCE_SOURCE)
}

/// Compiles `entry` with `dxc` into `out`; `manual`: with `BOUNCE_MANUAL_FILTER` defined.
fn compile(dxc: &Path, entry: &str, out: &Path, manual: bool) -> Result<(), String> {
    let source_text = source_of(entry);
    let dir = out.parent().expect("a file in a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    // Each process writes its own files, then renames them in: parallel test runs never see half a file.
    let tag = std::process::id();
    let source = dir.join(format!("{entry}.{tag}.hlsl"));
    let tmp = dir.join(format!("{entry}.{tag}.tmp"));
    std::fs::write(&source, source_text).map_err(|e| format!("can't write {}: {e}", source.display()))?;
    let run = std::process::Command::new(dxc)
        .args(FLAGS)
        .args(if manual { &["-D", "BOUNCE_MANUAL_FILTER"][..] } else { &[][..] })
        .args(["-T", &profile(entry), "-E", entry, "-Fo"])
        .arg(&tmp)
        .arg(&source)
        .output();
    let _ = std::fs::remove_file(&source);
    let run = run.map_err(|e| format!("{} didn't run: {e}", dxc.display()))?;
    if !run.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let err = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{entry} didn't compile to SPIR-V: {}", err.trim()));
    }
    std::fs::rename(&tmp, out).map_err(|e| format!("can't move {} in: {e}", out.display()))
}

/// Entry points read so far, by name.
type Cache = Mutex<Vec<(String, std::sync::Arc<Reflected>)>>;

/// Every entry point read so far, by name (a bounded set: the shader files' entry points).
fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Makes sure every one of `entries` is compiled (in parallel), so later `load`s only read.
pub fn prepare(entries: &[&str]) -> Result<(), String> {
    if entries.iter().all(|e| EMBEDDED.iter().any(|(x, _)| x == e)) {
        return Ok(());
    }
    let (dir, dxc) = folder()?;
    let Some(dxc) = dxc else { return Ok(()) };
    let missing: Vec<&str> = entries.iter().copied().filter(|e| !dir.join(format!("{e}.spv")).is_file()).collect();
    let (dxc, dir) = (&dxc, &dir);
    let results: Vec<Result<(), String>> = std::thread::scope(|s| {
        let jobs: Vec<_> =
            missing.iter().map(|&e| s.spawn(move || compile(dxc, e, &dir.join(format!("{e}.spv")), false))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("a compiler thread panicked".into()))).collect()
    });
    results.into_iter().collect()
}

/// Entry point `entry`'s SPIR-V and what it binds, compiled on first use. `manual`: the
/// variant that blends bounce light's 32-bit float distance tiles by hand (for a card that
/// can't filter them); only the shaders that read the tiles differ, and the variant is always
/// compiled here, never embedded.
pub fn load(entry: &str, manual: bool) -> Result<std::sync::Arc<Reflected>, String> {
    let manual = manual && reads_distance_tiles(entry);
    let key = if manual { format!("{entry}#manual") } else { entry.to_string() };
    if let Some((_, r)) = cache().lock().map_err(|_| "shader cache poisoned")?.iter().find(|(e, _)| *e == key) {
        return Ok(r.clone());
    }
    if let Some((_, bytes)) = EMBEDDED.iter().find(|(e, _)| *e == entry).filter(|_| !manual) {
        let r = std::sync::Arc::new(reflect(&words(bytes)?).map_err(|e| format!("{entry}: {e}"))?);
        cache().lock().map_err(|_| "shader cache poisoned")?.push((key, r.clone()));
        return Ok(r);
    }
    let (dir, dxc) = folder()?;
    let file = dir.join(if manual { format!("{entry}.manual.spv") } else { format!("{entry}.spv") });
    if !file.is_file() {
        match &dxc {
            Some(dxc) => compile(dxc, entry, &file, manual)?,
            None => return Err(format!("{} is missing", file.display())),
        }
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
    let r = std::sync::Arc::new(reflect(&words(&bytes)?).map_err(|e| format!("{entry}: {e}"))?);
    cache().lock().map_err(|_| "shader cache poisoned")?.push((key, r.clone()));
    Ok(r)
}

/// SPIR-V bytes as words, checked: a whole number of words starting with the magic number.
pub fn words(bytes: &[u8]) -> Result<Vec<u32>, String> {
    if bytes.len() % 4 != 0 || bytes.len() < 20 {
        return Err(format!("not SPIR-V: {} bytes", bytes.len()));
    }
    let w: Vec<u32> = bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    match w[0] {
        0x0723_0203 => Ok(w),
        m => Err(format!("not SPIR-V: magic 0x{m:08x}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_land_on_separate_bindings() {
        assert_eq!(binding('b', 13), 13);
        assert_eq!(binding('s', 0), 16);
        assert_eq!(binding('t', 100), 132);
        assert_eq!(binding('u', 6), 146);
        assert!(binding('u', 15) < BINDINGS as u32);
    }

    #[test]
    fn the_build_compiles_what_the_renderer_loads_the_same_way() {
        // build.rs keeps its own copy of the flags and entries: they must not drift.
        assert_eq!(EMBEDDED_FLAGS, FLAGS);
        if !EMBEDDED.is_empty() {
            for e in super::super::pipelines::ENTRIES {
                assert!(EMBEDDED.iter().any(|(x, b)| *x == e && words(b).is_ok()), "{e} isn't embedded");
            }
        }
    }

    #[test]
    fn bytes_that_are_not_spirv_are_refused() {
        assert!(words(&[0; 7]).is_err());
        assert!(words(&[1; 20]).is_err());
        let mut ok = 0x0723_0203u32.to_le_bytes().to_vec();
        ok.extend([0; 16]);
        assert_eq!(words(&ok).unwrap().len(), 5);
    }
}
