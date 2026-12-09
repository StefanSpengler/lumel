//! The textured stress world ([`build_textured`]) and its images, made in
//! code so the world needs no files: bricks, planks, tiles and rings, in
//! three sizes (so the card keeps three texture arrays), each with its mip
//! levels halved in linear light. The image import step makes real files'
//! mips; these only stand in.

use super::{build_stress, hash};
use crate::math::Vec3;
use crate::scene::Scene;
use crate::texture::{Mip, Texture};
use std::sync::Arc;

/// The stress world with an image on every object but the floor: one of
/// four, picked by the object's number, tinted a little by its old color,
/// once per metre (the planks twice).
pub fn build_textured(objects: usize) -> Scene {
    let mut s = build_stress(objects);
    s.textures = images();
    let count = s.objects.len() - 1;
    for (i, o) in s.objects[..count].iter_mut().enumerate() {
        let image = hash(i as u32, 9) % 4;
        let tile = if image == 1 { [2.0, 2.0] } else { [1.0, 1.0] };
        let tint = o.material.color * 0.4 + Vec3::splat(0.6);
        o.material.color = tint;
        o.material = o.material.clone().textured(image, tile);
    }
    s
}

/// Bricks (64x64), planks (128x64), tiles (32x32) and rings (64x64). Their
/// first levels are also `scenes/*.png` for `scenes/textured.scene` (a test keeps them in step).
pub fn images() -> Vec<Arc<Texture>> {
    [bricks(), planks(), tiles(), rings()].into_iter().map(Arc::new).collect()
}

fn bricks() -> Texture {
    image(64, 64, |x, y| {
        let row = y / 16;
        let shifted = x + if row % 2 == 1 { 16 } else { 0 };
        if y % 16 < 2 || shifted % 32 < 2 {
            return [200, 195, 185];
        }
        let shade = (mix(shifted / 32 + row * 7) % 40) as u8;
        [140 + shade, 58 + shade / 2, 44]
    })
}

fn planks() -> Texture {
    image(128, 64, |x, y| {
        if y % 16 == 0 {
            return [70, 45, 25];
        }
        let grain = (mix(y / 16 * 31 + x / 9) % 24) as u8;
        [150 + grain, 102 + grain / 2, 58]
    })
}

fn tiles() -> Texture {
    image(32, 32, |x, y| if x % 16 < 2 || y % 16 < 2 { [235, 235, 230] } else { [40, 90, 170] })
}

fn rings() -> Texture {
    image(64, 64, |x, y| {
        let (dx, dy) = (x as i32 - 32, y as i32 - 32);
        if (dx * dx + dy * dy) / 40 % 2 == 0 {
            [240, 240, 240]
        } else {
            [20, 20, 20]
        }
    })
}

/// The bricks' normal map (64x64, OpenGL style: +Y up): each brick a raised
/// face with a 3-texel bevel down into the mortar lines, slopes from
/// central differences of that height (wrapping, as the image repeats).
/// `scenes/bricks-normal.png` is this image (a test keeps them in step).
#[cfg(test)]
fn bricks_normal() -> (u32, u32, Vec<[u8; 4]>) {
    const SIZE: i32 = 64;
    let height = |x: i32, y: i32| {
        let (x, y) = (x.rem_euclid(SIZE), y.rem_euclid(SIZE));
        let row = y / 16;
        let shifted = (x + if row % 2 == 1 { 16 } else { 0 }) % 32;
        let (in_row, in_brick) = (y % 16, shifted);
        if in_row < 2 || in_brick < 2 {
            return 0.0;
        }
        // Texels to the nearest mortar edge, the bevel's 3 texels rising to the face.
        let edge = (in_row - 1).min(16 - in_row).min(in_brick - 1).min(32 - in_brick);
        (edge.min(3) as f32) / 3.0
    };
    let texels = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            let dx = (height(x + 1, y) - height(x - 1, y)) * 1.5;
            let dy = (height(x, y + 1) - height(x, y - 1)) * 1.5;
            // Rows run down the image: up is -y, so the slope up is -dy.
            let n = crate::math::Vec3::new(-dx, dy, 1.0).normalize();
            let byte = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            [byte(n.x), byte(n.y), byte(n.z), 255]
        })
        .collect();
    (SIZE as u32, SIZE as u32, texels)
}

