//! Small pictures of the project's files for the Files panel's tiles: a
//! picture scaled to fit 64 x 64 (whole texels, so pixel art stays sharp),
//! a model drawn by Lumel's own processor renderer from the front, above and
//! to the right, cut to its outline and scaled so its tall side is 64. Each
//! is made once per file version (its path, size and change time) and kept
//! as a PNG in a cache folder, so the next studio reads it back at once.

use lumel::camera::Camera;
use lumel::math::Vec3;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The tile picture's longest side, in pixels.
pub const SIDE: usize = 64;
/// The side a model is drawn at before it is cut and scaled down (twice: smooth edges).
const DRAW: usize = 160;
/// Pictures bigger than this are not read for a tile (they show their icon).
const BIGGEST: u64 = 16 << 20;

/// A file's tile picture: the PNG to show, and a picture's own size in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    pub png: String,
    pub pixels: Option<(usize, usize)>,
}

/// The tile pictures made so far, by file.
pub struct Thumbs {
    dir: PathBuf,
    made: HashMap<PathBuf, Option<Thumb>>,
}

impl Thumbs {
    pub fn new(dir: PathBuf) -> Thumbs {
        Thumbs { dir, made: HashMap::new() }
    }

    /// Forgets what was made (files changed): each is made again, or read back from the cache.
    pub fn forget(&mut self) {
        self.made.clear();
    }

    /// The tile picture of `file`, if it was made (`None` inside: it can't have one).
    pub fn get(&self, file: &Path) -> Option<&Option<Thumb>> {
        self.made.get(file)
    }

    /// Makes `file`'s tile picture (a picture or a model), or reads it back from the cache.
    pub fn make(&mut self, file: &Path, kind: super::files::Kind) {
        use super::files::Kind;
        let thumb = (|| {
            let meta = std::fs::metadata(file).ok()?;
            if meta.len() > BIGGEST {
                return None;
            }
            let changed = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            let key = format!("{}|{}|{}", file.to_string_lossy(), meta.len(), changed.as_nanos());
            let png = self.dir.join(format!("{:016x}.png", fnv(key.as_bytes())));
            let size = self.dir.join(format!("{:016x}.size", fnv(key.as_bytes())));
            let png_text = png.to_string_lossy().replace('\\', "/");
            if png.exists() {
                let pixels = std::fs::read_to_string(&size).ok().and_then(|t| {
                    let (w, h) = t.trim().split_once(' ')?;
                    Some((w.parse().ok()?, h.parse().ok()?))
                });
                return Some(Thumb { png: png_text, pixels });
            }
            let (w, h, rgba, pixels) = match kind {
                Kind::Picture => {
                    let (w, h, rgba) = read_picture(file)?;
                    let (tw, th, small) = fit(w, h, &rgba);
                    (tw, th, small, Some((w, h)))
                }
                Kind::Model => {
                    let (w, h, rgba) = draw_model(file)?;
                    (w, h, rgba, None)
                }
                _ => return None,
            };
            std::fs::create_dir_all(&self.dir).ok()?;
            std::fs::write(&png, lumel::png::encode_rgba(w as u32, h as u32, &rgba)).ok()?;
            if let Some((pw, ph)) = pixels {
                std::fs::write(&size, format!("{pw} {ph}")).ok()?;
            }
            Some(Thumb { png: png_text, pixels })
        })();
        self.made.insert(file.to_path_buf(), thumb);
    }
}

/// A PNG or JPEG file's pixels.
fn read_picture(file: &Path) -> Option<(usize, usize, Vec<[u8; 4]>)> {
    let bytes = std::fs::read(file).ok()?;
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let i = lumel::jpeg::decode(&bytes, 4096).ok()?;
        return Some((i.width as usize, i.height as usize, i.pixels));
    }
    let i = lumel::png::decode_rgba_within(&bytes, 4096).ok()?;
    Some((i.width, i.height, i.pixels))
}

/// `w` x `h` pixels scaled to fit [`SIDE`] x [`SIDE`], each tile pixel one picture texel.
fn fit(w: usize, h: usize, rgba: &[[u8; 4]]) -> (usize, usize, Vec<[u8; 4]>) {
    let scale = SIDE as f32 / w.max(h).max(1) as f32;
    let (tw, th) = (((w as f32 * scale).round() as usize).max(1), ((h as f32 * scale).round() as usize).max(1));
    let mut out = Vec::with_capacity(tw * th);
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = ((x * w / tw).min(w - 1), (y * h / th).min(h - 1));
            out.push(rgba[sy * w + sx]);
        }
    }
    (tw, th, out)
}

