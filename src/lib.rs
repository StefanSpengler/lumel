//! lumel: a small 3D engine written from scratch, with no dependencies. The
//! graphics card draws the window through Direct3D 11 (`gpu`, Windows); the CPU
//! renderer ([`render`]) draws the same pictures exactly and on any machine,
//! and is the reference the card is tested against.
//!
//! Module map:
//! - [`math`]   vectors, matrices and boxes
//! - [`font`]   TrueType fonts: reading `.ttf` files, glyph outlines, kerning,
//!   exact glyph coverage
//! - [`text`]   laying out text in a font (shaping step, wrapping, alignment),
//!   glyph atlases, and drawing text over finished pictures
//! - [`canvas`] 2D drawing on finished pictures: lines, labels, pasting
//! - [`mesh`]   triangle meshes: built-in shapes and the .obj loader
//! - [`texture`] images on surfaces: a texture and its mip levels, importing a PNG as one
//! - [`scene`]  what to draw: objects, materials, textures, sun, sky and fog settings
//! - [`collision`] what solid objects collide as, and the player capsule's
//!   questions: overlap, sweep, push-out, and finding what is near
//! - [`camera`] where we look from
//! - [`doctor`] warnings for scenes that will silently draw wrong
//! - [`render`] how it becomes pixels: shadows, rasterizer, shading, sky, post,
//!   debug views, and `inspect` (what the camera sees of each object)
//! - [`framing`] pointing the camera at one object from a clear side
//! - [`control`] moving the camera from input in fixed steps, input scripts,
//!   and the motion check
//! - [`level`]  level files: reading, checking and writing them, and building
//!   their scene and cameras
//! - [`game`]   the running world: objects in slots, their parts, the step, the score
//! - [`ui`]     menus and HUDs from `.ui` files: reading, checking, writing, layout,
//!   screens and focus inside the step, and what they draw
//! - [`sound`]  a game's sound: cues from level and UI files turned into timed
//!   mixer events in the step (touches, emitters, music, UI sounds)
//! - [`png`]    saving and reading pictures
//! - [`audio`]  sound: reading WAV and QOA, the mixer (a pure function of
//!   timed events), offline renders to WAV, and the live device (Windows)
//! - [`compare`] how two pictures differ, for picture tests and `diff`
//! - [`demo`]   the demo world used by the app and the tests
//! - `gpu`      the graphics card renderer (Windows): the same frame as `render`,
//!   as Direct3D 11 passes with shaders in `gpu/shaders.hlsl`
//! - `sys`      hand-written bindings to Windows: the window, Direct3D 11, DXGI
//!   and the shader compiler (Windows)

pub mod audio;
pub mod camera;
pub mod canvas;
pub mod collision;
pub mod compare;
pub mod control;
pub mod demo;
pub mod doctor;
pub mod font;
pub mod framing;
pub mod game;
#[cfg(windows)]
pub mod gpu;
pub mod help;
pub mod level;
pub mod math;
pub mod mesh;
pub mod png;
pub mod render;
pub mod scene;
pub mod sound;
#[cfg(windows)]
pub mod sys;
pub mod text;
pub mod texture;
pub mod ui;
