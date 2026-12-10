//! What the graphics card renderers share on the processor: Direct3D 12
//! (`gpu12`) and Vulkan (`gpuvk`) draw the same frame from the same plans,
//! the same constant layouts and the same shaders (`shaders.hlsl`, compiled
//! by `build.rs` to DXBC for Direct3D 12 and to SPIR-V for Vulkan). Nothing
//! here talks to a card: each renderer tells its own card what these say.
//!
//! The CPU renderer (`render`) stays the exact reference: the same scene,
//! camera and settings give a picture within a few levels of it (tests/gpu12.rs).
//!
//! # A frame
//!
//! First the CPU culls: it picks the objects each pass can see, groups them
//! by mesh and lists their numbers (`instances.rs`); their rows stay on the
//! card (`objects.rs`, spinners `spin.rs`). Big worlds in a lit view cull on
//! the card instead, one indirect draw per mesh and pass (`culling.rs`, with
//! occlusion `occlusion.rs`). Then the passes, one instanced draw per mesh:
//! 1. shadows: the spot tiles whose key changed (`spot_shadows.rs`), then the
//!    casters' depth in each of the sun's zones (`sun_shadows.rs`)
//! 2. scene: the objects in view lit into the RGBA16F light, pre-exposed as
//!    on the CPU (`pre_exposure` in `constants.rs`); before them the fog's
//!    light volume (`fog.rs`), the prepass, shadow mask and screen-space
//!    passes (`ao.rs`); point lights and spotlights by cluster (`lights.rs`);
//!    each pixel's normal and motion when a view wants them (`gbuffer.rs`)
//! 3. sky (`atmosphere.rs` for the physical one), then the see-through objects
//!    in the CPU's order with the particles between them, then a temporal
//!    camera's anti-aliasing (`taa.rs`)
//! 4. tone map: auto exposure, the bloom's levels (`bloom.rs`), the light into
//!    8-bit colors (`tone.rs`)
//! 5. post: FXAA or a copy into the output
//! 6. over the output: boxes and marks (`overlay.rs`), the UI's rectangles
//!    (`ui.rs`) and shapes (`ui_shapes.rs`), text (`text.rs`)
//!
//! Matrices go up as they are (`row_major` in HLSL). The vertex shaders turn
//! OpenGL-style clip z into the card's with `z = (z + w) / 2`. Triangles are
//! counter-clockwise like the CPU's, and screen-sized triangles draw with
//! culling off.
//!
//! # Files
//!
//! - `shaders.hlsl`, `taa.hlsl`, `dof.hlsl`: every shader both renderers run
//! - `constants.rs`: FrameConstants, Instance, placement: byte-exact mirrors of the HLSL
//! - `pipeline.rs`: the shaders' bytecode from build.rs, vertex layouts and strides
//! - `cull.rs`: Frustum (sphere against view-volume planes), object_radius
//! - `instances.rs`: per frame: cull, group by mesh, one list of every instance
//! - `objects.rs`: every object's row, only changed rows uploaded
//! - `spin.rs`: spinning objects' placements worked out on the card from the time
//! - `culling.rs`: culling on the card for big worlds: groups, passes, indirect draw arguments
//! - `occlusion.rs`, `occlusion/plan.rs`: occlusion culling's choices and pyramid steps
//! - `lights.rs`: the frame's point lights and spotlights, each view's cluster lists
//! - `sun_shadows.rs`, `spot_shadows.rs`: the sun's zones' and the spot tiles' constants
//! - `ao.rs`: ambient occlusion and contact shadows: which passes, their constants
//! - `gbuffer.rs`: which views want normals and motion, and the frame before (`Motion`)
//! - `fog.rs`, `atmosphere.rs`: the fog volume's and the physical sky's slots and constants
//! - `taa.rs`, `bloom.rs`, `tone.rs`: temporal anti-aliasing, bloom and the tone map's constants
//! - `overlay.rs`, `ui.rs`, `ui_shapes.rs`, `text.rs`: what goes over the picture, as vertices and rows
//!
//! # When it goes wrong
//!
//! - `tests/gpu.rs` or `tests/gpu12.rs` fails: the message names the view and
//!   how many pixels differ. `shot a.png --view NAME`, `shot b.png --view NAME
//!   --gpu`, then `diff a.png b.png --out red.png` and look at where. Usually
//!   the shader and the Rust code no longer do the same maths, or a constant
//!   buffer field moved on one side only (`constants.rs`' layout tests).
//! - The card draws nothing or garbage: run with `LUMEL_GPU_DEBUG=1` (needs
//!   the Windows "Graphics Tools" optional feature; messages print to stderr
//!   as `gpu ...`). A shader that doesn't compile fails `cargo build` (the
//!   build script names the entry and line). Compare struct layouts and
//!   vtable slot numbers in `sys` against the Windows SDK headers.
//! - No graphics card or a broken driver: Direct3D 12 falls back to WARP by
//!   itself (`adapter` says "Microsoft Basic Render Driver"); `--software`
//!   forces it.
//! - A test binary dies inside a driver (`nvwgf2umx`, `d3d10warp`): its tests'
//!   renderers share the one device a process gets per card, on several
//!   threads. Windows keeps a dump in `%LOCALAPPDATA%\CrashDumps` (`cdb -z`,
//!   `.ecxr`, `kc`). Known: WARP drawing on two threads (the tests'
//!   `warp_alone`), a queue made or let go of beside a resource (`sys::com::alone`).

pub(crate) mod ao;
pub(crate) mod atmosphere;
pub(crate) mod bloom;
pub(crate) mod constants;
pub(crate) mod cull;
pub(crate) mod culling;
pub(crate) mod fog;
pub(crate) mod gbuffer;
pub(crate) mod instances;
pub(crate) mod lights;
pub(crate) mod objects;
pub(crate) mod occlusion;
pub(crate) mod overlay;
pub(crate) mod pipeline;
pub(crate) mod spin;
pub(crate) mod spot_shadows;
pub(crate) mod sun_shadows;
pub(crate) mod taa;
pub(crate) mod text;
pub(crate) mod tone;
pub(crate) mod ui;
pub(crate) mod ui_shapes;

pub use occlusion::OcclusionCounts;
