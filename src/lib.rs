//! rust3d: a small software 3D engine written from scratch. Everything runs
//! on the CPU; the only dependency (`minifb`) is used by the app to show the
//! finished pixels in a window.
//!
//! Module map:
//! - [`math`]   vectors and matrices
//! - [`mesh`]   triangle meshes: built-in shapes and the .obj loader
//! - [`scene`]  what to draw: objects, materials, sun, sky and fog settings
//! - [`camera`] where we look from
//! - [`render`] how it becomes pixels: shadows, rasterizer, shading, sky, post
//! - [`png`]    saving images
//! - [`demo`]   the demo world used by the app and the tests

pub mod camera;
pub mod demo;
pub mod math;
pub mod mesh;
pub mod png;
pub mod render;
pub mod scene;
