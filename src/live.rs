//! Live reload of a scene file for the window. The window asks about twice a
//! second ([`SceneFileWatch::check`]); only the file's change time is looked at
//! unless it changed. A file that reads without errors replaces the world as
//! a fresh load: the camera and the clock stay, the score starts again, so
//! the result is exactly a fresh world started at that camera and clock. A
//! broken file keeps the old world and its first error until it is fixed.
//! The clock is never read here: the window decides when to look.
//!
//! Each look also reads again the scene's images that changed
//! ([`SceneFileTextures::refresh`]: a half-written image keeps the old texture
//! and is tried again next look), and a reload keeps the textures whose
//! files didn't change. The world itself never depends on them.
//!
//! The watch also keeps the text of the scene running now: a recording
//! starts from a fresh load of it ([`SceneFileWatch::fresh`]), and one that a
//! reload ends gets a copy of it to replay in ([`keep_scene_copy`]).
//!
//! In the window: a reload keeps the camera and clock
//! (`Player::restart_clock`) and resets the score, exactly a fresh world
//! started there (tested), still part of the same run: its saves folder,
//! its `keep` values and its scene name stay (`Game::carry_for_reload`); a broken file puts its first error in the title
//! until fixed. A reload ends a recording: it is saved pointing at a copy of
//! the old scene text, NAME-rec-N.scene next to the scene file, so it still replays;
//! the title says where. R in a scene starts a recording from a fresh load of
//! the running scene's text (which also refreshes the fingerprint with the
//! models as they are now) at the current camera and clock, as `play`
//! starts. The copies are git-ignored (`*-rec-N.scene`). Images read again go
//! into the game with `Game::set_textures`, and the card re-uploads them.
//! Each image file is read once per start or reload: `scene_file::read_with_images`,
//! `Game::from_scene_file_with` and `SceneFile::fingerprint_with` share it
//! (`scene_file::image_reads` counts reads; a test here checks it). (binary only)
//!
//! Script files are watched too: a saved `.script` that reads without errors
//! starts its scripts over in the running world (`Game::reload_script`:
//! their globals reset, the world, object properties and `set_value` values
//! stay); a broken one keeps the old script running and puts its first error
//! in the title until fixed. A recording made across a script reload won't
//! replay the same (the old script is not kept).

use lumel::control::Player;
use lumel::game::switch::Carry;
use lumel::game::Game;
use lumel::scene_file::{SceneFile, SceneFileTextures};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A scene file the window runs, and what it last saw of it.
pub struct SceneFileWatch {
    path: String,
    modified: Option<SystemTime>,
    /// The text of the scene running now (what the world was loaded from).
    text: String,
    /// Its fingerprint (recordings store it).
    pub fingerprint: u64,
    /// The file's first error while it is broken (the window title shows it).
    pub error: Option<String>,
    /// The images of the scene running now, kept current by [`SceneFileWatch::check`].
    pub textures: SceneFileTextures,
    /// The running world's script files and when each last changed (filled at the first look).
    scripts: Vec<(PathBuf, Option<SystemTime>)>,
    /// [`SceneFileWatch::error`] is a script's (a fixed script clears it).
    script_broken: bool,
}

impl SceneFileWatch {
    /// Watches `path`, whose scene is running now with the images `textures`
    /// (read once with the world; `None` reads them here).
    pub fn new(path: &str, textures: Option<SceneFileTextures>) -> Result<SceneFileWatch, String> {
        let modified = modified(path);
        let text = std::fs::read_to_string(path).map_err(|e| format!("can't read scene {path}: {e}"))?;
        let scene_file = lumel::scene_file::expand(&lumel::scene_file::parse(&text).0, dir(path)).0;
        let textures = textures.unwrap_or_else(|| SceneFileTextures::load(&scene_file, dir(path)));
        let fingerprint = lumel::ui::scene_fingerprint(&scene_file, dir(path), &textures);
        let (scripts, script_broken) = (Vec::new(), false);
        let path = path.to_string();
        Ok(SceneFileWatch { path, modified, text, fingerprint, error: None, textures, scripts, script_broken })
    }

