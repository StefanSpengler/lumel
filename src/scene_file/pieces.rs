//! Pieces: reusable objects, each in its own `.piece` file, placed by any
//! number of scenes and other pieces. A door with its frame, hinge and panel
//! is written once and placed many times; editing the file changes every
//! door. The format is a scene's `object` blocks under the header
//! `lumel piece 1` (`parse_piece.rs`); the expansion into plain objects is
//! `expand.rs`; the running game spawns them (`game::pieces`).
//!
//! ```text
//! lumel piece 1                  pieces/door.piece
//! object frame                   the first object is the root: it has no parent line
//!   shape box                    and its place is where the piece is put
//!   size 1.4 0.1 0.2
//! object hinge                   every other object hangs from the root, or from the
//!   shape box                    object its parent line names; its at and turn are
//!   at -0.53 1.1 0.03            measured from that object (its place and its turn),
//!   size 0.04 2.1 0.04           its size is its own, in metres
//! object panel
//!   parent hinge                 turning the hinge swings the panel
//!   shape box
//!   at 0.52 0 -0.03
//!
//! object door3                   a scene (or another piece) places it:
//!   use pieces/door.piece        relative to this file's folder
//!   at 4 1 0                     lines on the placing object apply to the root
//!   panel.color 0.8 0.2 0.2      PART.LINE replaces that one line of a part
//!   hinge.turn 0 -60 0           (nested: lock.bolt.color 1 0 0)
//! ```
//!
//! # The design, and why (research: `outputs/super-search/2026-12-09-reusable-objects`)
//!
//! - **A live link, not a copy.** A placed piece stores only its `use` line
//!   and its overrides; the piece file is the source, read each time the
//!   scene is, so an edit reaches every placement. Engines that copy on place
//!   need every copy re-made by hand, and mass updates that skip changed
//!   copies leave stale ones behind.
//! - **Only differences, one line each.** An override replaces one whole
//!   line of one part; saving (`lumel format`, the studio) writes `use` and
//!   the overrides, never the expanded parts ([`crate::scene_file::read`]
//!   gives the file as written; only `read_with_images`, what runs, expands).
//!   One line per change diffs and merges as text.
//! - **Overrides always win and are kept**, even when equal to the piece
//!   (`check` warns `same_as_piece`): dropping equal values made another
//!   engine leak later edits to the piece into placements that had pinned them.
//! - **By name, never by position.** Parts are named, and paths are names
//!   (`door3.panel`); overrides by list position shift silently when a list changes.
//! - **Loud errors.** A missing file (with the closest name), an override
//!   naming a part the piece no longer has (with the real ones), a cycle,
//!   nesting deeper than [`MAX_DEPTH`], two objects with one name: each is an
//!   error with its file, line and fix, where others keep stale overrides
//!   quietly or drop them with a debug-only warning. Names and paths over
//!   hidden IDs, so `lumel move-piece` ships with it: it moves a file and
//!   rewrites every `use` naming it.
//! - **One concept.** A variant is a piece whose root uses another piece plus
//!   overrides; nesting is the same `use`. No exposed-parameter lists,
//!   removal of parts, IDs, apply-to-template, unlink, pooling or instancing
//!   in this first version (a part can be hidden: `PART.visible off`).
//!
//! What expands where: lines on the placing object replace the root's line
//! of the same keyword (lines that may repeat, like `tag` and `on`, are
//! added); paths inside a piece (models, images, scripts, uses, a spawn
//! command's piece) are relative to the piece file and are rewritten
//! relative to the scene; a script's `spawn("x.piece")` is relative to the
//! scene running it, wherever the script is attached; `trigger`,
//! `spawner` and commands in a piece name its own parts, rewritten to their
//! full names. Sounds are the scene's (`emitter CUE` names a scene cue).
//! A physics body or walker in a piece starts where the piece puts it and
//! then moves by itself (it never hangs from anything).
//!
//! `parent` works in scenes too, and may name a placed piece's part
//! (`parent door3.panel`). A part's size is never stretched by its
//! parent's: a long thin hinge can carry a wide panel written in plain
//! metres (so `size` on a placed piece sizes its root only). While the game
//! runs, a part follows its parent as `attach` makes it follow; a parent
//! without a shape can be moved there but not turned, so a part meant to
//! turn (a hinge) has a shape.
//!
//! Files: `pieces.rs` (this: the lines, names, paths, [`Pieces`]),
//! `parse_piece.rs` (piece files: header, rules, check and format),
//! `expand.rs` (placing pieces: overrides, nesting, templates for spawning,
//! the checks across the expanded scene), `piece_tests.rs`.

