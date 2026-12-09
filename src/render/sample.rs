//! Reading a texture the way Direct3D 11's `SampleLevel` does with a
//! trilinear, wrapping sampler on an `_SRGB` view, so the CPU picture is the
//! reference for the card's (`tex_rgb` in `shaders.hlsl`):
//! - texel space: coordinate `u` lands at `u * width - 0.5` texels, so texel
//!   centres sit at half-texels; wrap addressing repeats the image;
//! - bilinear weights in 8-bit steps (the 16.8 fixed point of the D3D11 spec);
//! - every texel goes from sRGB to linear through one table before it is
//!   blended, as the `_SRGB` view does (alpha stays linear);
//! - trilinear: the level of detail is worked out by the caller from screen
//!   derivatives ([`level_of_detail`]), clamped to the chain, and its fraction
//!   blends two levels in 8-bit steps.

use crate::texture::{Mip, Texture};
use std::sync::OnceLock;

/// sRGB-encoded 8-bit values to linear light, the standard formula.
pub fn srgb_to_linear() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

/// True if both renderers can draw `t`: a non-empty chain where each level
/// is half the one before (rounded down, at least 1) and holds its texels,
/// no bigger than 16384 (Direct3D 11's limit). Anything else draws as missing.
pub fn usable(t: &Texture) -> bool {
    let Some(first) = t.mips.first() else { return false };
    let (w, h) = (first.width, first.height);
    if w == 0 || h == 0 || w > 16384 || h > 16384 || t.mips.len() > 15 {
        return false;
    }
    t.mips.iter().enumerate().all(|(level, m)| {
        let size = ((w >> level).max(1), (h >> level).max(1));
        (m.width, m.height) == size && m.texels.len() == (m.width * m.height) as usize
    })
}

/// Texture arrays the graphics card binds, one per image size (width,
/// height and level count). Images of any further size draw as missing on
/// both renderers, so the two pictures stay the same.
pub const MAX_ARRAYS: usize = 16;
/// Images per array (Direct3D 11's limit); more of one size take another array.
pub const MAX_LAYERS: usize = 2048;

/// Where an image is on the card: (array, layer), or `None`: drawn as missing.
pub type Place = Option<(u32, u32)>;
/// An array's image size: width, height, levels.
pub type ArraySize = (u32, u32, u32);

/// Where each of `textures` goes on the card, `None` if it draws as
/// missing (not [`usable`], or past [`MAX_ARRAYS`] arrays). Arrays are made
/// in the order the images first need them; also returns each array's size.
pub fn arrays<'a>(textures: impl IntoIterator<Item = &'a Texture>) -> (Vec<Place>, Vec<ArraySize>) {
    let mut places = Vec::new();
    let mut arrays: Vec<(ArraySize, u32)> = Vec::new(); // size and layers used
    for t in textures {
        let size = usable(t).then(|| (t.mips[0].width, t.mips[0].height, t.mips.len() as u32));
        let array = size.and_then(|size| match arrays.iter().position(|&(s, n)| s == size && n < MAX_LAYERS as u32) {
            Some(a) => Some(a),
            None if arrays.len() < MAX_ARRAYS => {
                arrays.push((size, 0));
                Some(arrays.len() - 1)
            }
            None => None,
        });
        places.push(array.map(|a| {
            arrays[a].1 += 1;
            (a as u32, arrays[a].1 - 1)
        }));
    }
    (places, arrays.into_iter().map(|(size, _)| size).collect())
}

/// The level of detail for coordinates that change by `dx` from one pixel
/// to the next across the screen and by `dy` down it (in texture units:
/// 1 = the whole image), on a texture whose largest level is `size`:
/// log2 of the longer of the two steps in texels (the isotropic rule).
/// `shaders.hlsl` works it out the same way from `ddx_fine` / `ddy_fine`.
pub fn level_of_detail(size: (u32, u32), dx: [f32; 2], dy: [f32; 2]) -> f32 {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (ax, ay, bx, by) = (dx[0] * w, dx[1] * h, dy[0] * w, dy[1] * h);
    0.5 * (ax * ax + ay * ay).max(bx * bx + by * by).log2()
}

/// The texture's linear RGBA at coordinates (`u`, `v`) and level of detail
/// `lod`: clamped to the chain (NaN counts as 0), then two levels blended
/// by the fraction in 8-bit steps, each read bilinearly.
pub fn sample(t: &Texture, u: f32, v: f32, lod: f32) -> [f32; 4] {
    sample_as(t, u, v, lod, linear)
}

/// [`sample`] for a data image (a normal, occlusion or metal/rough map):
/// every channel is its byte over 255, as the card's `UNORM` view reads it.
pub fn sample_data(t: &Texture, u: f32, v: f32, lod: f32) -> [f32; 4] {
    sample_as(t, u, v, lod, unorm)
}

