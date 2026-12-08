//! What Properties shows for a row of the Scene tree that is not an object:
//! the scene's own lines, grouped as the tree names them (Environment,
//! Player, the script, a rule, the tracks, one track), each line as the file
//! writes it. They are shown here, changed in the file.

use super::rows::{PropRow, RowKind};
use lumel::scene_file::SceneFile;

/// The scene lines that are about the player and its controls.
const PLAYER: [&str; 7] = ["start", "player", "gravity", "push", "mouse", "cursor", "bind"];
/// The scene lines that are neither the environment nor the player's.
const OTHER: [&str; 12] = [
    "lumel",
    "script",
    "script-budget",
    "on",
    "timer",
    "ui",
    "sound",
    "music",
    "blend",
    "game",
    "save-version",
    "value",
];

/// The title, the kind's words and the rows for tree row `key` (`env`, `player`, `script`,
/// `rule K`, `tracks`, `track NAME`), or `None` for another key.
pub fn rows(file: &SceneFile, key: &str) -> Option<(String, &'static str, Vec<PropRow>)> {
    let text = file.to_text();
    // The lines above the first block (camera, track, object), each as keyword and the rest.
    let top: Vec<(&str, &str)> = text
        .lines()
        .take_while(|l| !["camera ", "track ", "object "].iter().any(|b| l.starts_with(b)))
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#') && !l.starts_with(' '))
        .map(|l| l.split_once(' ').unwrap_or((l, "")))
        .collect();
    let lines = |keep: &dyn Fn(&str) -> bool| -> Vec<PropRow> {
        top.iter().filter(|(k, _)| keep(k)).map(|(k, rest)| fixed(&sentence(k), k, rest)).collect()
    };
    Some(match key.split_once(' ').unwrap_or((key, "")) {
        ("env", _) => {
            let rows = lines(&|k| !PLAYER.contains(&k) && !OTHER.contains(&k));
            ("Environment".into(), "Scene", rows)
        }
        ("player", _) => ("Player".into(), "Scene", lines(&|k| PLAYER.contains(&k))),
        ("script", _) => {
            let rows = lines(&|k| k == "script" || k == "script-budget");
            ("Script".into(), "Scene", rows)
        }
        ("rule", k) => {
            let rule = file.rules.get(k.parse::<usize>().ok()?)?.value.to_string();
            let (event, rest) = rule.split_once(' ').unwrap_or((&rule, ""));
            (format!("on {event}"), "Rule", vec![fixed("Does", "on", rest)])
        }
        ("tracks", _) => {
            let rows = file.tracks.iter().map(|t| fixed(&t.name, "track", &summary(t))).collect();
            ("Tracks".into(), "Scene", rows)
        }
        ("track", name) => {
            let t = file.tracks.iter().find(|t| t.name == name)?;
            let rows = t.lines.iter().map(|l| {
                let line = l.value.text();
                let (k, rest) = line.split_once(' ').unwrap_or((&line, ""));
                fixed(&sentence(k), k, rest)
            });
            (t.name.clone(), "Track", rows.collect())
        }
        _ => return None,
    })
}

/// A track in a few words: what it moves and how many keys.
fn summary(t: &lumel::scene_file::SceneFileTrack) -> String {
    let keys = t.lines.iter().filter(|l| matches!(l.value, lumel::scene_file::TrackLine::Key(_))).count();
    let moves = t.lines.iter().find_map(|l| match &l.value {
        lumel::scene_file::TrackLine::Moves(o) => Some(format!("moves {o}, ")),
        _ => None,
    });
    format!("{}{keys} keys", moves.unwrap_or_default())
}

fn fixed(label: &str, keyword: &str, rest: &str) -> PropRow {
    PropRow {
        kind: RowKind::Fixed,
        label: label.into(),
        keyword: keyword.into(),
        fields: vec![("", rest.to_string())],
        unit: "",
        step: 0.0,
    }
}

/// A file word as a label: `fog-density` reads "Fog density".
fn sentence(word: &str) -> String {
    let mut s = word.replace('-', " ");
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_rows_show_their_lines_as_written() {
        let file = lumel::scene_file::read("scenes/lights.scene").unwrap().0;
        let (title, _, env) = rows(&file, "env").unwrap();
        assert_eq!(title, "Environment");
        let words: Vec<(&str, &str)> = env.iter().map(|r| (r.keyword.as_str(), r.fields[0].1.as_str())).collect();
        assert!(words.contains(&("sun", "off")) && words.contains(&("fog-density", "0")), "{words:?}");
        let (_, _, player) = rows(&file, "player").unwrap();
        assert_eq!(player.iter().map(|r| r.keyword.as_str()).collect::<Vec<_>>(), ["start", "player"]);
        let (title, kind, rule) = rows(&file, "rule 0").unwrap();
        assert_eq!(
            (title.as_str(), kind, rule[0].fields[0].1.as_str()),
            ("on start", "Rule", "attach cart lamp to cart")
        );
        let (_, _, tracks) = rows(&file, "tracks").unwrap();
        assert_eq!(tracks[0].fields[0].1, "moves sweeper, 3 keys");
        let (_, _, sweep) = rows(&file, "track sweep").unwrap();
        assert_eq!(sweep.len(), 6);
        assert!(rows(&file, "rule 9").is_none() && rows(&file, "object cart").is_none());
    }
}
