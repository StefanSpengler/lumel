//! Compiles the graphics card's shaders (`src/gpu/shaders.hlsl`) when lumel
//! is built, so the program starts without compiling them. Each entry point's
//! bytecode goes to `OUT_DIR/<entry>.cso`, which `src/gpu/pipeline.rs`
//! embeds. Uses the compiler that ships with Windows (`d3dcompiler_47.dll`)
//! through a few hand-written lines, like `src/sys/compiler.rs`, with the
//! same flags. Does nothing when building for anything but Windows. The
//! Direct3D 12 ray query shaders (shader model 6.5) go through the Windows
//! SDK's `dxc.exe` when it is there (see [`dxil`]).

/// Every entry point in `shaders.hlsl` and its shader model. Keep in step
/// with the `shader!` uses in `src/gpu/pipeline.rs`.
const ENTRIES: [(&str, &str); 49] = [
    ("vs_scene", "vs_5_0"),
    ("vs_textured", "vs_5_0"),
    ("ps_textured", "ps_5_0"),
    ("vs_shadow", "vs_5_0"),
    ("vs_sun_shadow", "vs_5_0"),
    ("vs_full", "vs_5_0"),
    ("vs_overlay", "vs_5_0"),
    ("ps_lit", "ps_5_0"),
    ("ps_debug", "ps_5_0"),
    ("ps_lit_see", "ps_5_0"),
    ("ps_textured_see", "ps_5_0"),
    ("ps_shadow_cells", "ps_5_0"),
    ("ps_sky", "ps_5_0"),
    ("ps_fxaa", "ps_5_0"),
    ("ps_copy", "ps_5_0"),
    ("ps_overlay", "ps_5_0"),
    ("vs_text", "vs_5_0"),
    ("ps_text_zero", "ps_5_0"),
    ("ps_text_add", "ps_5_0"),
    ("ps_text", "ps_5_0"),
    ("vs_ui", "vs_5_0"),
    ("ps_ui", "ps_5_0"),
    ("ps_tone", "ps_5_0"),
    ("cs_meter", "cs_5_0"),
    ("cs_adapt", "cs_5_0"),
    ("vs_ui_shape", "vs_5_0"),
    ("ps_ui_shape", "ps_5_0"),
    ("vs_particle", "vs_5_0"),
    ("ps_particle", "ps_5_0"),
    ("vs_depth", "vs_5_0"),
    ("ps_shadow_mask", "ps_5_0"),
    ("vs_scene_motion", "vs_5_0"),
    ("vs_textured_motion", "vs_5_0"),
    ("ps_lit_gbuffer", "ps_5_0"),
    ("ps_textured_gbuffer", "ps_5_0"),
    ("ps_show_gbuffer", "ps_5_0"),
    ("cs_sky_view", "cs_5_0"),
    ("cs_bloom_down", "cs_5_0"),
    ("cs_bloom_up", "cs_5_0"),
    ("cs_bloom_last", "cs_5_0"),
    ("cs_scatter", "cs_5_0"),
    ("cs_spin", "cs_5_0"),
    ("cs_cull_mark", "cs_5_0"),
    ("cs_cull_blocks", "cs_5_0"),
    ("cs_cull_write", "cs_5_0"),
    ("cs_cull_args", "cs_5_0"),
    ("cs_occl_hiz", "cs_5_0"),
    ("cs_aerial", "cs_5_0"),
    ("cs_bounce_atlas", "cs_5_0"),
];

const SOURCE: &str = "src/gpu/shaders.hlsl";

fn main() {
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return; // the graphics card renderer is Windows only
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let source = std::fs::read_to_string(SOURCE).expect("src/gpu/shaders.hlsl is readable");
    // The shaders compile at the same time: a clean build waits for the slowest, not the sum.
    let compiled: Vec<(&str, Result<Vec<u8>, String>)> = std::thread::scope(|s| {
        let jobs: Vec<_> =
            ENTRIES.iter().map(|&(entry, target)| (entry, s.spawn(|| compile(&source, entry, target)))).collect();
        jobs.into_iter().map(|(entry, job)| (entry, job.join().expect("the compiler thread finished"))).collect()
    });
    for (entry, code) in compiled {
        match code {
            Ok(bytes) => std::fs::write(out.join(format!("{entry}.cso")), bytes).expect("OUT_DIR is writable"),
            Err(e) => panic!("{e}"),
        }
    }
    dxil(&out);
}

/// Shader model 6 shaders (ray queries) for Direct3D 12, compiled by the
/// Windows SDK's `dxc.exe` (or the one `LUMEL_DXC` names) into
/// `OUT_DIR/<entry>.dxil`, which `src/gpu12/ray_shadows.rs` embeds. Without
/// dxc the file is empty and those passes are off (`lumel gpu` says so).
const DXIL_SOURCE: &str = "src/gpu12/ray_shadows.hlsl";
const DXIL_ENTRIES: [(&str, &str); 2] = [("cs_ray_shadow", "cs_6_5"), ("cs_ray_instances", "cs_6_5")];
/// Bounce light's probe rays (`src/gpu12/bounce_rays.rs`), from a source of their own.
const BOUNCE_SOURCE: &str = "src/gpu12/bounce_rays.hlsl";

