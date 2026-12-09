//! The built-ins that switch scenes and save (`load_scene`, `restart_scene`,
//! `scene`, `save`, `load`, `has_save`, `delete_save`, `saves`): each checks
//! its values and asks the [`Host`](super::host::Host); `game::switch` and
//! `game::saving` say what they do. Their help lines are [`HELP`].

use super::builtins::Ctx;
use super::value::Value;
use crate::help::{line, Section};

fn text<'v>(a: &'v [Value], i: usize, f: &str) -> Result<&'v str, String> {
    match a.get(i) {
        Some(Value::Str(s)) => Ok(s),
        other => Err(format!("{f} needs a text as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name())),
    }
}

pub fn load_scene(c: &mut Ctx, a: &[Value]) -> Result<Value, String> {
    c.host.load_scene(text(a, 0, "load_scene")?).map(|_| Value::Nil)
}

/// A scene a script may load (see [`scenes_loaded`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SceneLoad {
    /// `load_scene("NAME")` or `run("load-scene NAME")`.
    Named(String),
    /// `load_scene` with a name worked out while the game runs.
    WorkedOut,
    /// `run` with a command worked out while the game runs, which may load any scene.
    Command,
}

/// Every place in `source` that may load a scene, with its line: each
/// `load_scene` and each `run` whose command is `load-scene` or can't be
/// read before the game runs (`run("set camera fov " .. n)` starts with
/// another command, so it can't). What `lumel export` follows to find a
/// game's scenes.
pub fn scenes_loaded(source: &str) -> Result<Vec<(usize, SceneLoad)>, super::Problem> {
    use super::lexer::Tok;
    let tokens = super::lexer::lex(source)?;
    let mut found = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let next: Vec<Option<&Tok>> = (1..4).map(|k| tokens.get(i + k).map(|t| &t.tok)).collect();
        let load = match (&t.tok, &next[..]) {
            (Tok::Name(f), [Some(Tok::LParen), Some(Tok::Str(name)), Some(Tok::RParen)]) if f == "load_scene" => {
                SceneLoad::Named(name.clone())
            }
            // A joined name, or the function passed on.
            (Tok::Name(f), _) if f == "load_scene" => SceneLoad::WorkedOut,
            (Tok::Name(f), [Some(Tok::LParen), Some(Tok::Str(line)), Some(Tok::RParen)]) if f == "run" => {
                match crate::control::command::Command::parse_line(line) {
                    Ok(crate::control::command::Command::LoadScene(name)) => SceneLoad::Named(name),
                    _ => continue,
                }
            }
            // Joined, it is the first word that names the command.
            (Tok::Name(f), [Some(Tok::LParen), Some(Tok::Str(start)), _]) if f == "run" => {
                match start.split_whitespace().next() {
                    Some(word) if !word.eq_ignore_ascii_case("load-scene") && start.contains(char::is_whitespace) => {
                        continue
                    }
                    _ => SceneLoad::Command,
                }
            }
            (Tok::Name(f), _) if f == "run" => SceneLoad::Command,
            _ => continue,
        };
        found.push((t.line as usize, load));
    }
    Ok(found)
}

/// Every piece file `source` spawns by name, with its line: each
/// `spawn("FILE.piece", ...)` whose first value is written as text. The
/// scene makes these pieces ready when it loads (`scene_file::expand`) and
/// `lumel export` packs them; a script that can't be read names none.
pub fn pieces_spawned(source: &str) -> Vec<(usize, String)> {
    use super::lexer::Tok;
    let Ok(tokens) = super::lexer::lex(source) else { return Vec::new() };
    let piece = |s: &str| s.to_ascii_lowercase().ends_with(".piece");
    let spawns = tokens.windows(3).filter_map(|w| match (&w[0].tok, &w[1].tok, &w[2].tok) {
        (Tok::Name(f), Tok::LParen, Tok::Str(path)) if f == "spawn" && piece(path) => {
            Some((w[0].line as usize, path.clone()))
        }
        _ => None,
    });
    spawns.collect()
}

pub fn restart_scene(c: &mut Ctx, _: &[Value]) -> Result<Value, String> {
    c.host.restart_scene().map(|_| Value::Nil)
}

pub fn scene(c: &mut Ctx, _: &[Value]) -> Result<Value, String> {
    Ok(Value::text(&c.host.scene()))
}

