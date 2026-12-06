//! Hand-written bindings to the parts of Windows the engine talks to:
//! windows and input (`win32`), COM basics (`com`), DXGI swap chains and
//! adapters (`dxgi`), Direct3D 11 (`d3d11`) and the HLSL compiler that ships
//! with Windows (`compiler`). Only declarations, constants and thin wrappers
//! live here, checked against the Windows 10 SDK headers; nothing about
//! drawing. Windows only. Imports nothing from the crate.

#[macro_use]
pub mod com;
pub mod compiler;
pub mod d3d11;
pub mod dxgi;
pub mod win32;
