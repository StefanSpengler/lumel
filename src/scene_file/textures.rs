//! The images a scene's objects wear: which object wears which image and how
//! often it repeats, each image imported once ([`SceneFileTextures`]), the
//! `check` warnings for images that can't be used, and keeping them current
//! while the window runs. Nothing here ever fails: an image that is missing
//! or can't be read has no texture, and the renderers draw a magenta and
//! black checker in its place until it can be read.
//!
//! Live reload ([`SceneFileTextures::refresh`]): a file is read again when its
//! change time or length moves. A read that fails (a half-written file)
//! keeps the old texture and is tried once more on the next look even if the
//! file looks the same; after that only a change makes it try again, so a
//! broken file is not decoded twice a second. Imports are keyed on the
//! file's bytes: a reload whose bytes didn't change keeps the texture it had.
//!
//! Each file is read once per load: the `check` warnings, the world and the
//! fingerprint all use the same [`SceneFileTextures`] ([`image_reads`] counts).

use super::values::bad;
use super::write::fnv1a;
use super::{Problem, Property, SceneFile};
use crate::render::sample::{arrays, MAX_ARRAYS};
use crate::texture::import::import;
use crate::texture::Texture;
use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

/// How many image files this thread has read so far (tests check that each
/// file is read once per load).
pub fn image_reads() -> usize {
    READS.with(Cell::get)
}

/// Reads one image file, counted in [`image_reads`].
pub(super) fn read_image(file: &Path) -> std::io::Result<Vec<u8>> {
    READS.with(|n| n.set(n.get() + 1));
    crate::assets::read(file)
}

/// Every image a scene uses, imported, and what each object wears.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFileTextures {
    /// Each image once, sorted by path (as the fingerprint hashes them).
    pub images: Vec<SceneFileImage>,
    /// One per object of the scene, in file order: what it wears, if anything.
    pub objects: Vec<Option<Surface>>,
    /// Goes up each time an image's texture changes, so a renderer knows to upload again.
    pub version: u64,
}

/// One image file of a scene_file.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileImage {
    /// As written in the scene, relative to the scene file.
    pub path: String,
    /// `None` while the file is missing or isn't a usable PNG: draw the
    /// magenta and black checker instead.
    pub texture: Option<Texture>,
    /// Why the file can't be used right now (the old texture may still be kept).
    pub error: Option<String>,
    /// The change time and length of the file when it was last read.
    stamp: Option<(SystemTime, u64)>,
    /// Read again on the next look even if the stamp is the same (the last read failed).
    retry: bool,
    /// The hash of the bytes `texture` was made from.
    hash: u64,
    /// The file's bytes as last read (`None` if it couldn't be read), for the fingerprint.
    bytes: Option<Arc<[u8]>>,
}

/// What one object wears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// Its image, an index into [`SceneFileTextures::images`].
    pub image: usize,
    /// Repeats across and down (`tile`, 1 by default).
    pub tile: [f32; 2],
}

impl SceneFileTextures {
    /// Imports every image of `scene_file` (paths relative to `dir`, the scene file's folder).
    pub fn load(scene_file: &SceneFile, dir: &Path) -> SceneFileTextures {
        SceneFileTextures::load_keeping(scene_file, dir, &SceneFileTextures::default())
    }

    /// Like [`SceneFileTextures::load`] for a reloaded scene, keeping the textures
    /// of `old` whose files didn't change, and the old texture of a file that
    /// can't be read right now.
    pub fn load_keeping(scene_file: &SceneFile, dir: &Path, old: &SceneFileTextures) -> SceneFileTextures {
        let mut paths: Vec<&str> = scene_file.objects.iter().filter_map(|o| texture_of(o)).collect();
        paths.sort_unstable();
        paths.dedup();
        let mut images: Vec<SceneFileImage> = paths
            .iter()
            .map(|&path| match old.images.iter().find(|i| i.path == path) {
                Some(kept) => SceneFileImage { retry: true, ..kept.clone() },
                None => SceneFileImage {
                    path: path.into(),
                    texture: None,
                    error: None,
                    stamp: None,
                    retry: true,
                    hash: 0,
                    bytes: None,
                },
            })
            .collect();
        for image in &mut images {
            image.look(dir);
        }
        let objects = scene_file
            .objects
            .iter()
            .map(|o| {
                let image = paths.binary_search(&texture_of(o)?).ok()?;
                let tile = o.get(|p| if let Property::Tile { u, v } = p { Some([*u, *v]) } else { None });
                Some(Surface { image, tile: tile.unwrap_or([1.0, 1.0]) })
            })
            .collect();
        SceneFileTextures { images, objects, version: old.version + 1 }
    }

