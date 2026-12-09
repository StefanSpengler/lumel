//! Tests for `texture` and `tile` in scenes: reading and writing them, their
//! problems, the images' warnings, importing, the fingerprint and live reload.

use super::write::{fnv1a, fnv1a_more};
use super::*;
use crate::png::encode_rgba;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A folder of its own under the system's temp folder, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("lumel-tex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).unwrap();
    }
    /// Writes `bytes` and sets the change time to `time`.
    fn write_at(&self, name: &str, bytes: &[u8], time: std::time::SystemTime) {
        self.write(name, bytes);
        std::fs::File::options().write(true).open(self.0.join(name)).unwrap().set_modified(time).unwrap();
    }
    fn modified(&self, name: &str) -> std::time::SystemTime {
        std::fs::metadata(self.0.join(name)).unwrap().modified().unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A small PNG of one color.
fn image(color: [u8; 4]) -> Vec<u8> {
    encode_rgba(4, 2, &[color; 8])
}

#[test]
fn imports_at_once_are_planned_from_the_headers() {
    // Big images import fewer at a time, so the memory they hold at once stays near 1 GB.
    assert_eq!(textures::pixels(&encode_rgba(30, 7, &[[0; 4]; 210])), 210);
    assert_eq!(textures::pixels(b"not a png at all, just bytes"), 0);
    assert_eq!(textures::at_once(4096 * 4096), 2);
    assert_eq!(textures::at_once(0), crate::render::parallel::default_threads());
    assert!(textures::at_once(2048 * 2048) <= 8);
}

#[test]
fn texture_and_tile_read_and_save_in_their_place() {
    let text =
        "lumel scene 1\n\nobject wall\n  tile 2 0.5  # twice across\n  roughness 0.55\n  texture bricks/red wall.png\n  \
                shape box\n  color 1 0.5 0.5\n\nobject floor\n  texture grass.png\n  tile 4\n  shape grid 10 4\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    let wall = scene_file.find("wall").unwrap();
    assert!(wall.properties.iter().any(|p| p.value == Property::Texture("bricks/red wall.png".into())));
    assert!(wall.properties.iter().any(|p| p.value == Property::Tile { u: 2.0, v: 0.5 }));
    let saved = scene_file.to_text();
    let wanted = "lumel scene 1\n\nobject wall\n  shape box\n  color 1 0.5 0.5\n  texture bricks/red wall.png\n  \
                  tile 2 0.5  # twice across\n  roughness 0.55\n\nobject floor\n  shape grid 10 4\n  texture grass.png\n  tile 4\n";
    assert_eq!(saved, wanted, "after color and checker, before the finish lines");
    assert_eq!(parse(&saved).0.to_text(), saved, "load then save gives the same bytes");
    assert!(!Property::Tile { u: 1.0, v: 1.0 }.is_part() && Property::Spin(Vec3::ZERO).is_part());
}

#[test]
fn bad_texture_and_tile_lines_name_their_line_kind_and_fix() {
    let head = "lumel scene 1\nobject a\n  shape box\n";
    for (more, line, kind, wanted, error) in [
        ("  texture\n", 4, "syntax", "this texture line doesn't read", true),
        ("  tile\n", 4, "syntax", "this tile line doesn't read", true),
        ("  tile 1 2 3\n", 4, "syntax", "this tile line doesn't read", true),
        ("  tile two\n", 4, "syntax", "'two' is not a number", true),
        ("  texture a.png\n  tile 0\n", 5, "out_of_range", "tile is 0", true),
        ("  texture a.png\n  tile 1 -2\n", 5, "out_of_range", "tile is -2", true),
        ("  texture a.png\n  texture b.png\n", 5, "duplicate_property", "texture is set twice", true),
        ("  checker 1 1 1 0 0 0 1\n  texture a.png\n", 5, "duplicate_property", "both checker and texture", true),
        ("  texture a.png\n  checker 1 1 1 0 0 0 1\n", 5, "duplicate_property", "both texture and checker", true),
        ("  tile 2\n", 4, "unused_tile", "a tile line but no texture", false),
    ] {
        let text = format!("{head}{more}");
        let problems = parse(&text).1;
        let p = problems.iter().find(|p| p.kind == kind && p.what.contains(wanted));
        let p = p.unwrap_or_else(|| panic!("{text:?}: wanted {kind} '{wanted}', got {problems:?}"));
        assert_eq!((p.line, p.error), (line, error), "{text:?}: {p:?}");
        assert!(!p.fix.is_empty(), "{p}");
    }
    let color_too = parse(&format!("{head}  color 1 0 0\n  texture a.png\n")).1;
    assert_eq!(color_too, [], "color multiplies the texture");
}

#[test]
fn check_warns_once_per_image_that_cant_be_used_and_the_scene_still_loads() {
    let folder = Folder::new("check");
    folder.write("good.png", &image([9, 9, 9, 255]));
    folder.write("broken.png", b"this is not a picture");
    folder.write(
        "world.scene",
        b"lumel scene 1\nobject a\n  shape box\n  texture good.png\nobject b\n  shape box\n  texture gone.png\n\
          object c\n  shape box\n  texture broken.png\nobject d\n  shape box\n  texture gone.png\n",
    );
    let (_, problems) = read(folder.0.join("world.scene").to_str().unwrap()).unwrap();
    let found: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(found, [(7, "missing_texture", false), (10, "missing_texture", false)], "{problems:?}");
    assert!(problems[0].what.contains("texture 'gone.png' can't be used (can't read it"), "{}", problems[0].what);
    assert!(problems[1].what.contains("'broken.png'") && problems[1].what.contains("not a PNG"), "{}", problems[1]);
    assert!(
        problems[0].what.contains("magenta and black checker") && problems[0].fix.contains("relative to the scene")
    );
}

#[test]
fn check_warns_about_an_image_size_past_the_cards_arrays() {
    let folder = Folder::new("sizes");
    let mut text = String::from("lumel scene 1\n");
    for w in 1..=17u32 {
        folder.write(&format!("w{w:02}.png"), &encode_rgba(w, 2, &vec![[9, 9, 9, 255]; (w * 2) as usize]));
        text += &format!("object o{w}\n  shape box\n  texture w{w:02}.png\n");
    }
    folder.write("world.scene", text.as_bytes());
    let (_, problems) = read(folder.0.join("world.scene").to_str().unwrap()).unwrap();
    let found: Vec<_> = problems.iter().map(|p| (p.line, p.kind, p.error)).collect();
    assert_eq!(found, [(52, "too_many_texture_sizes", false)], "the 17th size, on its texture line: {problems:?}");
    assert!(problems[0].what.contains("'w17.png'") && problems[0].what.contains("16"), "{}", problems[0]);
}

#[test]
fn every_image_is_imported_once_and_each_object_knows_its_own() {
    let folder = Folder::new("load");
    folder.write("b.png", &image([255, 0, 0, 255]));
    folder.write("a.png", &image([0, 0, 255, 255]));
    let scene_file = parse(
        "lumel scene 1\nobject one\n  shape box\n  texture b.png\n  tile 3\nobject plain\n  shape box\n\
         object two\n  shape ball\n  texture a.png\n  tile 1 2\nobject three\n  shape box\n  texture b.png\n\
         object four\n  shape box\n  texture nope.png\n",
    )
    .0;
    let textures = SceneFileTextures::load(&scene_file, &folder.0);
    let paths: Vec<_> = textures.images.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["a.png", "b.png", "nope.png"], "each once, sorted by path");
    let surface = |image, tile| Some(Surface { image, tile });
    assert_eq!(
        textures.objects,
        [surface(1, [3.0, 3.0]), None, surface(0, [1.0, 2.0]), surface(1, [1.0, 1.0]), surface(2, [1.0, 1.0])]
    );
    let blue = textures.images[0].texture.as_ref().unwrap();
    assert_eq!((blue.mips.len(), blue.mips[0].texels[0]), (3, [0, 0, 255, 255]));
    assert_eq!(textures.images[2].texture, None, "missing: the drawing shows the checker");
    assert!(textures.images[2].error.as_deref().unwrap().starts_with("can't read it"), "{:?}", textures.images[2]);
}

