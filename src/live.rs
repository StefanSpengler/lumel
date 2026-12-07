//! Live reload of a level file for the window. The window asks about twice a
//! second ([`LevelWatch::check`]); only the file's change time is looked at
//! unless it changed. A file that reads without errors replaces the world as
//! a fresh load: the camera and the clock stay, the score starts again, so
//! the result is exactly a fresh world started at that camera and clock. A
//! broken file keeps the old world and its first error until it is fixed.
//! The clock is never read here: the window decides when to look.

use lumel::control::Player;
use lumel::game::Game;
use std::path::Path;
use std::time::SystemTime;

/// A level file the window runs, and what it last saw of it.
pub struct LevelWatch {
    path: String,
    modified: Option<SystemTime>,
    /// The fingerprint of the level running now (recordings store it).
    pub fingerprint: Option<u64>,
    /// The file's first error while it is broken (the window title shows it).
    pub error: Option<String>,
}

impl LevelWatch {
    /// Watches `path`, whose level is running now.
    pub fn new(path: &str) -> LevelWatch {
        let modified = modified(path);
        let fingerprint = lumel::level::read(path).ok().map(|(level, _)| level.fingerprint());
        LevelWatch { path: path.to_string(), modified, fingerprint, error: None }
    }

    /// If the file changed since the last look and reads without errors,
    /// `game` becomes a fresh load of it and the player's clock restarts from
    /// its time (so it equals a new player there). True if it reloaded.
    pub fn check(&mut self, game: &mut Game, player: &mut Player) -> bool {
        let now = modified(&self.path);
        if now == self.modified {
            return false;
        }
        self.modified = now;
        match load(&self.path) {
            Ok((fresh, fingerprint)) => {
                *game = fresh;
                player.restart_clock();
                (self.fingerprint, self.error) = (Some(fingerprint), None);
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
}

/// When the file last changed; `None` if it can't be looked at (gone, or being saved).
fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The world of the level at `path` and its fingerprint, or its first error.
fn load(path: &str) -> Result<(Game, u64), String> {
    let (level, problems) = lumel::level::read(path)?;
    if let Some(first) = problems.iter().find(|p| p.error) {
        return Err(format!("{path} {first}"));
    }
    let dir = Path::new(path).parent().unwrap_or(Path::new(""));
    Ok((Game::from_level(&level, dir).map_err(|e| format!("{path} {e}"))?, level.fingerprint()))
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
        (game, Player::new(level.start_camera(), 1.0, false), LevelWatch::new(file.path()))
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
        assert!(watch.check(&mut game, &mut player) && watch.error.is_none());
        assert_eq!(game.score(), 0, "the score starts again");
        let fresh_level = lumel::level::parse(AFTER).0;
        let mut fresh = Game::from_level(&fresh_level, Path::new("")).unwrap();
        let mut fresh_player = Player::new(player.camera, player.time(), player.paused);
        assert_eq!(player, fresh_player, "camera and clock kept");
        assert_eq!(watch.fingerprint, Some(fresh_level.fingerprint()));
        for step in 0..200 {
            run(&mut game, &mut player, 1);
            run(&mut fresh, &mut fresh_player, 1);
            assert_eq!((game.summary(), player), (fresh.summary(), fresh_player), "step {step} after the reload");
        }
        assert!(game.score() >= 2, "the new coins are collected: {}", game.summary());
    }

    #[test]
    fn a_broken_file_keeps_the_old_world_until_it_is_fixed() {
        let file = File::new("broken", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        let fingerprint = watch.fingerprint;
        run(&mut game, &mut player, 70);
        let (state, at) = (game.summary(), player);
        file.write(&BEFORE.replace("shape box", "shape cone"), 1);
        assert!(!watch.check(&mut game, &mut player));
        assert_eq!((game.summary(), player, watch.fingerprint), (state, at, fingerprint), "nothing changed");
        let error = watch.error.clone().unwrap();
        assert!(error.contains("line 4: unknown shape 'cone'"), "the first error: {error}");
        file.write(AFTER, 2);
        assert!(watch.check(&mut game, &mut player) && watch.error.is_none(), "fixed: it loads");
    }

    #[test]
    fn an_unchanged_file_is_not_read_again() {
        let file = File::new("unchanged", BEFORE);
        let (mut game, mut player, mut watch) = start(&file);
        run(&mut game, &mut player, 70);
        let state = game.summary();
        assert!(!watch.check(&mut game, &mut player), "nothing new");
        // New text with the old change time: if it were read, it would be an error.
        file.write("not a level", 0);
        assert!(!watch.check(&mut game, &mut player) && watch.error.is_none(), "not read");
        assert_eq!(game.summary(), state);
    }
}