/// A small integer hash, for the bricks' and planks' variation.
fn mix(n: u32) -> u32 {
    let x = n.wrapping_mul(0x9E37_79B1);
    (x ^ (x >> 15)).wrapping_mul(0x85EB_CA77) >> 8
}

/// A `w` x `h` image from `color(x, y)` (opaque sRGB), with its mips.
fn image(w: u32, h: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> Texture {
    let texels = (0..w * h).map(|i| {
        let [r, g, b] = color(i % w, i / w);
        [r, g, b, 255]
    });
    let mut mips = vec![Mip { width: w, height: h, texels: texels.collect() }];
    while let Some(next) = mips.last().filter(|m| m.width > 1 || m.height > 1).map(half) {
        mips.push(next);
    }
    Texture { mips }
}

/// The next mip: each texel the average of a 2x2 block in linear light (a
/// lone last row or column of an odd size is left out).
fn half(m: &Mip) -> Mip {
    let (w, h) = ((m.width / 2).max(1), (m.height / 2).max(1));
    let to_linear = crate::render::sample::srgb_to_linear();
    let texels = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let at = |dx: u32, dy: u32| {
                m.texels[((y * 2 + dy).min(m.height - 1) * m.width + (x * 2 + dx).min(m.width - 1)) as usize]
            };
            let block = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            let mut out = [255u8; 4];
            for (c, value) in out.iter_mut().enumerate().take(3) {
                let sum: f32 = block.iter().map(|t| to_linear[t[c] as usize]).sum();
                *value = to_srgb(sum / 4.0);
            }
            out
        })
        .collect();
    Mip { width: w, height: h, texels }
}

/// Linear light 0..1 to an sRGB byte.
fn to_srgb(c: f32) -> u8 {
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_textured_world_is_the_stress_world_with_an_image_on_every_object() {
        let (plain, textured) = (build_stress(300), build_textured(300));
        assert_eq!(textured.textures.len(), 4);
        let (objects, floor) = textured.objects.split_at(300);
        assert!(objects.iter().all(|o| o.material.is_textured()) && !floor[0].material.is_textured());
        assert!(plain.objects.iter().zip(&textured.objects).all(|(a, b)| a.position == b.position && a.mesh == b.mesh));
        let used: std::collections::BTreeSet<_> = objects
            .iter()
            .filter_map(|o| match o.material.pattern {
                crate::scene::Pattern::Texture(t) => Some(t.index),
                _ => None,
            })
            .collect();
        assert_eq!(used.len(), 4, "every image is used");
    }

    #[test]
    fn every_image_is_a_whole_chain_and_the_same_each_time() {
        let images = images();
        assert!(images.iter().all(|t| crate::render::sample::usable(t)));
        let sizes: Vec<_> = images.iter().map(|t| (t.mips[0].width, t.mips[0].height, t.mips.len())).collect();
        assert_eq!(sizes, [(64, 64, 7), (128, 64, 8), (32, 32, 6), (64, 64, 7)]);
        assert!(images.iter().zip(super::images()).all(|(a, b)| **a == *b));
    }

    #[test]
    fn the_scene_folders_brick_normal_map_is_the_one_made_here() {
        // UPDATE_PICTURES=1 writes it again after a change here.
        let (w, h, texels) = bricks_normal();
        let png = crate::png::encode_rgba(w, h, &texels);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/scenes/bricks-normal.png");
        if std::env::var_os("UPDATE_PICTURES").is_some() {
            std::fs::write(path, &png).unwrap();
        }
        let file = crate::png::decode_rgba(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((file.width as u32, file.height as u32), (w, h));
        assert!(file.pixels == texels, "scenes/bricks-normal.png differs from bricks_normal()");
        // Flat on a brick's face, tilted toward the mortar at its edges.
        assert_eq!(texels[8 * 64 + 16], [128, 128, 255, 255]);
        assert!(texels[3 * 64 + 16][1] > 128, "the bevel under the mortar line above leans up the image");
        assert!(texels[13 * 64 + 16][1] < 128, "and the one above the mortar line below leans down");
    }

    #[test]
    fn mips_average_in_linear_light() {
        // Black and white texels halve to the middle of the light (188), not of the bytes (128).
        let checker = image(2, 2, |x, y| if (x + y) % 2 == 0 { [0; 3] } else { [255; 3] });
        assert_eq!(checker.mips[1].texels, [[188, 188, 188, 255]]);
        assert_eq!((to_srgb(0.0), to_srgb(1.0), to_srgb(0.5)), (0, 255, 188));
    }
}