#[test]
fn map_lines_reach_the_material_each_image_read_as_its_kind() {
    use crate::texture::import::Kind;
    let folder = Folder::new("maps");
    folder.write("wall.png", &image([200, 100, 50, 255]));
    folder.write(
        "world.scene",
        b"lumel scene 1\nobject wall\n  shape box\n  texture wall.png\n  normal-map wall.png\n\
          object panel\n  shape box\n  tile 3\n  occlusion-map gone.png\n  emissive-map wall.png\n",
    );
    let (scene_file, problems) = read(folder.0.join("world.scene").to_str().unwrap()).unwrap();
    // A missing map is left out with a warning; a tile with only maps repeats them, no warning.
    let found: Vec<_> = problems.iter().map(|p| (p.line, p.kind)).collect();
    assert_eq!(found, [(9, "missing_texture")], "{problems:?}");
    assert!(problems[0].what.contains("occlusion-map 'gone.png'") && problems[0].what.contains("left out"));
    let textures = SceneFileTextures::load(&scene_file, &folder.0);
    let images: Vec<_> = textures.images.iter().map(|i| (i.path.as_str(), i.kind)).collect();
    // One file used as two kinds is imported once for each, sorted by path then kind.
    assert_eq!(images, [("gone.png", Kind::Data), ("wall.png", Kind::Color), ("wall.png", Kind::Normal)]);
    assert_eq!(textures.maps, [[Some(2), None, None, None], [None, Some(0), None, Some(1)]]);
    let scene = scene_file.build(&folder.0).unwrap();
    let (wall, panel) = (scene.objects[0].material.finish().maps, scene.objects[1].material.finish().maps);
    assert_eq!((wall.normal, wall.occlusion, wall.tile), (Some(2), None, [1.0, 1.0]));
    assert_eq!((panel.occlusion, panel.emissive, panel.normal, panel.tile), (Some(0), Some(1), None, [3.0, 3.0]));
}

