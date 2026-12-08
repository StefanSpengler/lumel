//! The `unset_tag` warning of `check` and `doctor`: a tag a scene's scripts
//! use (`has_tag`, `tagged`, `first_tagged`, `untag`, a filter's `tags` or
//! `without`, written as texts) that nothing ever sets: no `tag` line on any
//! object or template, no `set object ... tags` command and no script
//! (`tag(obj, "x")`, `set(obj, "tags", "x")`, `obj.tags = "x"`). Such a
//! question quietly finds nothing, so it is almost always a typo; the
//! warning names the closest tag that is set. A tag made up while the game
//! runs (`tag(obj, "t" .. n)`) can't be seen here: such a warning is safe
//! to ignore.

use crate::control::command::{Command, ObjectValue, Value};
use crate::scene_file::{Problem, Property, SceneFile};
use crate::script::world_check::TagUse;
use std::path::Path;

/// The tags `command` sets (`set object NAME tags a b`).
fn set_by(command: &Command) -> Vec<String> {
    match command {
        Command::SetObject { prop: ObjectValue::Tags, value: Value::Name(words), .. } => {
            words.split_whitespace().filter(|w| *w != "none").map(str::to_ascii_lowercase).collect()
        }
        _ => Vec::new(),
    }
}

/// Every `unset_tag` warning of the scene (its scripts read from `dir`), at the script's `script` line.
pub fn problems(scene_file: &SceneFile, dir: &Path) -> Vec<Problem> {
    let mut set: Vec<String> = Vec::new();
    let mut scripts: Vec<(usize, &str)> = scene_file.script.iter().map(|s| (s.line, s.value.as_str())).collect();
    for object in &scene_file.objects {
        for p in &object.properties {
            match &p.value {
                Property::Tag(names) => set.extend(names.iter().cloned()),
                Property::Do(command) => set.extend(set_by(command)),
                Property::On(rule) => set.extend(set_by(&rule.command)),
                Property::Script(path) => scripts.push((p.line, path)),
                _ => {}
            }
        }
    }
    set.extend(scene_file.rules.iter().flat_map(|r| set_by(&r.value.command)));
    let mut seen: Vec<&str> = Vec::new();
    let mut uses: Vec<(usize, &str, TagUse)> = Vec::new();
    for (line, path) in scripts {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path);
        let Ok(text) = std::fs::read_to_string(dir.join(path)) else { continue };
        let compiled = crate::script::compile_knowing("check", &text, &crate::script::host::SCHEMA, &[]);
        set.extend(compiled.tags.set.iter().cloned());
        uses.push((line, path, compiled.tags));
    }
    set.sort_unstable();
    set.dedup();
    let mut found = Vec::new();
    for (line, path, tags) in uses {
        for (tag, at) in tags.used {
            if set.binary_search(&tag).is_ok() {
                continue;
            }
            let hint = crate::script::did_you_mean(&tag, set.iter().map(String::as_str));
            let what = format!("{path} line {at}: the tag '{tag}' is used, but no object or script ever sets it{hint}");
            let fix = format!("give an object a 'tag {tag}' line, or tag it in a script: tag(obj, \"{tag}\")");
            found.push(Problem { line, kind: "unset_tag", what, fix, error: false });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_used_but_never_set_is_named_with_the_closest_one() {
        let dir = std::env::temp_dir().join("lumel-tag-check");
        std::fs::create_dir_all(&dir).unwrap();
        let script = "function on_step()\n\
                      print(tagged(\"enemys\"))\n\
                      print(raycast(vec(0, 0, 0), vec(0, 0, 1), 5, {tags = [\"loot\"], without = [\"boss\"]}))\n\
                      tag(self, \"boss\")\n\
                      end\n";
        std::fs::write(dir.join("t.script"), script).unwrap();
        let text = "lumel scene 1\nscript t.script\nobject a\n  shape box\n  tag enemy\n  on touched set object self tags loot\n";
        let (scene_file, read) = crate::scene_file::parse(text);
        assert!(read.is_empty(), "{read:?}");
        let found = problems(&scene_file, &dir);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].line, found[0].kind, found[0].error), (2, "unset_tag", false));
        assert!(found[0].what.contains("t.script line 2: the tag 'enemys'"), "{found:?}");
        assert!(found[0].what.contains("did you mean enemy?"), "{found:?}");
    }
}
