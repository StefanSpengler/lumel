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

/// Every `load_scene(...)` call in `source`: its line, and its scene's name
/// when written as one text (`None`: the name is worked out while the game
/// runs). What `lumel export` follows to find a game's scenes.
pub fn scenes_loaded(source: &str) -> Result<Vec<(usize, Option<String>)>, super::Problem> {
    use super::lexer::Tok;
    let tokens = super::lexer::lex(source)?;
    let mut found = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        if t.tok != Tok::Name("load_scene".into()) {
            continue;
        }
        // Anything but `load_scene("NAME")` (a joined name, the function passed on) is worked out later.
        let next: Vec<Option<&Tok>> = (1..4).map(|k| tokens.get(i + k).map(|t| &t.tok)).collect();
        let name = match next[..] {
            [Some(Tok::LParen), Some(Tok::Str(name)), Some(Tok::RParen)] => Some(name.clone()),
            _ => None,
        };
        found.push((t.line as usize, name));
    }
    Ok(found)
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
        let found = super::scenes_loaded(source).unwrap();
        assert_eq!(found, [(3, Some("rooms/cellar".to_string())), (4, None), (7, None)]);
        assert!(super::scenes_loaded("load_scene(\"never closed").is_err());
    }
}