use super::values::{bad, Bad};
use super::{Problem, Property, SceneFile, SceneFileObject};
use crate::math::Vec3;

/// The ending of piece files.
pub const EXTENSION: &str = ".piece";
/// How deep pieces may nest (a scene's `use` is the first level).
pub const MAX_DEPTH: usize = 8;

/// What placing a scene's pieces made (`expand.rs`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pieces {
    /// The scene's pieces are expanded: its objects hold every part, no `use` lines.
    pub expanded: bool,
    /// Every object name of the expanded scene, while a scene as written is
    /// checked ([`SceneFile::knows`]).
    pub names: Option<Vec<String>>,
    /// Each piece the scene places, in file order.
    pub placed: Vec<Placement>,
    /// The pieces scripts and commands spawn, each made once as templates.
    pub spawnable: Vec<Spawnable>,
}

/// One piece a scene places, and where each line of its parts came from (`inspect`).
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub name: String,
    /// The piece file, relative to the scene's folder.
    pub piece: String,
    /// The scene's line placing it.
    pub line: usize,
    /// Each part (the root first): its full name and its lines.
    pub parts: Vec<(String, Vec<LineFrom>)>,
}

/// A line of a placed part and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct LineFrom {
    pub text: String,
    /// The piece file it is written in, relative to the scene's folder;
    /// `None`: the scene's own line (an override, or the placing object's).
    pub file: Option<String>,
    /// Its line in that file.
    pub line: usize,
}

/// Every command of the scene (its `on` lines, objects' `on` and command
/// lines, `bind` lines) that spawns a piece file: its line and the file.
pub fn spawn_commands(scene_file: &SceneFile) -> Vec<(usize, String)> {
    use crate::control::bind::BindAction;
    use crate::control::command::Command;
    let rules = scene_file.rules.iter().map(|r| (r.line, &r.value.command));
    let objects = scene_file.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
        Property::On(rule) => Some((p.line, &rule.command)),
        Property::Do(command) => Some((p.line, command)),
        _ => None,
    });
    let binds = scene_file.binds.iter().filter_map(|b| match &b.value.action {
        BindAction::Command(c) => Some((b.line, c)),
        _ => None,
    });
    let spawns = rules.chain(objects).chain(binds).filter_map(|(line, c)| match c {
        Command::Spawn { template, .. } if template.to_ascii_lowercase().ends_with(EXTENSION) => {
            Some((line, template.clone()))
        }
        _ => None,
    });
    spawns.collect()
}

/// A piece the game can spawn while it runs: its parts are templates in the expanded scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Spawnable {
    /// Relative to the scene's folder, `/`-separated, as `spawn` names it.
    pub path: String,
    /// The file's name without `.piece`: copies are called STEM@N.
    pub stem: String,
    /// The template root's name (its parts are ROOT.PART).
    pub root: String,
    /// The parts that are templates in the piece itself (full names): a
    /// copy leaves them out, and what it spawns from them copies these.
    pub templates: Vec<String>,
}

/// A `use` line's file.
pub(super) fn piece_path(args: &[&str]) -> Result<String, Bad> {
    let path = args.join(" ");
    if path.is_empty() || !path.to_ascii_lowercase().ends_with(EXTENSION) {
        return Err(bad("syntax", "use needs a .piece file", "write it as use FILE.piece (relative to this file)"));
    }
    Ok(path)
}