fn sample_as(t: &Texture, u: f32, v: f32, lod: f32, decode: fn([u8; 4]) -> [f32; 4]) -> [f32; 4] {
    let last = (t.mips.len() - 1) as f32;
    let lod = lod.max(0.0).min(last);
    let level = lod.floor();
    let weight = steps_of_256(lod - level);
    let near = bilinear_as(&t.mips[level as usize], u, v, decode);
    if weight == 0 {
        return near;
    }
    let far = bilinear_as(&t.mips[level as usize + 1], u, v, decode);
    let f = weight as f32 / 256.0;
    std::array::from_fn(|i| near[i] + (far[i] - near[i]) * f)
}

/// One level read bilinearly at (`u`, `v`), wrapping at the edges.
#[cfg(test)]
pub fn bilinear(m: &Mip, u: f32, v: f32) -> [f32; 4] {
    bilinear_as(m, u, v, linear)
}

fn bilinear_as(m: &Mip, u: f32, v: f32, decode: fn([u8; 4]) -> [f32; 4]) -> [f32; 4] {
    let (x0, fx) = texel_and_weight(u, m.width);
    let (y0, fy) = texel_and_weight(v, m.height);
    let (x1, y1) = ((x0 + 1) % m.width, (y0 + 1) % m.height);
    let at = |x: u32, y: u32| decode(m.texels[(y * m.width + x) as usize]);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    let (fx, fy) = (fx as f32 / 256.0, fy as f32 / 256.0);
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        top + (bottom - top) * fy
    })
}

/// The first of the two texels a coordinate falls between (already wrapped
/// into `0..size`) and the weight of the second, in 256ths.
fn texel_and_weight(u: f32, size: u32) -> (u32, u32) {
    let wrapped = u - u.floor();
    let fixed = ((wrapped * size as f32 - 0.5) * 256.0).round() as i64;
    let texel = (fixed >> 8).rem_euclid(size as i64) as u32;
    (texel, (fixed & 255) as u32)
}

/// A fraction 0..1 as whole 256ths, rounded down.
fn steps_of_256(fraction: f32) -> u32 {
    ((fraction * 256.0) as u32).min(255)
}

/// One texel in linear light: RGB through the sRGB table, alpha as is.
fn linear(t: [u8; 4]) -> [f32; 4] {
    let table = srgb_to_linear();
    [table[t[0] as usize], table[t[1] as usize], table[t[2] as usize], t[3] as f32 / 255.0]
}