fn dxil(out: &std::path::Path) {
    println!("cargo:rerun-if-changed={DXIL_SOURCE}");
    println!("cargo:rerun-if-changed={BOUNCE_SOURCE}");
    println!("cargo:rerun-if-env-changed=LUMEL_DXC");
    let dxc = find_dxc();
    match &dxc {
        // A new or updated compiler builds the shaders again.
        Some(path) => println!("cargo:rerun-if-changed={}", path.display()),
        // An SDK installed later is noticed (cargo watches the folder's files).
        None => {
            if let Some(bin) = sdk_bin().filter(|b| b.is_dir()) {
                println!("cargo:rerun-if-changed={}", bin.display());
            }
        }
    }
    let entries = DXIL_ENTRIES.map(|(e, t)| (e, t, DXIL_SOURCE));
    for (entry, target, source) in entries.into_iter().chain([("cs_bounce_rays", "cs_6_5", BOUNCE_SOURCE)]) {
        let file = out.join(format!("{entry}.dxil"));
        let compiled = dxc.as_ref().map(|dxc| {
            let run = std::process::Command::new(dxc)
                .args(["-nologo", "-O3", "-T", target, "-E", entry, "-Fo"])
                .arg(&file)
                .arg(source)
                .output()
                .map_err(|e| format!("{} didn't run: {e}", dxc.display()))?;
            match run.status.success() {
                true => Ok(()),
                false => Err(String::from_utf8_lossy(&run.stderr).into_owned()),
            }
        });
        // No dxc, or one too old for the shader model: the passes are off, the build goes on.
        if let Some(Err(e)) = &compiled {
            println!("cargo:warning=shader {entry} didn't compile with dxc, so it is off: {}", e.trim());
        }
        if !matches!(compiled, Some(Ok(()))) {
            std::fs::write(&file, []).expect("OUT_DIR is writable");
        }
    }
}

/// The Windows 10/11 SDK's `bin` folder (one folder per SDK version inside).
fn sdk_bin() -> Option<std::path::PathBuf> {
    let kits = std::env::var_os("ProgramFiles(x86)")?;
    Some(std::path::Path::new(&kits).join("Windows Kits").join("10").join("bin"))
}

/// `LUMEL_DXC`, else the newest Windows 10/11 SDK's x64 `dxc.exe`; none off Windows.
fn find_dxc() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("LUMEL_DXC") {
        // An empty value turns the SM 6 shaders off (to check a build without dxc).
        return Some(std::path::PathBuf::from(path)).filter(|p| p.is_file());
    }
    if !cfg!(windows) {
        return None;
    }
    let bin = sdk_bin()?;
    let mut versions: Vec<std::path::PathBuf> = std::fs::read_dir(bin).ok()?.flatten().map(|e| e.path()).collect();
    // Version folders ("10.0.26100.0") sort by their numbers.
    let number = |p: &std::path::PathBuf| -> Vec<u32> {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    versions.sort_by_key(number);
    versions.into_iter().rev().map(|v| v.join("x64").join("dxc.exe")).find(|p| p.is_file())
}

#[cfg(windows)]
fn compile(source: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
    use std::ffi::{c_char, c_void, CString};

    #[link(name = "d3dcompiler")]
    extern "system" {
        fn D3DCompile(
            src: *const c_void,
            src_len: usize,
            source_name: *const c_char,
            defines: *const c_void,
            include: *const c_void,
            entry: *const c_char,
            target: *const c_char,
            flags1: u32,
            flags2: u32,
            code: *mut *mut c_void,
            errors: *mut *mut c_void,
        ) -> i32;
    }
    // D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_ENABLE_STRICTNESS, as in src/sys/compiler.rs.
    const FLAGS: u32 = (1 << 15) | (1 << 11);

    /// The bytes of an `ID3DBlob` (slots 3 and 4: GetBufferPointer, GetBufferSize), then Release (slot 2).
    unsafe fn take(blob: *mut c_void) -> Vec<u8> {
        let vtable = *(blob as *const *const usize);
        let slot = |i: usize| *vtable.add(i);
        let pointer: extern "system" fn(*mut c_void) -> *const u8 = std::mem::transmute(slot(3));
        let size: extern "system" fn(*mut c_void) -> usize = std::mem::transmute(slot(4));
        let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(slot(2));
        let bytes = std::slice::from_raw_parts(pointer(blob), size(blob)).to_vec();
        release(blob);
        bytes
    }

    let c = |s: &str| CString::new(s).expect("no NUL bytes");
    let (name, c_entry, c_target) = (c("shaders.hlsl"), c(entry), c(target));
    let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            c_entry.as_ptr(),
            c_target.as_ptr(),
            FLAGS,
            0,
            &mut code,
            &mut errors,
        )
    };
    let text = (!errors.is_null()).then(|| unsafe { take(errors) });
    match (hr >= 0 && !code.is_null(), text) {
        (true, _) => Ok(unsafe { take(code) }),
        (false, text) => Err(format!(
            "shader {entry} didn't compile: {}",
            text.map_or(format!("error 0x{:08X}", hr as u32), |t| String::from_utf8_lossy(&t)
                .trim_end_matches('\0')
                .to_string())
        )),
    }
}

#[cfg(not(windows))]
fn compile(_: &str, entry: &str, _: &str) -> Result<Vec<u8>, String> {
    Err(format!("shader {entry}: building for Windows needs a Windows PC (its shader compiler)"))
}