/// A `PART.LINE ...` line: `path` names the part, `keyword` the line.
pub(super) fn override_line(path: &str, keyword: &str, args: &[&str]) -> Result<Property, Bad> {
    if path.split('.').any(str::is_empty) {
        let what = format!("'{path}.{keyword}' is not a part's line");
        return Err(bad("syntax", what, "write PART.LINE, like panel.color 1 0 0 (nested: lock.bolt.color 1 0 0)"));
    }
    if matches!(keyword, "use" | "parent") {
        let what = format!("{path}.{keyword}: a part's {keyword} line can't be changed where the piece is placed");
        return Err(bad("syntax", what, format!("change the {keyword} line in the piece file")));
    }
    let line = super::values::property(keyword, args)?;
    Ok(Property::Override { path: path.to_string(), line: Box::new(line) })
}

/// Whether `b` is the same line as `a` for the once-per-object rule: one
/// line per keyword, per clip name, and per part for overrides.
pub(super) fn same_line(a: &Property, b: &Property) -> bool {
    match (a, b) {
        (Property::Clip(a), Property::Clip(b)) => a.name.eq_ignore_ascii_case(&b.name),
        (Property::Override { path: p, line: a }, Property::Override { path: q, line: b }) => {
            p.eq_ignore_ascii_case(q) && same_line(a, b)
        }
        (Property::Override { .. }, _) | (_, Property::Override { .. }) => false,
        (a, b) => a.rank() == b.rank(),
    }
}

/// Whether `line` may be in an object again (`twice`: a [`same_line`] is there already).
pub(super) fn may_repeat(line: &Property, twice: bool) -> bool {
    match line {
        Property::Trigger { .. } | Property::Do(_) | Property::On(_) | Property::Tag(_) => true,
        Property::Override { line, .. } => may_repeat(line, twice),
        Property::Clip(_) => !twice,
        _ => false,
    }
}

/// The checks of `use`, `parent` and override lines one file can make alone.
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for o in &scene_file.objects {
        let placing = o.has("use");
        if placing && (o.name.contains('.') || o.name.contains(char::is_whitespace)) {
            let what = format!("'{}' places a piece, so its name is one word without dots", o.name);
            let fix = "rename it (its parts are called NAME.PART, like door3.panel)";
            found.push((o.line, bad("piece_name", what, fix), true));
        }
        for p in &o.properties {
            match &p.value {
                Property::Override { path, line } if !placing => {
                    let what =
                        format!("'{}' has {path}.{} but no use line, so it has no parts", o.name, line.keyword());
                    found.push((p.line, bad("no_piece", what, "add use FILE.piece, or drop the line"), true));
                }
                Property::Parent(name) if name.eq_ignore_ascii_case(&o.name) => {
                    let what = format!("'{}' can't hang from itself", o.name);
                    found.push((p.line, bad("parent_loop", what, "name another object"), true));
                }
                _ => {}
            }
        }
    }
    found
}

/// Each object's place in the world for objects with a `parent` line
/// (`None` for the rest, and for a parent that is missing or loops): its
/// own `at` and `turn` in its parent's frame (where it is and how it is
/// turned), through every parent above it; its `size` is its own (a part
/// is written in metres, never stretched by a long thin parent).
pub fn world_places(objects: &[SceneFileObject]) -> Vec<Option<(Vec3, Vec3, Vec3)>> {
    let index: std::collections::HashMap<String, usize> =
        objects.iter().enumerate().map(|(i, o)| (o.name.to_ascii_lowercase(), i)).collect();
    let parent = |o: &SceneFileObject| {
        o.get(|p| if let Property::Parent(n) = p { Some(n.to_ascii_lowercase()) } else { None })
            .and_then(|n| index.get(&n).copied())
    };
    let own = |o: &SceneFileObject| {
        let v = |k: &str, d: Vec3| {
            o.get(|p| match p {
                Property::At(v) | Property::Size(v) | Property::Turn(v) if p.keyword() == k => Some(*v),
                _ => None,
            })
            .unwrap_or(d)
        };
        (v("at", Vec3::ZERO), v("turn", Vec3::ZERO), v("size", Vec3::ONE))
    };
    let mut out: Vec<Option<(Vec3, Vec3, Vec3)>> = vec![None; objects.len()];
    for start in 0..objects.len() {
        if out[start].is_some() || parent(&objects[start]).is_none() {
            continue;
        }
        // The chain up to the first object without a parent (or one placed already).
        let mut chain = vec![start];
        while let Some(up) = parent(&objects[*chain.last().expect("never empty")]) {
            if chain.contains(&up) {
                chain.clear(); // a loop: `expand.rs` reports it
                break;
            }
            chain.push(up);
            if out[up].is_some() {
                break;
            }
        }
        let Some(&top) = chain.last() else { continue };
        let mut place = out[top].unwrap_or_else(|| own(&objects[top]));
        for &i in chain[..chain.len() - 1].iter().rev() {
            place = crate::game::child_place((place.0, place.1, Vec3::ONE), own(&objects[i]));
            out[i] = Some(place);
        }
    }
    out
}