    /// Reloads each of `game`'s scripts whose file changed since the last
    /// look (the first look only notes the times): a file without errors
    /// starts its scripts over in the running world; a broken one keeps the
    /// old script and puts its first error in [`SceneFileWatch::error`] until fixed.
    fn check_scripts(&mut self, game: &mut Game) {
        let files: Vec<PathBuf> = game.script_files().into_iter().map(|(_, full)| full.to_path_buf()).collect();
        if self.scripts.len() != files.len() || self.scripts.iter().zip(&files).any(|(s, f)| s.0 != *f) {
            self.scripts = files.into_iter().map(|f| (modified_at(&f), f)).map(|(m, f)| (f, m)).collect();
            return;
        }
        for i in 0..self.scripts.len() {
            let now = modified_at(&self.scripts[i].0);
            if now == self.scripts[i].1 {
                continue;
            }
            self.scripts[i].1 = now;
            let full = self.scripts[i].0.clone();
            let reloaded = std::fs::read_to_string(&full)
                .map_err(|e| format!("can't read script {}: {e}", full.display()))
                .and_then(|text| game.reload_script(&full, &text));
            match reloaded {
                Ok(_) => {
                    if std::mem::take(&mut self.script_broken) {
                        self.error = None;
                    }
                    if let Ok(scene_file) = scene_file_of(&self.path, &self.text) {
                        // Recordings from now on know the new script.
                        self.fingerprint = lumel::ui::scene_fingerprint(&scene_file, dir(&self.path), &self.textures);
                    }
                }
                Err(e) => {
                    self.error = Some(e.lines().next().unwrap_or("").to_string());
                    self.script_broken = true;
                }
            }
        }
    }

    /// The scene file, as given.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// A fresh world of the scene running now (not of the file, which may
    /// have changed since), and its fingerprint with the models as they are now.
    /// Its images are the watch's: none is read again.
    pub fn fresh(&mut self, carry: Carry) -> Result<Game, String> {
        let scene_file = scene_file_of(&self.path, &self.text)?;
        let game = game_of(&self.path, &scene_file, &self.textures, carry)?;
        self.fingerprint = lumel::ui::scene_fingerprint(&scene_file, dir(&self.path), &self.textures);
        Ok(game)
    }

