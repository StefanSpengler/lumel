//! Textures: images on surfaces. A [`Texture`] is a mip chain ([`Mip`]: sRGB
//! RGB + linear alpha, rows top to bottom); `import.rs` makes one from PNG
//! bytes (`import`, `from_rgba`; `decode` only checks; each side at most
//! `MAX_SIDE` 4096), with mips in linear light, an area-weighted box (odd
//! sides by coverage), color weighted by alpha, and the sRGB curve without
//! a maths library.
//!
//! # How images are drawn
//!
//! A material's `pattern` is `Plain`, `Checker` (world X/Z squares),
//! `Texture(TextureUse { index, tile })` (an image from `Scene::textures`,
//! times `color`) or `Missing` (magenta and black squares, whatever the
//! color). Both renderers read patterns in one place: `render/surface.rs`
//! and `surface_albedo` in `shaders.hlsl`.
//!
//! - **Where the image goes.** A mesh with UVs (`Mesh::has_uvs`, from .obj
//!   `vt`) uses them times the tile. Everything else is projected from three
//!   sides in the object's own frame (`LocalFrame`: turn and place undone,
//!   size kept as `position * |size|`), so it moves and spins with the object
//!   and `tile` is repeats per metre; each side is weighted by the
//!   object-space normal to the 4th power. Each side shows the image upright
//!   and unmirrored.
//! - **Reading it** (`render/sample.rs`, the CPU reference): texel space
//!   `u * width - 0.5`, wrap, bilinear weights in 256ths, sRGB to linear per
//!   texel through one table (the card's `_SRGB` view), trilinear with the
//!   mip fraction in 256ths (rounded down). The level of detail is
//!   `0.5 * log2(max(|d/dx|^2, |d/dy|^2))` in texels, from steps taken in
//!   aligned 2x2 blocks (`raster/textured.rs` on the CPU, `ddx_fine`/`ddy_fine`
//!   on the card, which then calls `SampleLevel` with it). An image that is
//!   not a whole halving chain (`sample::usable`) or an index past the list
//!   draws as missing on both.
//! - **Cost.** Objects without an image take the old path untouched (the
//!   same bits as before); textured triangles cost about three
//!   interpolations a pixel plus up to three bilinear pairs.
//! - **On the card**, one texture array per image size, 16 at most
//!   (`sample::arrays`, the rule both renderers share): an image of a 17th
//!   size draws as missing on both, and `check` warns
//!   `too_many_texture_sizes`. `GpuTextures` holds the `Arc`s it uploaded
//!   (not their addresses: a new image can land where a dropped one was).
//!   Textured views differ from the CPU on about 0.12-0.14% of pixels
//!   (untextured: about 0.02%), within the usual tolerance (`tests/gpu.rs`).
//!
//! # How to put an image on an object (scene files only, no code)
//!
//! `texture FILE.png` (relative to the scene file) and optionally `tile N` or
//! `tile U V` in the object; `color` multiplies it, `checker` can't go with
//! it. `check` warns `missing_texture` (at the first line naming the file)
//! when the image is missing or not a usable PNG (each side at most 4096),
//! and `too_many_texture_sizes` past 16 image sizes; such an object draws the
//! magenta and black checker. `scenes/textured.scene` shows every case. A test
//! can make an image with `png::encode_rgba`. `tests/texture_speed.rs`
//! (ignored) times decoding and importing a 1024x1024 PNG.
pub mod import;
/// One texture: a full mip chain, level 0 first, down to 1x1.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub mips: Vec<Mip>,
}
/// One mip level: RGB sRGB-encoded, alpha linear, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Mip {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<[u8; 4]>,
}
