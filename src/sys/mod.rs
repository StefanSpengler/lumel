//! Hand-written bindings to the parts of Windows the engine talks to:
//! windows and input (`win32`), COM basics (`com`), DXGI swap chains and
//! adapters (`dxgi`), Direct3D 11 (`d3d11`), the HLSL compiler that ships
//! with Windows (`compiler`), and sound output: WASAPI (`wasapi`), default
//! device changes (`audio_watch`) and the sound thread's helpers (`audio_thread`). Only declarations, constants and thin wrappers
//! live here, checked against the Windows 10 SDK headers; nothing about
//! drawing. Windows only. Imports nothing from the crate.
//!
//! The engine has no dependencies, so a Windows function or COM method it
//! needs gets added here: vtable slots and struct layouts from the Windows
//! SDK headers, each slot number commented. When the card draws garbage,
//! compare these layouts and slot numbers against the headers first.
//!
//! Files: `com.rs` (Com: an owned COM pointer, AddRef/Release; `com_call!`:
//! call a vtable slot; Guid), `win32.rs` (user32/kernel32 functions and
//! constants for the window, process CPU time), `wasapi.rs` (Enumerator:
//! default output; Device: name; Stream: shared mode, float stereo 48 kHz,
//! IAudioClient3 small periods if the engine mixes that, else
//! AUTOCONVERTPCM with a 20 ms buffer; room, write), `audio_watch.rs`
//! (DefaultOutputWatch: an IMMNotificationClient that flags default-output
//! changes), `audio_thread.rs` (ComThread, ProAudio: avrt scheduling, Event
//! handles, wait_any), `d3d11/` (`mod.rs`: formats, flags, descriptor
//! structs, typed handles like Buffer and Texture2d; `device.rs`:
//! create_device, Device: resources, shaders, states, debug messages;
//! `context.rs`: Context: draw calls, state binding, map, queries), `dxgi.rs`
//! (adapter_name, SwapChain: window output, present, resize, back buffer),
//! `d3d12/` (Direct3D 12: `mod.rs` states, structs and handles, `device.rs`
//! the device and its feature probe, `list.rs` the command list, `queue.rs`
//! queue, fences, allocators, `pso.rs` pipeline states and root signatures,
//! `rt.rs` acceleration structures), `compiler.rs` (compile: HLSL text -> shader bytes at run time; a test
//! checks it matches build.rs), `files.rs` (a file moved over another with
//! write-through, for saves; the Saved Games folder), `memory.rs` (this
//! process's private bytes, working set and handle count, and its video
//! memory on the default adapter; `live` in `com.rs` counts the COM
//! references the engine holds), `card_priority.rs` (the card scheduler's
//! priority for this process, matched to its processor priority).

#[macro_use]
pub mod com;
pub mod audio_thread;
pub mod audio_watch;
pub mod card_priority;
pub mod compiler;
pub mod d3d11;
pub mod d3d12;
pub mod dxgi;
pub mod files;
pub mod memory;
pub mod vulkan;
pub mod wasapi;
pub mod win32;