    /// Reads again the scene's images that changed, then, if the file changed
    /// since the last look and reads without errors, `game` becomes a fresh
    /// load of it and the player's clock restarts from its time (so it equals
    /// a new player there). Returns the text of the scene it replaced if it reloaded.
    pub fn check(&mut self, game: &mut Game, player: &mut Player) -> Option<String> {
        if self.textures.refresh(dir(&self.path)) {
            // The renderers notice the new list and upload it again.
            game.set_textures(self.textures.scene_textures());
        }
        let now = modified(&self.path);
        if now == self.modified {
            self.check_scripts(game);
            return None;
        }
        self.modified = now;
        let loaded = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("can't read scene {}: {e}", self.path))
            .and_then(|text| scene_file_of(&self.path, &text).map(|scene_file| (text, scene_file)))
            .and_then(|(text, scene_file)| {
                // Each image is read once; one half-written right now keeps its old texture.
                let textures = SceneFileTextures::load_keeping(&scene_file, dir(&self.path), &self.textures);
                let fresh = game_of(&self.path, &scene_file, &textures, game.carry_for_reload());
                fresh.map(|fresh| (text, scene_file, textures, fresh))
            });
        match loaded {
            Ok((text, scene_file, textures, fresh)) => {
                *game = fresh;
                player.restart_clock();
                // Its slots are the old world's: what it stood on is something else now.
                player.walker.forget_world();
                // An old camera's look limits; the new scene's cameras set their own.
                player.pitch_limits = [-lumel::control::MAX_PITCH, lumel::control::MAX_PITCH];
                let fingerprint = lumel::ui::scene_fingerprint(&scene_file, dir(&self.path), &textures);
                (self.fingerprint, self.error, self.script_broken) = (fingerprint, None, false);
                self.textures = textures;
                // The fresh world read its scripts as they are now: the next look notes their times.
                self.scripts.clear();
                Some(std::mem::replace(&mut self.text, text))
            }
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
}

/// When the file last changed; `None` if it can't be looked at (gone, or being saved).
fn modified(path: &str) -> Option<SystemTime> {
    modified_at(Path::new(path))
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The folder model paths are read from.
fn dir(path: &str) -> &Path {
    Path::new(path).parent().unwrap_or(Path::new(""))
}

/// The scene file `text` (from the file at `path`), or its first error.
/// Its pieces placed: the world, its images and its fingerprint all come from that.
fn scene_file_of(path: &str, text: &str) -> Result<SceneFile, String> {
    let (written, mut problems) = lumel::scene_file::parse(text);
    let (scene_file, found) = lumel::scene_file::expand(&written, dir(path));
    problems.extend(found);
    match problems.iter().find(|p| p.error) {
        Some(first) => Err(format!("{path} {first}")),
        None => Ok(scene_file),
    }
}

/// The world of `scene_file` (from the file at `path`) wearing `textures`,
/// part of the run `carry` says (its saves, keep values).
fn game_of(path: &str, scene_file: &SceneFile, textures: &SceneFileTextures, carry: Carry) -> Result<Game, String> {
    Game::from_scene_file_carrying(scene_file, dir(path), textures, carry).map_err(|e| format!("{path} {e}"))
}

/// Saves `text` (a scene that was replaced) next to the scene file at
/// `path`, as NAME-rec-N.scene with the first free N, so a recording made in it
/// can still be replayed there (models load from the same folder). Returns
/// the copy's path, written the way `path` is.
pub fn keep_scene_copy(path: &str, text: &str) -> Result<String, String> {
    let stem = Path::new(path).file_stem().map_or("scene".into(), |s| s.to_string_lossy());
    for n in 1.. {
        let copy = dir(path).join(format!("{stem}-rec-{n}.scene"));
        if !copy.exists() {
            std::fs::write(&copy, text).map_err(|e| format!("can't write {}: {e}", copy.display()))?;
            return Ok(copy.to_string_lossy().into_owned());
        }
    }
    unreachable!("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumel::camera::Projection;
    use lumel::control::{Input, Key};
    use lumel::render::RenderSettings;
    use std::time::Duration;

    const BEFORE: &str = "lumel scene 1\nstart 0 1 8 0 0\nobject coin\n  shape box\n  at 0 1 4\n  size 0.5\n  \
        collectible\nobject lift\n  shape box\n  at 3 1 0\n  mover 3 4 0 2\n";
    const AFTER: &str = "lumel scene 1\nstart 0 1 8 0 0\nobject coin\n  shape box\n  at 0 1 2\n  size 0.5\n  \
        collectible\nobject coin 2\n  shape box\n  at 0 1 -1\n  size 0.5\n  collectible\nobject maker\n  \
        at 0 1 -3\n  spawner 0.5 2 copy\nobject copy\n  shape box\n  size 0.5\n  collectible\n  template\n";

    /// A scene file in its own folder under the system's temp folder.
    struct File(std::path::PathBuf);

    impl File {
        fn new(name: &str, text: &str) -> File {
            let dir = std::env::temp_dir().join(format!("lumel-live-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = File(dir.join("world.scene"));
            std::fs::write(&file.0, text).unwrap();
            file
        }
        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
        /// Writes `text` and moves the change time by `seconds` from what it was.
        fn write(&self, text: &str, seconds: i64) {
            let before = std::fs::metadata(&self.0).unwrap().modified().unwrap();
            std::fs::write(&self.0, text).unwrap();
            let shift = Duration::from_secs(seconds.unsigned_abs());
            let time = if seconds >= 0 { before + shift } else { before - shift };
            std::fs::File::options().write(true).open(&self.0).unwrap().set_modified(time).unwrap();
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    /// Starts as the window does: the scene's images are read once, for the checks, the world and the watch.
    fn start(file: &File) -> (Game, Player, SceneFileWatch) {
        let (scene_file, _, textures) = lumel::scene_file::read_with_images(file.path()).unwrap();
        let game = Game::from_scene_file_with(&scene_file, dir(file.path()), &textures).unwrap();
        let watch = SceneFileWatch::new(file.path(), Some(textures)).unwrap();
        (game, Player::new(scene_file.start_camera(), 1.0, false), watch)
    }

    fn run(game: &mut Game, player: &mut Player, steps: usize) {
        let mut settings = RenderSettings::default();
        for _ in 0..steps {
            lumel::game::advance(player, game, &Input::default().hold(Key::W), &mut settings);
        }
    }

    #[test]
    fn a_reload_at_step_n_equals_a_fresh_world_started_there() {
        let file = File::new("same", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        run(&mut game, &mut player, 70);
        assert_eq!(game.score(), 1, "the first world counts");
        file.write(AFTER, 1);
        assert_eq!(watch.check(&mut game, &mut player).as_deref(), Some(BEFORE), "it reloaded");
        assert!(watch.error.is_none());
        assert_eq!(game.score(), 0, "the score starts again");
        let fresh_file = lumel::scene_file::parse(AFTER).0;
        let mut fresh = Game::from_scene_file(&fresh_file, Path::new("")).unwrap();
        let mut fresh_player = Player::new(player.camera, player.time(), player.paused);
        assert_eq!(player, fresh_player, "camera and clock kept");
        assert_eq!(watch.fingerprint, fresh_file.fingerprint(Path::new("")));
        for step in 0..200 {
            run(&mut game, &mut player, 1);
            run(&mut fresh, &mut fresh_player, 1);
            assert_eq!((game.summary(), player), (fresh.summary(), fresh_player), "step {step} after the reload");
        }
        assert!(game.score() >= 2, "the new coins are collected: {}", game.summary());
    }

    #[test]
    fn a_reload_places_the_scenes_pieces() {
        let scene = |at: &str| format!("lumel scene 1\nstart 0 1 8 0 0\nobject p\n  use p.piece\n  at {at}\n");
        let file = File::new("pieces", &scene("0 0 0"));
        let piece = "lumel piece 1\nobject base\n  shape box\n\nobject top\n  shape box\n  at 0 1 0\n";
        std::fs::write(file.0.with_file_name("p.piece"), piece).unwrap();
        let (mut game, mut player, mut watch) = start(&file);
        assert!(game.find("p.top").is_some());
        file.write(&scene("2 0 0"), 1);
        assert!(watch.check(&mut game, &mut player).is_some(), "it reloaded");
        assert!(watch.error.is_none(), "{:?}", watch.error);
        let top = game.find("p.top").expect("the part, placed again");
        let at = game.property(top, lumel::control::command::ObjectValue::At).unwrap();
        assert_eq!(at, lumel::control::command::Value::Numbers([2.0, 1.0, 0.0, 0.0]));
        let placed = lumel::scene_file::read_with_images(file.path()).unwrap().0;
        assert_eq!(watch.fingerprint, placed.fingerprint(dir(file.path())));
    }

    #[test]
    fn a_reload_forgets_what_the_walking_body_stood_on() {
        // Standing on a spinning platform; the reload moves it up and away.
        let spinner = |at: &str| {
            format!(
                "lumel scene 1\nstart 0 1.651 0 0 0\nplayer walk\nobject spinner\n  shape box\n  at {at}\n  \
                 size 3 0.5 3\n  spin 0 90 0\nobject floor\n  shape box\n  at 0 -1.5 0\n  size 40 1 40\n"
            )
        };
        let file = File::new("walker", &spinner("0 -0.25 0.5"));
        let (mut game, mut player, mut watch) = start(&file);
        player.set_mode(game.mode());
        let mut settings = RenderSettings::default();
        for _ in 0..30 {
            lumel::game::advance(&mut player, &mut game, &Input::default(), &mut settings);
        }
        assert_eq!(player.walker.standing_on, Some(0), "riding the spinner");
        file.write(&spinner("6 3 0"), 1);
        assert!(watch.check(&mut game, &mut player).is_some());
        let (yaw, x, z) = (player.camera.yaw, player.camera.position.x, player.camera.position.z);
        lumel::game::advance(&mut player, &mut game, &Input::default(), &mut settings);
        assert_eq!((player.camera.yaw, player.camera.position.x, player.camera.position.z), (yaw, x, z), "not carried");
        assert_eq!((player.walker.standing_on, player.walker.platform_velocity), (None, lumel::math::Vec3::ZERO));
    }

    #[test]
    fn a_reload_moves_viewports_and_changes_lenses_and_hidden_layers() {
        let scene = |viewport: &str, projection: &str, hide: &str| {
            format!(
                "lumel scene 1\nstart 0 1.6 8 0 0\ncamera main\n  mode orbit\n  priority 1\ncamera map\n  \
                 mode top-down\n  projection {projection}\n  viewport {viewport}\n  show on\n  hide {hide}\n\
                 object roof\n  shape box\n  layer roof\nobject tree\n  shape ball\n  at 3 0 0\n  layer plants\n"
            )
        };
        let file = File::new("views", &scene("0.75 0 0.25 0.25", "orthographic", "roof"));
        let (mut game, mut player, mut watch) = start(&file);
        run(&mut game, &mut player, 2);
        let map = |game: &Game, player: &Player| game.panes(player, game.view(player), 1.0)[1];
        let before = map(&game, &player);
        assert_eq!((before.viewport.x, before.camera.projection, before.hide), (0.75, Projection::Orthographic, 1));
        file.write(&scene("0 0 0.5 0.5", "perspective", "plants"), 1);
        assert!(watch.check(&mut game, &mut player).is_some() && watch.error.is_none());
        run(&mut game, &mut player, 1);
        let after = map(&game, &player);
        assert_eq!((after.viewport.x, after.camera.projection, after.hide), (0.0, Projection::Perspective, 2));
    }

    #[test]
    fn a_broken_file_keeps_the_old_world_until_it_is_fixed() {
        let file = File::new("broken", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        let fingerprint = watch.fingerprint;
        run(&mut game, &mut player, 70);
        let (state, at) = (game.summary(), player);
        file.write(&BEFORE.replace("shape box", "shape cone"), 1);
        assert!(watch.check(&mut game, &mut player).is_none());
        assert_eq!((game.summary(), player, watch.fingerprint), (state, at, fingerprint), "nothing changed");
        let error = watch.error.clone().unwrap();
        assert!(error.contains("line 4: unknown shape 'cone'"), "the first error: {error}");
        assert_eq!(
            watch.fresh(Carry::default()).unwrap().summary(),
            start(&File::new("broken-b", BEFORE)).0.summary(),
            "still"
        );
        file.write(AFTER, 2);
        assert!(watch.check(&mut game, &mut player).is_some() && watch.error.is_none(), "fixed: it loads");
    }

    #[test]
    fn an_unchanged_file_is_not_read_again() {
        let file = File::new("unchanged", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        run(&mut game, &mut player, 70);
        let state = game.summary();
        assert!(watch.check(&mut game, &mut player).is_none(), "nothing new");
        // New text with the old change time: if it were read, it would be an error.
        file.write("not a scene", 0);
        assert!(watch.check(&mut game, &mut player).is_none() && watch.error.is_none(), "not read");
        assert_eq!(game.summary(), state);
    }

    #[test]
    fn changed_images_are_read_again_and_a_reload_keeps_the_rest() {
        let file = File::new("images", "");
        let folder = file.0.parent().unwrap();
        let image = |c: u8| lumel::png::encode_rgba(2, 2, &[[c, c, c, 255]; 4]);
        std::fs::write(folder.join("a.png"), image(10)).unwrap();
        std::fs::write(folder.join("b.png"), image(20)).unwrap();
        let scene = "lumel scene 1\nobject a\n  shape box\n  texture a.png\nobject b\n  shape box\n  texture b.png\n";
        file.write(scene, 0);
        let (mut game, mut player, mut watch) = start(&file);
        let texel =
            |w: &SceneFileWatch, i: usize| w.textures.images[i].texture.as_ref().map(|t| t.mips[0].texels[0][0]);
        assert_eq!((texel(&watch, 0), texel(&watch, 1)), (Some(10), Some(20)));
        let state = game.summary();

        let b = folder.join("b.png");
        let at = std::fs::metadata(&b).unwrap().modified().unwrap() + Duration::from_secs(1);
        std::fs::write(&b, image(30)).unwrap();
        std::fs::File::options().write(true).open(&b).unwrap().set_modified(at).unwrap();
        let version = watch.textures.version;
        assert!(watch.check(&mut game, &mut player).is_none(), "the scene itself didn't change");
        assert_eq!((texel(&watch, 0), texel(&watch, 1), watch.textures.version), (Some(10), Some(30), version + 1));
        assert_eq!(game.summary(), state, "the world never depends on the images");
        let drawn = |g: &Game, i: usize| g.scene().textures[i].mips.first().map(|m| m.texels[0][0]);
        assert_eq!((drawn(&game, 0), drawn(&game, 1)), (Some(10), Some(30)), "the scene draws the new image");

        // The scene moves on to a new image; the unchanged one is kept, the missing one has none.
        file.write(&scene.replace("b.png", "c.png"), 1);
        assert!(watch.check(&mut game, &mut player).is_some());
        let paths: Vec<_> = watch.textures.images.iter().map(|i| i.path.as_str()).collect();
        assert_eq!((paths, texel(&watch, 0), texel(&watch, 1)), (vec!["a.png", "c.png"], Some(10), None));
        assert_eq!((drawn(&game, 0), drawn(&game, 1)), (Some(10), None), "c.png is missing: an empty texture");
    }

    #[test]
    fn each_image_is_read_once_at_the_start_and_on_a_reload() {
        let file = File::new("reads", "");
        let folder = file.0.parent().unwrap();
        for (name, c) in [("a.png", 10), ("b.png", 20)] {
            std::fs::write(folder.join(name), lumel::png::encode_rgba(2, 2, &[[c, c, c, 255]; 4])).unwrap();
        }
        // A walk scene: its checks build the world too.
        let scene = "lumel scene 1\nplayer walk\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 20 1 20\n  \
            texture a.png\nobject b\n  shape box\n  at 3 1 0\n  texture b.png\nobject c\n  shape ball\n  texture a.png\n";
        file.write(scene, 0);
        let reads = lumel::scene_file::image_reads;
        let before = reads();
        let (mut game, mut player, mut watch) = start(&file);
        assert_eq!(reads() - before, 2, "checks, world, watch and fingerprint share one read of each image");
        let read_now = lumel::scene_file::read(file.path()).unwrap().0;
        assert_eq!(watch.fingerprint, read_now.fingerprint(dir(file.path())), "the same fingerprint as reading");

        file.write(&scene.replace("at 3 1 0", "at 4 1 0"), 1);
        let before = reads();
        assert!(watch.check(&mut game, &mut player).is_some(), "it reloaded");
        assert_eq!(reads() - before, 2, "a reload reads each image once");
        assert_eq!(game.scene().textures[1].mips[0].texels[0][0], 20, "and the world wears them");
        let before = reads();
        watch.fresh(Carry::default()).unwrap();
        assert_eq!(reads() - before, 0, "a recording's fresh world reads none");
    }

    #[test]
    fn a_copy_of_the_replaced_scene_plays_the_recording_made_in_it() {
        let file = File::new("copy", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        let recorded = watch.fingerprint;
        file.write(AFTER, 1);
        let old = watch.check(&mut game, &mut player).unwrap();
        assert_ne!(watch.fingerprint, recorded, "the file is another scene now");
        let copy = keep_scene_copy(file.path(), &old).unwrap();
        assert!(copy.ends_with("world-rec-1.scene"), "{copy}");
        let again = keep_scene_copy(file.path(), &old).unwrap();
        assert!(again.ends_with("world-rec-2.scene"), "never over another copy: {again}");
        let scene_file = lumel::scene_file::read(&copy).unwrap().0;
        assert_eq!(scene_file.fingerprint(dir(&copy)), recorded, "the copy is the scene it was recorded in");
    }

    #[test]
    fn a_saved_script_reloads_in_the_running_world_and_a_broken_one_keeps_the_old() {
        let scene = "lumel scene 1\nstart 0 1 8 0 0\nscript game.script\nobject box\n  shape box\n  at 0 1 0\n";
        let file = File::new("script", scene);
        let script = file.0.with_file_name("game.script");
        let save = |text: &str, seconds: u64| {
            std::fs::write(&script, text).unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + seconds);
            std::fs::File::options().write(true).open(&script).unwrap().set_modified(time).unwrap();
        };
        save("local n = 0\nfunction on_step() n = n + 1 set_value(\"n\", n) end\n", 0);
        let (mut game, mut player, mut watch) = start(&file);
        let n = |game: &Game| game.value_texts().into_iter().find(|v| v.0 == "n").unwrap().1;
        assert!(watch.check(&mut game, &mut player).is_none(), "the first look notes the script's time");
        run(&mut game, &mut player, 10);
        let fingerprint = watch.fingerprint;
        save("local n = 0\nfunction on_step( n = n + 1 end\n", 1);
        assert!(watch.check(&mut game, &mut player).is_none(), "a script reload is not a scene reload");
        assert!(watch.error.as_deref().is_some_and(|e| e.contains("game.script:line 2")), "{:?}", watch.error);
        run(&mut game, &mut player, 1);
        assert_eq!(n(&game), "11", "the old script runs on");
        let box_at = game.property(game.find("box").unwrap(), lumel::control::command::ObjectValue::At).unwrap();
        save("local n = 100\nfunction on_step() n = n + 1 set_value(\"n\", n) end\n", 2);
        watch.check(&mut game, &mut player);
        assert!(watch.error.is_none(), "fixed: {:?}", watch.error);
        assert_ne!(watch.fingerprint, fingerprint, "recordings from now on know the new script");
        run(&mut game, &mut player, 1);
        assert_eq!(n(&game), "101", "its globals started again");
        let still = game.property(game.find("box").unwrap(), lumel::control::command::ObjectValue::At).unwrap();
        assert_eq!(still, box_at, "the world stays");
    }
}
