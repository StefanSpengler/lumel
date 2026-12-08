//! Which folder a game's saves go in. The window uses the player's own:
//! `Saved Games\Lumel\GAME` (Windows' known folder for it; games ship
//! there and Steam Cloud knows it), unless `--saves DIR` or the
//! `LUMEL_SAVES` variable names another (the files then go straight into
//! it). Headless commands (`play`, `check`, tests) never touch it: they get
//! a fresh throwaway folder in the temp folder, removed when the run ends,
//! unless given `--saves DIR`. Nothing here makes a folder; the first write does.

use super::Saves;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// Where a run's saves go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Where {
    /// The player's own folder (`LUMEL_SAVES` if set, else Saved Games\Lumel\GAME).
    Player,
    /// Exactly this folder (`--saves DIR`).
    Dir(PathBuf),
    /// A fresh folder in the temp folder, removed when the run ends.
    Throwaway,
}

/// The folder `Where::Player` means for `game`, if there is one.
pub fn player_dir(game: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("LUMEL_SAVES").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    saved_games().map(|root| root.join("Lumel").join(game))
}

#[cfg(windows)]
fn saved_games() -> Option<PathBuf> {
    crate::sys::files::saved_games()
}

#[cfg(not(windows))]
fn saved_games() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
}

/// The saves of `game` (already a checked name) at `place`.
pub fn saves(game: &str, place: &Where) -> Result<Saves, String> {
    match place {
        Where::Player => {
            let dir = player_dir(game).ok_or("Windows has no Saved Games folder here: use --saves DIR")?;
            Ok(Saves::new(dir, false))
        }
        Where::Dir(dir) => Ok(Saves::new(dir.clone(), false)),
        Where::Throwaway => Ok(throwaway()),
    }
}

/// A folder no other run uses, removed with the last game that holds it.
pub fn throwaway() -> Saves {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lumel-saves-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // a left-over of an earlier run with the same process number
    Saves::new(dir, true)
}

/// A game's name for its save folder: its `game` line, else the scene's
/// folder name, made safe (letters, digits, `-`, `_`, space; others become `_`).
pub fn game_name(line: Option<&str>, scene: &std::path::Path) -> String {
    let folder = || {
        let dir = scene.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let named = dir.components().rev().find_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        });
        named.unwrap_or_default()
    };
    let raw = line.map_or_else(folder, str::to_string);
    let safe: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let safe = safe.trim().trim_matches('.').to_string();
    if safe.is_empty() || super::check_slot(&safe.replace(' ', "_")).is_err() {
        "game".into()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_name_never_names_a_path() {
        let scene = std::path::Path::new("scenes/hub.scene");
        assert_eq!(game_name(Some("Coin Hunt"), scene), "Coin Hunt");
        assert_eq!(game_name(Some("../../Windows"), scene), "______Windows");
        assert_eq!(game_name(Some("con"), scene), "game");
        assert_eq!(game_name(Some("  "), scene), "game");
        assert_eq!(game_name(None, scene), "scenes", "the scene's folder");
    }

    #[test]
    fn throwaway_folders_differ_and_go_away() {
        let (a, b) = (throwaway(), throwaway());
        assert_ne!(a.dir(), b.dir());
        let dir = a.dir().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        drop(a);
        assert!(!dir.exists());
        let named = saves("x", &Where::Dir(dir.clone())).unwrap();
        assert_eq!(named.dir(), dir);
    }
}
