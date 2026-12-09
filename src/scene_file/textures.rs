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
//! Files are read on the calling thread; the images that need importing
//! are imported on all cores at once (`look_all`).
//!
//! Each file is read once per load: the `check` warnings, the world and the
//! fingerprint all use the same [`SceneFileTextures`] ([`image_reads`] counts).

use super::values::bad;
use super::{MapKind, Problem, Property, SceneFile};
use crate::render::sample::{arrays, MAX_ARRAYS};
use crate::texture::import::{import_as, Kind};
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
    /// One per object of the scene, in file order: its finish maps' images
    /// ([`super::MapKind`] order: normal, occlusion, metal-rough, emissive).
    pub maps: Vec<[Option<usize>; 4]>,
    /// Goes up each time an image's texture changes, so a renderer knows to upload again.
    pub version: u64,
    /// Model files read during this load's checks (empty once they are done).
    pub(super) models: super::models::Models,
}

/// One image file of a scene_file.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileImage {
    /// As written in the scene, relative to the scene file.
    pub path: String,
    /// What it is used as (a file used as two kinds is imported once for each).
    pub kind: Kind,
    /// `None` while the file is missing or isn't a usable PNG: draw the
    /// magenta and black checker instead.
    pub texture: Option<Texture>,
    /// Why the file can't be used right now (the old texture may still be kept).
    pub error: Option<String>,
    /// The change time and length of the file when it was last read.
    stamp: Option<(SystemTime, u64)>,
    /// Read again on the next look even if the stamp is the same (the last read failed).
    retry: bool,
    /// The bytes `texture` was made from (shared with `bytes`, not a copy).
    made_from: Option<Arc<[u8]>>,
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
        // Sorted by path, then kind: a scene of color images only keeps its old order.
        let mut paths: Vec<(&str, Kind)> = scene_file.objects.iter().flat_map(images_of).collect();
        paths.sort_unstable();
        paths.dedup();
        let mut images: Vec<SceneFileImage> = paths
            .iter()
            .map(|&(path, kind)| match old.images.iter().find(|i| i.path == path && i.kind == kind) {
                Some(kept) => SceneFileImage { retry: true, ..kept.clone() },
                None => SceneFileImage {
                    path: path.into(),
                    kind,
                    texture: None,
                    error: None,
                    stamp: None,
                    retry: true,
                    made_from: None,
                    bytes: None,
                },
            })
            .collect();
        look_all(&mut images, dir);
        let objects = scene_file
            .objects
            .iter()
            .map(|o| {
                let image = paths.binary_search(&(texture_of(o)?, Kind::Color)).ok()?;
                let tile = o.get(|p| if let Property::Tile { u, v } = p { Some([*u, *v]) } else { None });
                Some(Surface { image, tile: tile.unwrap_or([1.0, 1.0]) })
            })
            .collect();
        let maps = scene_file
            .objects
            .iter()
            .map(|o| {
                MapKind::ALL.map(|kind| {
                    let path = map_of(o, kind)?;
                    paths.binary_search(&(path, image_kind(kind))).ok()
                })
            })
            .collect();
        SceneFileTextures { images, objects, maps, version: old.version + 1, models: Default::default() }
    }

    /// The images for `Scene::textures`, in [`SceneFileTextures::images`] order
    /// (what [`Surface::image`] indexes); one that can't be read is an empty
    /// texture, which both renderers draw as the magenta and black checker.
    pub fn scene_textures(&self) -> Vec<Arc<Texture>> {
        let empty = Arc::new(Texture { mips: Vec::new() });
        let texture = |i: &SceneFileImage| i.texture.clone().map_or_else(|| empty.clone(), Arc::new);
        self.images.iter().map(texture).collect()
    }

    /// The bytes of the image at `path` as last read, if it could be read
    /// (the same file used as two kinds has the same bytes).
    pub(super) fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.images.iter().find(|i| i.path == path)?.bytes.as_deref()
    }

    /// Reads again the images whose files changed (see the module notes).
    /// Returns whether any texture changed.
    pub fn refresh(&mut self, dir: &Path) -> bool {
        let changed = look_all(&mut self.images, dir);
        if changed {
            self.version += 1;
        }
        changed
    }
}

/// Pixels imported at once at most (unless one image alone has more).
const MOST_PIXELS_AT_ONCE: usize = 1 << 25;

/// How many images import at once when the largest has `largest` pixels:
/// an import holds about 30 bytes a pixel at its peak (file bytes, texels,
/// level 0 in linear light), so as many as keep that near 1 GB, at least one,
/// at most one per core.
pub(super) fn at_once(largest: usize) -> usize {
    (MOST_PIXELS_AT_ONCE / largest.max(1)).clamp(1, crate::render::parallel::default_threads())
}

/// The pixel count a PNG's header claims (0 if it isn't one): only to plan how many import at once.
pub(super) fn pixels(bytes: &[u8]) -> usize {
    match bytes.get(16..24) {
        Some(h) if bytes.starts_with(b"\x89PNG") => {
            let side = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            side(&h[..4]).min(4096) * side(&h[4..]).min(4096)
        }
        _ => 0,
    }
}

