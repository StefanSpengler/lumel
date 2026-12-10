//! The HLSL shader compiler that ships with Windows (`d3dcompiler_47.dll`):
//! turns shader source text into shader model 5 bytecode (DXBC), which
//! Direct3D 12 takes as it is. The engine's own
//! shaders are compiled when lumel is built (`build.rs`, same compiler and
//! flags); this is for compiling at run time, and a test checks the two agree.

use super::com::{Com, HResult};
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
    ) -> HResult;
}

const OPTIMIZATION_LEVEL3: u32 = 1 << 15;
const ENABLE_STRICTNESS: u32 = 1 << 11;

/// Compiles `entry` in `source` for `target` (like `"vs_5_0"`). The error
/// names the file and line of each problem, as the compiler reports them.
pub fn compile(source: &str, name: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
    let (c_name, c_entry, c_target) = (cstr(name), cstr(entry), cstr(target));
    let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            c_name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            c_entry.as_ptr(),
            c_target.as_ptr(),
            OPTIMIZATION_LEVEL3 | ENABLE_STRICTNESS,
            0,
            &mut code,
            &mut errors,
        )
    };
    let (code, errors) = unsafe { (Com::from_raw(code), Com::from_raw(errors)) };
    match code {
        Some(blob) if hr >= 0 => Ok(blob_bytes(&blob)),
        _ => {
            let text = errors.map(|e| String::from_utf8_lossy(&blob_bytes(&e)).trim_end_matches('\0').to_string());
            Err(format!(
                "shader {entry} didn't compile: {}",
                text.unwrap_or_else(|| format!("error 0x{:08X}", hr as u32))
            ))
        }
    }
}

/// The bytes of an `ID3DBlob` (slots 3 and 4: GetBufferPointer, GetBufferSize).
fn blob_bytes(blob: &Com) -> Vec<u8> {
    unsafe {
        let ptr = com_call!(blob, 3, fn() -> *const u8);
        let len = com_call!(blob, 4, fn() -> usize);
        std::slice::from_raw_parts(ptr, len).to_vec()
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("shader names have no NUL bytes")
}