/// A world holding only the model `file` (as object 0), lit by a sun from the front right.
fn model_world(file: &Path) -> Option<lumel::game::Game> {
    let dir = file.parent()?;
    let name = file.file_name()?.to_string_lossy().into_owned();
    let text = format!("lumel scene 1\nsun-angle 35 40\nobject m\n  shape model {name}\n");
    let (scene_file, problems) = lumel::scene_file::parse(&text);
    if problems.iter().any(|p| p.error) {
        return None;
    }
    lumel::game::Game::from_scene_file(&scene_file, dir).ok()
}

/// The box model `file` fills when placed at 0 0 0.
pub fn model_bounds(file: &Path) -> Option<lumel::math::Aabb> {
    model_world(file)?.scene().object_bounds(0, 0.0)
}

/// A model drawn on its own, cut to its outline (clear around it), its tall side [`SIDE`].
fn draw_model(file: &Path) -> Option<(usize, usize, Vec<[u8; 4]>)> {
    let game = model_world(file)?;
    let scene = game.scene();
    let b = scene.object_bounds(0, 0.0)?;
    let camera = Camera::framing(b.center(), b.radius().max(0.01), Vec3::new(0.6, 0.45, 1.0).normalize(), 1.0);
    let mut r = lumel::render::Renderer::new(DRAW, DRAW);
    r.render(scene, &camera, 0.0);
    let lit = r.pixels().to_vec();
    r.settings.view = lumel::render::View::Objects;
    r.render(scene, &camera, 0.0);
    let empty = r.pixels()[0];
    let inside: Vec<bool> = r.pixels().iter().map(|&p| p != empty).collect();
    // The outline's box, then that box scaled so its tall side is SIDE, 2x2 texels averaged per pixel.
    let (mut x0, mut y0, mut x1, mut y1) = (DRAW, DRAW, 0, 0);
    for y in 0..DRAW {
        for x in 0..DRAW {
            if inside[y * DRAW + x] {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let scale = SIDE as f32 / w.max(h) as f32;
    let (tw, th) = (((w as f32 * scale).round() as usize).max(1), ((h as f32 * scale).round() as usize).max(1));
    let mut out = Vec::with_capacity(tw * th);
    for ty in 0..th {
        for tx in 0..tw {
            let (mut sum, mut cover) = ([0u32; 3], 0u32);
            let (sx0, sx1) = (x0 + tx * w / tw, x0 + ((tx + 1) * w / tw).max(tx * w / tw + 1));
            let (sy0, sy1) = (y0 + ty * h / th, y0 + ((ty + 1) * h / th).max(ty * h / th + 1));
            let mut taps = 0u32;
            for y in sy0..sy1.min(DRAW) {
                for x in sx0..sx1.min(DRAW) {
                    taps += 1;
                    if inside[y * DRAW + x] {
                        let p = lit[y * DRAW + x];
                        sum = [sum[0] + (p >> 16 & 255), sum[1] + (p >> 8 & 255), sum[2] + (p & 255)];
                        cover += 1;
                    }
                }
            }
            let c = |v: u32| (v / cover.max(1)) as u8;
            out.push([c(sum[0]), c(sum[1]), c(sum[2]), (cover * 255 / taps.max(1)) as u8]);
        }
    }
    Some((tw, th, out))
}

/// FNV-1a: the cache name of a file version.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::super::files::Kind;
    use super::*;

    #[test]
    fn pictures_and_models_get_tile_pictures_that_are_kept() {
        let dir = std::env::temp_dir().join(format!("lumel_thumbs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut t = Thumbs::new(dir.clone());
        t.make(Path::new("scenes/frame9.png"), Kind::Picture);
        let frame = t.get(Path::new("scenes/frame9.png")).cloned().flatten().expect("a picture's tile");
        assert_eq!(frame.pixels, Some((24, 24)));
        let png = lumel::png::decode_rgba_within(&std::fs::read(&frame.png).unwrap(), 4096).unwrap();
        assert_eq!((png.width, png.height), (64, 64), "scaled up to fit 64");
        t.make(Path::new("scenes/models/crate.gltf"), Kind::Model);
        let model = t.get(Path::new("scenes/models/crate.gltf")).cloned().flatten().expect("a model's tile");
        let png = lumel::png::decode_rgba_within(&std::fs::read(&model.png).unwrap(), 4096).unwrap();
        assert_eq!(png.width.max(png.height), SIDE, "its tall side is 64");
        assert!(png.pixels[0][3] < 255 || png.pixels.iter().any(|p| p[3] == 0), "clear around the model");
        // A second studio reads them back from the cache.
        let mut again = Thumbs::new(dir.clone());
        again.make(Path::new("scenes/frame9.png"), Kind::Picture);
        assert_eq!(again.get(Path::new("scenes/frame9.png")).cloned().flatten(), Some(frame));
        t.make(Path::new("scenes/lights.scene"), Kind::Scene);
        assert_eq!(t.get(Path::new("scenes/lights.scene")), Some(&None), "a scene has its icon");
        std::fs::remove_dir_all(&dir).ok();
    }
}