/// Looks at every image's file (see [`SceneFileImage::read`]) on this
/// thread, then imports the changed ones on all cores at once (an image's
/// texture never depends on which thread made it). Whether any texture changed.
fn look_all(images: &mut [SceneFileImage], dir: &Path) -> bool {
    let jobs: Vec<(usize, Kind, Arc<[u8]>, bool)> = images
        .iter_mut()
        .enumerate()
        .filter_map(|(i, image)| image.read(dir).map(|(bytes, retried)| (i, image.kind, bytes, retried)))
        .collect();
    let threads = at_once(jobs.iter().map(|j| pixels(&j.2)).max().unwrap_or(0));
    let done = crate::render::parallel::run_each(jobs, threads, |(i, kind, bytes, retried)| {
        let imported = import_as(kind, &bytes);
        (i, bytes, retried, imported)
    });
    let mut changed = false;
    for (i, bytes, retried, imported) in done {
        changed |= images[i].imported(bytes, retried, imported);
    }
    changed
}

impl SceneFileImage {
    /// Reads the file if it changed or a retry is due, and returns its bytes
    /// (and whether this is the extra try) when they need importing.
    fn read(&mut self, dir: &Path) -> Option<(Arc<[u8]>, bool)> {
        let file = dir.join(&self.path);
        let stamp = std::fs::metadata(&file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        // The same stamp means this read is the one extra try after a failure.
        let retried = stamp == self.stamp;
        if retried && !self.retry {
            return None;
        }
        (self.stamp, self.retry) = (stamp, false);
        let bytes: Arc<[u8]> = match read_image(&file) {
            Ok(bytes) => bytes.into(),
            Err(e) => {
                self.bytes = None;
                self.failed(format!("can't read it: {e}"), retried);
                return None;
            }
        };
        self.bytes = Some(bytes.clone());
        if self.texture.is_some() && self.made_from.as_deref() == Some(&bytes[..]) {
            self.error = None;
            return None;
        }
        Some((bytes, retried))
    }

    /// Takes the import of `bytes`; whether the texture changed.
    fn imported(&mut self, bytes: Arc<[u8]>, retried: bool, imported: Result<Texture, String>) -> bool {
        match imported {
            Ok(texture) => {
                (self.texture, self.error, self.made_from) = (Some(texture), None, Some(bytes));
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

/// The image an object's `kind` map line names, if any.
fn map_of(o: &super::SceneFileObject, kind: MapKind) -> Option<&str> {
    o.properties.iter().find_map(|p| match &p.value {
        Property::Map { kind: k, path } if *k == kind => Some(path.as_str()),
        _ => None,
    })
}

/// How a map's image is read: normals and numbers as data, the emissive map as colors.
pub(super) fn image_kind(kind: MapKind) -> Kind {
    match kind {
        MapKind::Normal => Kind::Normal,
        MapKind::Occlusion | MapKind::MetalRough => Kind::Data,
        MapKind::Emissive => Kind::Color,
    }
}

/// Every image an object uses and as what.
fn images_of(o: &super::SceneFileObject) -> impl Iterator<Item = (&str, Kind)> {
    let maps = MapKind::ALL.into_iter().filter_map(move |k| Some((map_of(o, k)?, image_kind(k))));
    texture_of(o).map(|p| (p, Kind::Color)).into_iter().chain(maps)
}

/// A warning for each image of `textures` (a fresh load of `scene_file`) that
/// can't be used or is a size past the card's arrays, at the first line naming it.
pub(super) fn problems(scene_file: &SceneFile, textures: &SceneFileTextures) -> Vec<Problem> {
    let empty = Texture { mips: Vec::new() };
    let (places, _) = arrays(textures.images.iter().map(|i| i.texture.as_ref().unwrap_or(&empty)));
    let mut found: Vec<Problem> = Vec::new();
    let mut seen: Vec<(&str, Kind)> = Vec::new();
    for object in &scene_file.objects {
        for line in &object.properties {
            let (path, image) = match &line.value {
                Property::Texture(path) => (path.as_str(), Kind::Color),
                Property::Map { kind, path } => (path.as_str(), image_kind(*kind)),
                _ => continue,
            };
            if seen.contains(&(path, image)) {
                continue;
            }
            seen.push((path, image));
            let Some(i) = textures.images.iter().position(|i| i.path == path && i.kind == image) else { continue };
            let word = line.value.keyword();
            // A missing image shows the checker; a missing map is left out.
            let shows = if word == "texture" { "it shows a magenta and black checker" } else { "it is left out" };
            let (kind, what, fix) = match &textures.images[i] {
                SceneFileImage { error: Some(e), .. } => bad(
                    "missing_texture",
                    format!("{word} '{path}' can't be used ({e}), so {shows}"),
                    "put a PNG at that path (relative to the scene file), or fix the path",
                ),
                SceneFileImage { texture: Some(_), .. } if places[i].is_none() => bad(
                    "too_many_texture_sizes",
                    format!(
                        "{word} '{path}' is one image size more than the {MAX_ARRAYS} the graphics card holds, so \
                         {shows}"
                    ),
                    "give it the width and height of another image of the scene",
                ),
                _ => continue,
            };
            found.push(Problem { line: line.line, kind, what, fix, error: false });
        }
    }
    found
}