#[test]
fn the_fingerprint_counts_each_image_once_and_scenes_without_images_keep_theirs() {
    let folder = Folder::new("print");
    let bytes = image([1, 2, 3, 255]);
    folder.write("wood.png", &bytes);
    let scene_file =
        parse("lumel scene 1\nobject a\n  shape box\n  texture wood.png\nobject b\n  shape box\n  texture wood.png\n")
            .0;
    let text = fnv1a(scene_file.to_text().as_bytes());
    let once = fnv1a_more(fnv1a_more(text, b"\ntexture wood.png\n"), &bytes);
    let before = scene_file.fingerprint(&folder.0);
    assert_eq!(before, once);
    folder.write("wood.png", &image([1, 2, 4, 255]));
    let changed = scene_file.fingerprint(&folder.0);
    std::fs::remove_file(folder.0.join("wood.png")).unwrap();
    let missing = scene_file.fingerprint(&folder.0);
    assert!(changed != before && missing != before && missing != changed);
    let plain = parse("lumel scene 1\n\nobject box\n  shape box\n  at 0 1 0\n").0;
    assert_eq!(plain.fingerprint(&folder.0), 0xca5b_dc33_737a_b775, "the pinned fingerprint of a scene without images");
}

#[test]
fn a_changed_image_is_read_again_and_a_half_written_one_keeps_the_old_texture() {
    let folder = Folder::new("refresh");
    let (red, green) = (image([255, 0, 0, 255]), image([0, 255, 0, 255]));
    folder.write("t.png", &red);
    let scene_file = parse("lumel scene 1\nobject a\n  shape box\n  texture t.png\n").0;
    let mut textures = SceneFileTextures::load(&scene_file, &folder.0);
    let texel = |t: &SceneFileTextures| t.images[0].texture.as_ref().map(|t| t.mips[0].texels[0]);
    assert_eq!((texel(&textures), textures.refresh(&folder.0)), (Some([255, 0, 0, 255]), false), "unchanged");
    let version = textures.version;

    // Half written: the old texture stays, with the error.
    let later = folder.modified("t.png") + Duration::from_secs(2);
    folder.write_at("t.png", &green[..green.len() / 2], later);
    assert!(!textures.refresh(&folder.0));
    assert_eq!(texel(&textures), Some([255, 0, 0, 255]), "the old texture is kept");
    assert!(textures.images[0].error.is_some());
    // Finished with the same change time and length as a broken copy would have: tried again anyway.
    let mut damaged = green.clone();
    damaged[20] ^= 0xff;
    folder.write_at("t.png", &damaged, later + Duration::from_secs(2));
    assert!(!textures.refresh(&folder.0));
    folder.write_at("t.png", &green, later + Duration::from_secs(2));
    assert!(textures.refresh(&folder.0), "the retry on the next look reads it");
    assert_eq!((texel(&textures), textures.images[0].error.as_deref()), (Some([0, 255, 0, 255]), None));
    assert_eq!(textures.version, version + 1, "the renderer knows to upload again");

    // A broken file is tried twice, then only after it changes.
    let mut damaged_red = red.clone();
    damaged_red[20] ^= 0xff;
    folder.write_at("t.png", &damaged_red, later + Duration::from_secs(4));
    assert!(!textures.refresh(&folder.0) && !textures.refresh(&folder.0));
    folder.write_at("t.png", &red, later + Duration::from_secs(4));
    assert!(!textures.refresh(&folder.0), "same change time and length: not read again");
    assert_eq!(texel(&textures), Some([0, 255, 0, 255]));
    folder.write_at("t.png", &red, later + Duration::from_secs(6));
    assert!(textures.refresh(&folder.0), "changed: read");
    assert_eq!(texel(&textures), Some([255, 0, 0, 255]));
}

#[test]
fn a_reloaded_scene_keeps_textures_whose_files_cant_be_read_right_now() {
    let folder = Folder::new("keep");
    folder.write("t.png", &image([7, 8, 9, 255]));
    let scene_file = parse("lumel scene 1\nobject a\n  shape box\n  texture t.png\n").0;
    let old = SceneFileTextures::load(&scene_file, &folder.0);
    std::fs::remove_file(folder.0.join("t.png")).unwrap();
    let moved = parse("lumel scene 1\nobject a\n  shape box\n  at 1 0 0\n  texture t.png\n  tile 2\n").0;
    let new = SceneFileTextures::load_keeping(&moved, &folder.0, &old);
    assert_eq!(new.images[0].texture, old.images[0].texture, "kept while the file is away");
    assert!(new.images[0].error.is_some());
    assert_eq!(new.objects, [Some(Surface { image: 0, tile: [2.0, 2.0] })]);
    assert!(new.version > old.version);
    assert_eq!(SceneFileTextures::load(&moved, Path::new(&folder.0)).images[0].texture, None, "a fresh load has none");
}