pub fn save(c: &mut Ctx, a: &[Value]) -> Result<Value, String> {
    let slot = text(a, 0, "save")?;
    let names = match a.get(1) {
        None => None,
        Some(Value::List(l)) => {
            let items = l.0.borrow();
            let mut names = Vec::with_capacity(items.len());
            for item in items.iter() {
                match item {
                    Value::Str(s) => names.push(s.to_string()),
                    other => {
                        return Err(format!("save takes a list of value names, and it has a {}", other.ty().name()))
                    }
                }
            }
            Some(names)
        }
        Some(other) => return Err(format!("save needs a list of value names as value 2, got {}", other.ty().name())),
    };
    c.extra += 100; // a file is written and flushed
    c.host.save(slot, names.as_deref()).map(|_| Value::Nil)
}

pub fn load(c: &mut Ctx, a: &[Value]) -> Result<Value, String> {
    c.extra += 100;
    c.host.load(text(a, 0, "load")?).map(Value::Bool)
}

pub fn has_save(c: &mut Ctx, a: &[Value]) -> Result<Value, String> {
    c.host.has_save(text(a, 0, "has_save")?).map(Value::Bool)
}

pub fn delete_save(c: &mut Ctx, a: &[Value]) -> Result<Value, String> {
    c.host.delete_save(text(a, 0, "delete_save")?).map(Value::Bool)
}

pub fn saves(c: &mut Ctx, _: &[Value]) -> Result<Value, String> {
    let slots = c.host.saves();
    c.extra += slots.len() as u64 / 8;
    Ok(Value::list(slots.iter().map(|s| Value::text(s)).collect()))
}

/// Their lines in `lumel help script`.
pub const HELP: Section = Section {
    title: "Scenes and saves (a switch or load happens at the end of the step; the last one asked wins)",
    lines: &[
        line(
            "load_scene",
            "load_scene(NAME)",
            "the scene NAME (relative to this scene's folder; .scene may be left off) replaces this one; only \
             values with a keep line carry over",
            "load_scene(\"rooms/cellar\")",
        ),
        line(
            "restart_scene",
            "restart_scene()",
            "this scene starts again from its file; only keep values carry over",
            "restart_scene()",
        ),
        line(
            "scene",
            "scene() -> TEXT",
            "the running scene's name, from the game's folder, without .scene",
            "print(scene())",
        ),
        line(
            "save",
            "save(SLOT[, NAMES])",
            "writes every named value (or the LIST of names) and the scene into the save SLOT (letters, digits, - \
             and _); the old one is kept as a backup",
            "save(\"slot1\", [\"coins\"])",
        ),
        line(
            "load",
            "load(SLOT) -> BOOL",
            "false if SLOT has no save (a broken one also logs why); else its scene loads with its values set \
             (keep values carry over too) and on_save_loaded follows on_scene_loaded",
            "if load(\"slot1\") then print(\"loading\") end",
        ),
        line("has_save", "has_save(SLOT) -> BOOL", "whether SLOT has a save", "print(has_save(\"slot1\"))"),
        line(
            "delete_save",
            "delete_save(SLOT) -> BOOL",
            "deletes it and its backup; false if there was none",
            "delete_save(\"slot1\")",
        ),
        line("saves", "saves() -> LIST", "every slot with a save, sorted", "print(saves())"),
    ],
};

#[cfg(test)]
mod tests {
    #[test]
    fn named_and_worked_out_scenes_are_told_apart() {
        let source = "-- load_scene(\"comment\")\nfunction on_start()\n  load_scene(\"rooms/cellar\")\n  \
                      load_scene(\"a\" .. n)\n  print(\"load_scene(x)\")\nend\nlocal f = load_scene\n";
        use super::SceneLoad::{Command, Named, WorkedOut};
        let found = super::scenes_loaded(source).unwrap();
        assert_eq!(found, [(3, Named("rooms/cellar".into())), (4, WorkedOut), (7, WorkedOut)]);
        assert!(super::scenes_loaded("load_scene(\"never closed").is_err());
        let runs = "run(\"load-scene hall\")\nrun(\"set camera fov \" .. n)\nrun(\"play-track \" .. t)\n\
                    run(c)\nrun(\"load-scene \" .. n)\nrun(\"se\" .. \"t\")\nrun(\"emit go\")\n";
        let found = super::scenes_loaded(runs).unwrap();
        assert_eq!(found, [(1, Named("hall".into())), (4, Command), (5, Command), (6, Command)]);
    }
}