/// `path` written in pack-style folder `dir` (`/`-separated, relative to
/// the scene's folder) as one path from the scene's folder, `.` and `..` worked out.
pub fn join(dir: &str, path: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The folder of a `/`-separated path (`""` for none).
pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// `to` (from the scene's folder) written relative to folder `from` (also from it).
pub fn relative(from: &str, to: &str) -> String {
    let from = join("", from);
    let a: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    let b: Vec<&str> = to.split('/').filter(|p| !p.is_empty()).collect();
    let same = a.iter().zip(&b).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).count();
    let mut out = vec![".."; a.len() - same];
    out.extend(&b[same..]);
    out.join("/")
}

/// The file's name without its folder and `.piece`.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.to_ascii_lowercase().ends_with(EXTENSION) {
        true => &name[..name.len() - EXTENSION.len()],
        false => name,
    }
}

/// Rewrites a piece's line written in folder `dir` so its paths (model,
/// image, script, use, a spawn command's piece) are relative to the scene's folder.
pub(super) fn rebase(line: &mut Property, dir: &str) {
    match line {
        Property::Shape(super::Shape::Model(p))
        | Property::Texture(p)
        | Property::Map { path: p, .. }
        | Property::Script(p)
        | Property::Use(p) => *p = join(dir, p),
        Property::Override { line, .. } => rebase(line, dir),
        Property::Do(command) | Property::On(super::Rule { command, .. }) => {
            if let crate::control::command::Command::Spawn { template, .. } = command {
                if super::parse_piece::is_piece(template) {
                    *template = join(dir, template);
                }
            }
        }
        _ => {}
    }
}

/// Renames every object `line` names (triggers, spawners, commands, parent)
/// that `to` knows: a piece's own part names become their full names.
pub(super) fn rename(line: &mut Property, to: &dyn Fn(&str) -> Option<String>) {
    let name = |n: &mut String| {
        if let Some(full) = to(n) {
            *n = full;
        }
    };
    match line {
        Property::Trigger { action, target } if *action != super::Action::Camera => name(target),
        Property::Spawner { template, .. } | Property::Parent(template) => name(template),
        Property::Do(c) => rename_command(c, to),
        Property::On(rule) => rename_command(&mut rule.command, to),
        Property::Override { line, .. } => rename(line, to),
        _ => {}
    }
}

/// Renames every object one command names that `to` knows (`rename` for a
/// line). A spawn of a piece file names a file, not an object, so it stays.
pub fn rename_command(command: &mut crate::control::command::Command, to: &dyn Fn(&str) -> Option<String>) {
    use crate::control::command::{Command, Place};
    let name = |n: &mut String| {
        if let Some(full) = to(n) {
            *n = full;
        }
    };
    match command {
        Command::SetObject { name: n, .. }
        | Command::AddObject { name: n, .. }
        | Command::Destroy(n)
        | Command::Detach(n)
        | Command::Start(n)
        | Command::Stop(n) => name(n),
        Command::Spawn { template, at } => {
            if !super::parse_piece::is_piece(template) {
                name(template);
            }
            if let Some(Place::Object(n)) = at {
                name(n);
            }
        }
        Command::Attach { child, parent } => {
            name(child);
            name(parent);
        }
        _ => {}
    }
}

/// A problem at `line` of the scene, saying where in a piece it is when it isn't in the scene itself.
pub(super) fn problem(line: usize, place: Option<&str>, (kind, what, fix): Bad, error: bool) -> Problem {
    let what = match place {
        Some(place) => format!("{place}: {what}"),
        None => what,
    };
    Problem { line, kind, what, fix, error }
}
