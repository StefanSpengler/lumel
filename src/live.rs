//! Live reload of a level file for the window. The window asks about twice a
//! second ([`LevelWatch::check`]); only the file's change time is looked at
//! unless it changed. A file that reads without errors replaces the world as
//! a fresh load: the camera and the clock stay, the score starts again, so
//! the result is exactly a fresh world started at that camera and clock. A
//! broken file keeps the old world and its first error until it is fixed.
//! The clock is never read here: the window decides when to look.
//!
//! The watch also keeps the text of the level running now: a recording
//! starts from a fresh load of it ([`LevelWatch::fresh`]), and one that a
//! reload ends gets a copy of it to replay in ([`keep_level_copy`]).

use lumel::control::Player;
use lumel::game::Game;
use std::path::Path;
use std::time::SystemTime;

/// A level file the window runs, and what it last saw of it.
pub struct LevelWatch {
    path: String,
    modified: Option<SystemTime>,
    /// The text of the level running now (what the world was loaded from).
    text: String,
    /// Its fingerprint (recordings store it).
    pub fingerprint: u64,
    /// The file's first error while it is broken (the window title shows it).
    pub error: Option<String>,
}

impl LevelWatch {
    /// Watches `path`, whose level is running now.
    pub fn new(path: &str) -> Result<LevelWatch, String> {
        let modified = modified(path);
        let text = std::fs::read_to_string(path).map_err(|e| format!("can't read level {path}: {e}"))?;
        let fingerprint = lumel::level::parse(&text).0.fingerprint(dir(path));
        Ok(LevelWatch { path: path.to_string(), modified, text, fingerprint, error: None })
    }

    /// The level file, as given.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// A fresh world of the level running now (not of the file, which may
    /// have changed since), and its fingerprint with the models as they are now.
    pub fn fresh(&mut self) -> Result<Game, String> {
        let (game, fingerprint) = build(&self.path, &self.text)?;
        self.fingerprint = fingerprint;
        Ok(game)
    }

    /// If the file changed since the last look and reads without errors,
    /// `game` becomes a fresh load of it and the player's clock restarts from
    /// its time (so it equals a new player there). Returns the text of the
    /// level it replaced if it reloaded.
    pub fn check(&mut self, game: &mut Game, player: &mut Player) -> Option<String> {
        let now = modified(&self.path);
        if now == self.modified {
            return None;
        }
        self.modified = now;
        let loaded = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("can't read level {}: {e}", self.path))
            .and_then(|text| build(&self.path, &text).map(|built| (text, built)));
        match loaded {
            Ok((text, (fresh, fingerprint))) => {
                *game = fresh;
                player.restart_clock();
                // Its slots are the old world's: what it stood on is something else now.
                player.walker.forget_world();
                (self.fingerprint, self.error) = (fingerprint, None);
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
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The folder model paths are read from.
fn dir(path: &str) -> &Path {
    Path::new(path).parent().unwrap_or(Path::new(""))
}

/// The world of the level `text` (from the file at `path`) and its fingerprint, or its first error.
fn build(path: &str, text: &str) -> Result<(Game, u64), String> {
    let (level, problems) = lumel::level::parse(text);
    if let Some(first) = problems.iter().find(|p| p.error) {
        return Err(format!("{path} {first}"));
    }
    let game = Game::from_level(&level, dir(path)).map_err(|e| format!("{path} {e}"))?;
    Ok((game, level.fingerprint(dir(path))))
}

/// Saves `text` (a level that was replaced) next to the level file at
/// `path`, as NAME-rec-N.lvl with the first free N, so a recording made in it
/// can still be replayed there (models load from the same folder). Returns
/// the copy's path, written the way `path` is.
pub fn keep_level_copy(path: &str, text: &str) -> Result<String, String> {
    let stem = Path::new(path).file_stem().map_or("level".into(), |s| s.to_string_lossy());
    for n in 1.. {
        let copy = dir(path).join(format!("{stem}-rec-{n}.lvl"));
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
    use lumel::control::{Input, Key};
    use lumel::render::RenderSettings;
    use std::time::Duration;

    const BEFORE: &str = "lumel level 1\nstart 0 1 8 0 0\nobject coin\n  shape box\n  at 0 1 4\n  size 0.5\n  \
        collectible\nobject lift\n  shape box\n  at 3 1 0\n  mover 3 4 0 2\n";
    const AFTER: &str = "lumel level 1\nstart 0 1 8 0 0\nobject coin\n  shape box\n  at 0 1 2\n  size 0.5\n  \
        collectible\nobject coin 2\n  shape box\n  at 0 1 -1\n  size 0.5\n  collectible\nobject maker\n  \
        at 0 1 -3\n  spawner 0.5 2 copy\nobject copy\n  shape box\n  size 0.5\n  collectible\n  template\n";

    /// A level file in its own folder under the system's temp folder.
    struct File(std::path::PathBuf);

    impl File {
        fn new(name: &str, text: &str) -> File {
            let dir = std::env::temp_dir().join(format!("lumel-live-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = File(dir.join("level.lvl"));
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

    fn start(file: &File) -> (Game, Player, LevelWatch) {
        let level = lumel::level::read(file.path()).unwrap().0;
        let game = Game::from_level(&level, Path::new("")).unwrap();
        (game, Player::new(level.start_camera(), 1.0, false), LevelWatch::new(file.path()).unwrap())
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
        let fresh_level = lumel::level::parse(AFTER).0;
        let mut fresh = Game::from_level(&fresh_level, Path::new("")).unwrap();
        let mut fresh_player = Player::new(player.camera, player.time(), player.paused);
        assert_eq!(player, fresh_player, "camera and clock kept");
        assert_eq!(watch.fingerprint, fresh_level.fingerprint(Path::new("")));
        for step in 0..200 {
            run(&mut game, &mut player, 1);
            run(&mut fresh, &mut fresh_player, 1);
            assert_eq!((game.summary(), player), (fresh.summary(), fresh_player), "step {step} after the reload");
        }
        assert!(game.score() >= 2, "the new coins are collected: {}", game.summary());
    }

    #[test]
    fn a_reload_forgets_what_the_walking_body_stood_on() {
        // Standing on a spinning platform; the reload moves it up and away.
        let spinner = |at: &str| {
            format!(
                "lumel level 1\nstart 0 1.651 0 0 0\nplayer walk\nobject spinner\n  shape box\n  at {at}\n  \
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
        assert_eq!(watch.fresh().unwrap().summary(), start(&File::new("broken-b", BEFORE)).0.summary(), "still");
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
        file.write("not a level", 0);
        assert!(watch.check(&mut game, &mut player).is_none() && watch.error.is_none(), "not read");
        assert_eq!(game.summary(), state);
    }

    #[test]
    fn a_copy_of_the_replaced_level_plays_the_recording_made_in_it() {
        let file = File::new("copy", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        let recorded = watch.fingerprint;
        file.write(AFTER, 1);
        let old = watch.check(&mut game, &mut player).unwrap();
        assert_ne!(watch.fingerprint, recorded, "the file is another level now");
        let copy = keep_level_copy(file.path(), &old).unwrap();
        assert!(copy.ends_with("level-rec-1.lvl"), "{copy}");
        let again = keep_level_copy(file.path(), &old).unwrap();
        assert!(again.ends_with("level-rec-2.lvl"), "never over another copy: {again}");
        let level = lumel::level::read(&copy).unwrap().0;
        assert_eq!(level.fingerprint(dir(&copy)), recorded, "the copy is the level it was recorded in");
    }
}
