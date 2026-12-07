//! Textures: images on surfaces.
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
