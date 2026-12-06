//! Linear algebra used by the whole engine.
//!
//! Conventions (every module relies on these):
//! - right-handed world, +Y is up, the camera looks down -Z
//! - matrices are row-major and multiply column vectors: `m * v`
//! - angles are in radians
//! - colors are `Vec3` in linear RGB (x = red, y = green, z = blue)

mod aabb;
mod mat;
mod vec;

pub use aabb::Aabb;
pub use mat::{Mat3, Mat4};
pub use vec::{Vec3, Vec4};