/// One texel of a data image: each byte over 255.
fn unorm(t: [u8; 4]) -> [f32; 4] {
    t.map(|b| b as f32 / 255.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A texture whose level 0 is `texels` (`w` x `h`) and whose smaller
    /// levels are 2x2 averages of the sRGB bytes. Good enough for tests:
    /// real images get their mips from the import step.
    pub fn texture(w: u32, h: u32, texels: Vec<[u8; 4]>) -> Texture {
        let mut mips = vec![Mip { width: w, height: h, texels }];
        while mips.last().is_some_and(|m| m.width > 1 || m.height > 1) {
            let m = mips.last().unwrap();
            let (nw, nh) = ((m.width / 2).max(1), (m.height / 2).max(1));
            let texels = (0..nw * nh)
                .map(|i| {
                    let (x, y) = (i % nw, i / nw);
                    let at = |dx: u32, dy: u32| {
                        m.texels[((y * 2 + dy).min(m.height - 1) * m.width + (x * 2 + dx).min(m.width - 1)) as usize]
                    };
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    std::array::from_fn(|c| ((four.iter().map(|t| t[c] as u32).sum::<u32>() + 2) / 4) as u8)
                })
                .collect();
            mips.push(Mip { width: nw, height: nh, texels });
        }
        Texture { mips }
    }

    /// One flat color, `w` x `h`.
    pub fn flat(w: u32, h: u32, c: [u8; 4]) -> Texture {
        texture(w, h, vec![c; (w * h) as usize])
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn the_srgb_table_matches_the_standard_at_known_values() {
        let t = srgb_to_linear();
        assert_eq!((t[0], t[255]), (0.0, 1.0));
        assert!((t[10] - 10.0 / 255.0 / 12.92).abs() < 1e-7, "the straight part");
        assert!((t[128] - 0.21586).abs() < 1e-4, "middle grey is about a fifth of the light");
        assert!(t.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_texel_centre_reads_that_texel_exactly() {
        let mut texels = vec![[0, 0, 0, 255]; 16];
        texels[5] = [255, 128, 10, 51];
        let tex = texture(4, 4, texels);
        let t = srgb_to_linear();
        // Texel (1, 1)'s centre is at (1.5 / 4, 1.5 / 4).
        let got = bilinear(&tex.mips[0], 1.5 / 4.0, 1.5 / 4.0);
        assert!(close(got, [1.0, t[128], t[10], 0.2]), "{got:?}");
    }

    #[test]
    fn halfway_between_two_texels_blends_them_in_linear_light() {
        let tex = texture(2, 1, vec![[0, 0, 0, 0], [255, 255, 255, 255]]);
        let got = bilinear(&tex.mips[0], 0.5, 0.5);
        assert!(close(got, [0.5; 4]), "linear halfway, not sRGB halfway: {got:?}");
        // A quarter texel on: weight 64 of 256.
        let got = bilinear(&tex.mips[0], 0.25 + 0.125, 0.5);
        assert!(close(got, [0.25; 4]), "{got:?}");
    }

    #[test]
    fn weights_come_in_steps_of_one_256th() {
        let tex = texture(2, 1, vec![[0, 0, 0, 0], [255, 255, 255, 255]]);
        // 0.3 of a texel from texel 0's centre: 76.8 / 256 rounds to 77.
        let got = bilinear(&tex.mips[0], (0.5 + 0.3) / 2.0, 0.5);
        assert!(close(got, [77.0 / 256.0; 4]), "{got:?}");
    }

    #[test]
    fn coordinates_wrap_around_the_edges() {
        let tex = texture(4, 2, (0..8).map(|i| [i * 30, 0, 0, 255]).collect());
        let m = &tex.mips[0];
        for (u, v) in [(0.1, 0.3), (0.9, 0.8), (0.0, 0.0), (0.37, 0.61)] {
            let a = bilinear(m, u, v);
            for (du, dv) in [(1.0, 0.0), (-3.0, 2.0), (17.0, -5.0)] {
                assert!(close(a, bilinear(m, u + du, v + dv)), "({u}, {v}) moved by ({du}, {dv})");
            }
        }
        // Left of texel 0's centre: half from the last texel of the row.
        let t = srgb_to_linear();
        let got = bilinear(m, 0.0, 0.25);
        assert!((got[0] - (t[0] + t[90]) / 2.0).abs() < 1e-6, "{got:?}");
    }

    #[test]
    fn the_level_of_detail_is_log2_of_the_longer_step_in_texels() {
        assert_eq!(level_of_detail((256, 256), [1.0 / 256.0, 0.0], [0.0, 1.0 / 256.0]), 0.0);
        assert_eq!(level_of_detail((256, 64), [4.0 / 256.0, 0.0], [0.0, 1.0 / 64.0]), 2.0);
        assert_eq!(level_of_detail((256, 256), [0.0, 0.0], [0.0, 8.0 / 256.0]), 3.0, "the longer step wins");
        assert_eq!(level_of_detail((64, 64), [0.0, 0.0], [0.0, 0.0]), f32::NEG_INFINITY);
    }

    #[test]
    fn trilinear_blends_two_levels_by_the_fraction() {
        // Level 0 white, level 1 black: the level of detail is the blend.
        let mut tex = flat(2, 2, [255, 255, 255, 255]);
        tex.mips[1].texels = vec![[0, 0, 0, 255]];
        let at = |lod: f32| sample(&tex, 0.3, 0.6, lod)[0];
        assert_eq!((at(-3.0), at(0.0), at(f32::NAN)), (1.0, 1.0, 1.0), "magnified: level 0");
        assert_eq!((at(1.0), at(7.0)), (0.0, 0.0), "past the chain: the last level");
        assert_eq!(at(0.5), 0.5);
        assert_eq!(at(0.3), 1.0 - 76.0 / 256.0, "the fraction rounds down to 256ths");
    }

    #[test]
    fn only_whole_chains_are_usable() {
        let good = flat(5, 3, [1, 2, 3, 4]);
        assert_eq!(good.mips.iter().map(|m| (m.width, m.height)).collect::<Vec<_>>(), [(5, 3), (2, 1), (1, 1)]);
        assert!(usable(&good));
        let mut short_texels = good.clone();
        short_texels.mips[1].texels.pop();
        let mut wrong_size = good.clone();
        wrong_size.mips[1].width = 3;
        assert!(!usable(&short_texels) && !usable(&wrong_size) && !usable(&Texture { mips: vec![] }));
        let mut partial = good;
        partial.mips.pop();
        assert!(usable(&partial), "a chain may stop early");
    }

    #[test]
    fn images_share_an_array_per_size_and_sizes_past_the_last_array_draw_as_missing() {
        let mut images: Vec<Texture> = (1..=MAX_ARRAYS as u32 + 1).map(|w| flat(w, 4, [9; 4])).collect();
        images.insert(1, Texture { mips: vec![] });
        images.push(flat(3, 4, [7; 4])); // the size of the third
        let (places, sizes) = arrays(&images);
        assert_eq!(places[..4], [Some((0, 0)), None, Some((1, 0)), Some((2, 0))], "unusable: missing");
        assert_eq!(places[MAX_ARRAYS + 1], None, "a 17th size: missing");
        assert_eq!(places[MAX_ARRAYS + 2], Some((2, 1)), "a size seen before: the next layer of its array");
        assert_eq!((sizes.len(), sizes[2]), (MAX_ARRAYS, (3, 4, 3)));
    }
}