    /// The images for `Scene::textures`, in [`SceneFileTextures::images`] order
    /// (what [`Surface::image`] indexes); one that can't be read is an empty
    /// texture, which both renderers draw as the magenta and black checker.
    pub fn scene_textures(&self) -> Vec<Arc<Texture>> {
        let empty = Arc::new(Texture { mips: Vec::new() });
        let texture = |i: &SceneFileImage| i.texture.clone().map_or_else(|| empty.clone(), Arc::new);
        self.images.iter().map(texture).collect()
    }

    /// The bytes of the image at `path` as last read, if it could be read.
    pub(super) fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.images.iter().find(|i| i.path == path)?.bytes.as_deref()
    }

    /// Reads again the images whose files changed (see the module notes).
    /// Returns whether any texture changed.
    pub fn refresh(&mut self, dir: &Path) -> bool {
        let mut changed = false;
        for image in &mut self.images {
            changed |= image.look(dir);
        }
        if changed {
            self.version += 1;
        }
        changed
    }
}

impl SceneFileImage {
    /// Reads the file if it changed or a retry is due; whether the texture changed.
    fn look(&mut self, dir: &Path) -> bool {
        let file = dir.join(&self.path);
        let stamp = std::fs::metadata(&file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        // The same stamp means this read is the one extra try after a failure.
        let retried = stamp == self.stamp;
        if retried && !self.retry {
            return false;
        }
        (self.stamp, self.retry) = (stamp, false);
        let bytes: Arc<[u8]> = match read_image(&file) {
            Ok(bytes) => bytes.into(),
            Err(e) => {
                self.bytes = None;
                return self.failed(format!("can't read it: {e}"), retried);
            }
        };
        self.bytes = Some(bytes.clone());
        let hash = fnv1a(&bytes);
        if self.texture.is_some() && hash == self.hash {
            self.error = None;
            return false;
        }
        match import(&bytes) {
            Ok(texture) => {
                (self.texture, self.error, self.hash) = (Some(texture), None, hash);
                true
            }
            Err(e) => self.failed(e, retried),
        }
    }

    /// Keeps the old texture and tries once more next time, unless this was that try.
    fn failed(&mut self, error: String, retried: bool) -> bool {
        (self.error, self.retry) = (Some(error), !retried);
        false
    }
}

/// The image path an object names, if any.
fn texture_of(o: &super::SceneFileObject) -> Option<&str> {
    o.properties.iter().find_map(|p| if let Property::Texture(path) = &p.value { Some(path.as_str()) } else { None })
}

/// A warning for each image of `textures` (a fresh load of `scene_file`) that
/// can't be used or is a size past the card's arrays, at the first line naming it.
pub(super) fn problems(scene_file: &SceneFile, textures: &SceneFileTextures) -> Vec<Problem> {
    let empty = Texture { mips: Vec::new() };
    let (places, _) = arrays(textures.images.iter().map(|i| i.texture.as_ref().unwrap_or(&empty)));
    let mut found: Vec<Problem> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for object in &scene_file.objects {
        let Some(line) = object.properties.iter().find(|p| p.value.keyword() == "texture") else { continue };
        let Property::Texture(path) = &line.value else { continue };
        if seen.contains(&path.as_str()) {
            continue;
        }
        seen.push(path);
        let Some(i) = textures.images.iter().position(|i| i.path == *path) else { continue };
        let (kind, what, fix) = match &textures.images[i] {
            SceneFileImage { error: Some(e), .. } => bad(
                "missing_texture",
                format!("texture '{path}' can't be used ({e}), so it shows a magenta and black checker"),
                "put a PNG at that path (relative to the scene file), or fix the path",
            ),
            SceneFileImage { texture: Some(_), .. } if places[i].is_none() => bad(
                "too_many_texture_sizes",
                format!(
                    "texture '{path}' is one image size more than the {MAX_ARRAYS} the graphics card holds, so \
                     it shows a magenta and black checker"
                ),
                "give it the width and height of another image of the scene",
            ),
            _ => continue,
        };
        found.push(Problem { line: line.line, kind, what, fix, error: false });
    }
    found
}
