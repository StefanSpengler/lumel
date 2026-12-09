//! Placing pieces: every object with a `use` line becomes the piece's
//! objects, named NAME (the root) and NAME.PART, with the placing object's
//! lines on the root and its overrides on the parts; nested pieces the same
//! way, inside out, so an outer file's line always wins over an inner one.
//! Each piece file is read once per expansion. The pieces scripts and
//! commands spawn are made once more as templates (the game copies them,
//! `game::pieces`). Then the checks only the expanded scene can make: two
//! objects with one name, a parent that isn't there or loops. Every problem
//! is at a line of the file being read, saying where inside a piece it is.

use super::pieces::{self, LineFrom, Pieces, Placement, Spawnable, MAX_DEPTH};
use super::values::bad;
use super::{property_text, Placed, Problem, Property, SceneFile, SceneFileObject};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// One object a placed piece makes, and where each of its lines came from (in step).
struct Part {
    object: SceneFileObject,
    from: Vec<LineFrom>,
}

/// Where a problem goes: a line of the file being read, and the place in a
/// piece file (`pieces/door.piece line 4`) when it is not that file's own line.
#[derive(Clone)]
struct Site {
    line: usize,
    place: Option<String>,
}

impl Site {
    fn inside(&self, file: &str, line: usize) -> Site {
        Site { line: self.line, place: Some(format!("{file} line {line}")) }
    }
}

struct Expander<'a> {
    /// The folder of the file being read, on disk (or in the game's pack).
    dir: &'a Path,
    /// Each piece file read, by its lowercase path: the piece, or why it can't be used.
    cache: HashMap<String, Result<Rc<SceneFile>, super::values::Bad>>,
    problems: Vec<Problem>,
}

/// The scene as it runs: every piece placed (see the module doc), and every
/// problem found doing it. A scene without pieces comes back as it was.
pub fn expand(scene_file: &SceneFile, dir: &Path) -> (SceneFile, Vec<Problem>) {
    expand_from(scene_file, dir, &[], true)
}

/// The problems of the pieces a piece file `me` (in `dir`) uses, at its own lines.
pub(super) fn check_piece(file: &SceneFile, dir: &Path, me: &str) -> Vec<Problem> {
    expand_from(file, dir, &[me.to_string()], false).1
}

/// [`expand`] inside the pieces `chain` (a piece checked alone: itself);
/// `spawns`: also make the templates of the pieces its scripts spawn.
fn expand_from(scene_file: &SceneFile, dir: &Path, chain: &[String], spawns: bool) -> (SceneFile, Vec<Problem>) {
    if scene_file.pieces.expanded {
        return (scene_file.clone(), Vec::new());
    }
    let mut x = Expander { dir, cache: HashMap::new(), problems: Vec::new() };
    let mut out = SceneFile { objects: Vec::new(), ..scene_file.clone() };
    let mut placed = Vec::new();
    for o in &scene_file.objects {
        let Some((line, path)) = o.properties.iter().find_map(|p| match &p.value {
            Property::Use(path) => Some((p.line, pieces::join("", path))),
            _ => None,
        }) else {
            out.objects.push(o.clone());
            continue;
        };
        let own: Vec<Placed<Property>> = o
            .properties
            .iter()
            .filter(|p| !matches!(p.value, Property::Use(_) | Property::Override { .. }))
            .cloned()
            .collect();
        let Some(mut parts) = x.place(&o.name, &path, &Site { line, place: None }, chain) else {
            out.objects.push(SceneFileObject { properties: own, ..o.clone() });
            continue;
        };
        let from = own.iter().map(|p| LineFrom { text: property_text(&p.value), file: None, line: p.line }).collect();
        lay(&mut parts[0], own, from);
        for p in &o.properties {
            if let Property::Override { path: part, line } = &p.value {
                let from = LineFrom { text: property_text(line), file: None, line: p.line };
                x.change(&mut parts, &o.name, part, line, from, &Site { line: p.line, place: None });
            }
        }
        let lines = parts.iter().map(|p| (p.object.name.clone(), p.from.clone())).collect();
        placed.push(Placement { name: o.name.clone(), piece: path, line, parts: lines });
        out.objects.extend(parts.into_iter().map(|p| p.object));
    }
    let spawnable = if spawns { x.templates(&mut out) } else { Vec::new() };
    x.across(scene_file, &out);
    out.pieces = Pieces { expanded: true, names: None, placed, spawnable };
    (out, x.problems)
}

/// Puts `lines` on `part` as a placing object's lines go on a root: each
/// replaces the part's line of the same keyword, or is added (lines that may repeat).
fn lay(part: &mut Part, lines: Vec<Placed<Property>>, from: Vec<LineFrom>) {
    for (line, from) in lines.into_iter().zip(from) {
        let at = part.object.properties.iter().position(|p| pieces::same_line(&p.value, &line.value));
        match at.filter(|_| !pieces::may_repeat(&line.value, true)) {
            Some(i) => (part.object.properties[i], part.from[i]) = (line, from),
            None => {
                part.object.properties.push(line);
                part.from.push(from);
            }
        }
    }
}

impl Expander<'_> {
    fn report(&mut self, site: &Site, b: super::values::Bad, error: bool) {
        self.problems.push(pieces::problem(site.line, site.place.as_deref(), b, error));
    }

    /// The piece at `path` (from the scene's folder), read once: a missing
    /// one is an error at each line using it; a broken one lists its own
    /// problems the first time, then one error at each other line using it.
    fn load(&mut self, path: &str, site: &Site) -> Option<Rc<SceneFile>> {
        let key = path.to_ascii_lowercase();
        if let Some(known) = self.cache.get(&key).cloned() {
            return known.map_err(|b| self.report(site, b, true)).ok();
        }
        let loaded = match crate::assets::read_to_string(self.dir.join(path)) {
            Err(_) => {
                let what = format!("the piece {path} is not there{}", self.nearby(path));
                let fix = "write its path relative to the file that uses it, or make the piece (lumel help scene)";
                let b = bad("missing_piece", what, fix);
                self.report(site, b.clone(), true);
                Err(b)
            }
            Ok(text) => {
                let (file, found) = super::parse_piece::parse_piece(&text);
                let broken = found.iter().any(|p| p.error);
                for p in found {
                    let b = (p.kind, p.what, p.fix);
                    self.problems.push(pieces::problem(
                        site.line,
                        Some(&format!("{path} line {}", p.line)),
                        b,
                        p.error,
                    ));
                }
                match broken {
                    true => {
                        Err(bad("broken_piece", format!("the piece {path} has errors"), "lumel check it and fix them"))
                    }
                    false => Ok(Rc::new(file)),
                }
            }
        };
        self.cache.insert(key, loaded.clone());
        loaded.ok()
    }

    /// " (did you mean F?)" for the piece file in `path`'s folder closest to it.
    fn nearby(&self, path: &str) -> String {
        let folder = pieces::folder(path);
        let Ok(entries) = std::fs::read_dir(self.dir.join(folder)) else { return String::new() };
        let names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| super::parse_piece::is_piece(n))
            .map(|n| pieces::join(folder, &n))
            .collect();
        crate::script::did_you_mean(path, names.iter().map(String::as_str))
    }

    /// The objects the piece at `path` makes placed as `name`, or `None` if
    /// it can't be (the problem is reported). `chain`: the pieces it is inside of.
    fn place(&mut self, name: &str, path: &str, site: &Site, chain: &[String]) -> Option<Vec<Part>> {
        if chain.iter().any(|c| c.eq_ignore_ascii_case(path)) {
            let what = format!("{path} uses itself: {} > {path}", chain.join(" > "));
            self.report(site, bad("piece_cycle", what, "remove one use line of the loop"), true);
            return None;
        }
        if chain.len() >= MAX_DEPTH {
            let what = format!("pieces nest more than {MAX_DEPTH} deep: {} > {path}", chain.join(" > "));
            self.report(
                site,
                bad("piece_depth", what, "place some of them side by side instead of inside each other"),
                true,
            );
            return None;
        }
        let piece = self.load(path, site)?;
        let dir = pieces::folder(path).to_string();
        let inner: Vec<String> = chain.iter().cloned().chain([path.to_string()]).collect();
        // A part's name (or PART.MORE, inside a nested piece) as it is called once placed.
        let full = |n: &str| -> Option<String> {
            let (head, more) = n.split_once('.').map_or((n, None), |(h, m)| (h, Some(m)));
            let i = piece.objects.iter().position(|o| o.name.eq_ignore_ascii_case(head))?;
            let base = if i == 0 { name.to_string() } else { format!("{name}.{}", piece.objects[i].name) };
            Some(more.map_or(base.clone(), |m| format!("{base}.{m}")))
        };
        let mut out = Vec::new();
        for (i, o) in piece.objects.iter().enumerate() {
            let mut part = Part {
                object: SceneFileObject {
                    name: full(&o.name)?,
                    line: site.line,
                    notes: Default::default(),
                    properties: Vec::new(),
                },
                from: Vec::new(),
            };
            for p in o.properties.iter().filter(|p| !matches!(p.value, Property::Use(_) | Property::Override { .. })) {
                let mut value = p.value.clone();
                pieces::rebase(&mut value, &dir);
                pieces::rename(&mut value, &full);
                part.from.push(LineFrom { text: property_text(&value), file: Some(path.to_string()), line: p.line });
                part.object.properties.push(Placed { line: site.line, notes: Default::default(), value });
            }
            if i > 0 && !o.has("parent") {
                let value = Property::Parent(name.to_string());
                part.from.push(LineFrom { text: property_text(&value), file: Some(path.to_string()), line: o.line });
                part.object.properties.push(Placed { line: site.line, notes: Default::default(), value });
            }
            let Some((use_line, sub)) = o.properties.iter().find_map(|p| match &p.value {
                Property::Use(sub) => Some((p.line, pieces::join(&dir, sub))),
                _ => None,
            }) else {
                out.push(part);
                continue;
            };
            // A part placing a piece: its own lines go on that piece's root, its overrides on its parts.
            let Some(mut nested) = self.place(&part.object.name, &sub, &site.inside(path, use_line), &inner) else {
                out.push(part);
                continue;
            };
            let root = part.object.name.clone();
            lay(&mut nested[0], part.object.properties, part.from);
            for p in &o.properties {
                if let Property::Override { path: to, line } = &p.value {
                    let mut line = line.as_ref().clone();
                    pieces::rebase(&mut line, &dir);
                    pieces::rename(&mut line, &full);
                    let text = property_text(&line);
                    let from = LineFrom { text, file: Some(path.to_string()), line: p.line };
                    self.change(&mut nested, &root, to, &line, from, &site.inside(path, p.line));
                }
            }
            out.extend(nested);
        }
        Some(out)
    }

    /// An override: `line` replaces the line of the part `to` of the piece placed as `root`.
    fn change(&mut self, parts: &mut [Part], root: &str, to: &str, line: &Property, from: LineFrom, site: &Site) {
        let target = format!("{root}.{to}");
        let Some(part) = parts.iter_mut().find(|p| p.object.name.eq_ignore_ascii_case(&target)) else {
            let names: Vec<&str> = parts[1..].iter().map(|p| &p.object.name[root.len() + 1..]).collect();
            let what = format!(
                "'{root}' has no part '{to}'{} (its parts: {})",
                crate::script::did_you_mean(to, names.iter().copied()),
                names.join(", ")
            );
            let fix = "write one of its parts before the dot; lines for the root go on the placing object itself";
            return self.report(site, bad("missing_part", what, fix), true);
        };
        if !pieces::may_repeat(line, false) {
            if let Some(i) = part.object.properties.iter().position(|p| p.value == *line) {
                let was = &part.from[i];
                let file = was.file.as_deref().unwrap_or("this file");
                let what = format!("{to}.{} is what {file} line {} already says", property_text(line), was.line);
                let fix = "drop it to follow the piece, or keep it to pin this value";
                self.report(site, bad("same_as_piece", what, fix), false);
            }
        }
        lay(part, vec![Placed { line: site.line, notes: Default::default(), value: line.clone() }], vec![from]);
    }

    /// Makes each piece the scene's scripts and commands spawn, once, as
    /// templates named by its path, until no new one turns up (a spawned
    /// piece's scripts may spawn others).
    fn templates(&mut self, out: &mut SceneFile) -> Vec<Spawnable> {
        let mut made: Vec<Spawnable> = Vec::new();
        let mut read: Vec<String> = Vec::new();
        let mut tried: Vec<String> = Vec::new();
        loop {
            let mut wanted: Vec<(String, Site)> = Vec::new();
            for (line, command) in super::pieces::spawn_commands(out) {
                wanted.push((command, Site { line, place: None }));
            }
            let scripts: Vec<(usize, String)> = out
                .script
                .iter()
                .map(|s| (s.line, s.value.clone()))
                .chain(out.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
                    Property::Script(s) => Some((p.line, s.clone())),
                    _ => None,
                }))
                .collect();
            for (line, script) in scripts {
                if read.iter().any(|r| r.eq_ignore_ascii_case(&script)) {
                    continue;
                }
                read.push(script.clone());
                let Ok(text) = crate::assets::read_to_string(self.dir.join(&script)) else { continue };
                for (n, path) in crate::script::pieces_spawned(&text) {
                    wanted.push((path, Site { line, place: Some(format!("{script} line {n}")) }));
                }
            }
            let mut new = false;
            for (path, site) in wanted {
                let path = pieces::join("", &path);
                // Each file once: made, or reported where it was first named.
                if tried.iter().any(|t| t.eq_ignore_ascii_case(&path)) {
                    continue;
                }
                tried.push(path.clone());
                let Some(parts) = self.place(&path, &path, &site, &[]) else { continue };
                new = true;
                let mut templates = Vec::new();
                for (i, mut part) in parts.into_iter().enumerate() {
                    if i > 0 && part.object.has("template") {
                        templates.push(part.object.name.to_ascii_lowercase());
                    }
                    let template = Placed { line: site.line, notes: Default::default(), value: Property::Template };
                    part.object.properties.retain(|p| p.value != Property::Template);
                    part.object.properties.push(template);
                    out.objects.push(part.object);
                }
                let stem = pieces::stem(&path).to_string();
                made.push(Spawnable { stem, root: path.clone(), path, templates });
            }
            if !new {
                return made;
            }
        }
    }

    /// The checks of the expanded scene `out` of `written`: one name each
    /// (two of the file's own objects with one name are `parse`'s to report),
    /// parents there and not looping.
    fn across(&mut self, written: &SceneFile, out: &SceneFile) {
        let own = |name: &str| written.objects.iter().filter(|o| o.name.eq_ignore_ascii_case(name)).count();
        let mut index: HashMap<String, usize> = HashMap::new();
        for (i, o) in out.objects.iter().enumerate() {
            let key = o.name.to_ascii_lowercase();
            if let Some(&first) = index.get(&key) {
                if own(&o.name) < 2 {
                    let line = out.objects[first].line;
                    let what = format!("two objects are called '{}' (the other is on line {line})", o.name);
                    let fix = "rename one; a placed piece's parts are called NAME.PART";
                    self.report(&Site { line: o.line, place: None }, bad("duplicate_name", what, fix), true);
                }
                continue;
            }
            index.insert(key, i);
        }
        let parent_of = |o: &SceneFileObject| {
            o.properties.iter().find_map(|p| match &p.value {
                Property::Parent(n) => Some((p.line, n.to_ascii_lowercase())),
                _ => None,
            })
        };
        for o in &out.objects {
            let Some((line, name)) = parent_of(o) else { continue };
            let site = Site { line, place: None };
            if !index.contains_key(&name) {
                let what = format!("parent names '{name}', but no object has that name");
                let fix = "write the name of an object, or a placed piece's part like door3.panel";
                self.report(&site, bad("missing_object", what, fix), true);
                continue;
            }
            let mut up = Some(name);
            for _ in 0..=out.objects.len() {
                let Some(n) = up.take() else { break };
                if n.eq_ignore_ascii_case(&o.name) {
                    let what = format!("'{}' hangs from itself through its parents", o.name);
                    let fix = "make one of the parent lines name another object";
                    self.report(&site, bad("parent_loop", what, fix), true);
                    break;
                }
                up = index.get(&n).and_then(|&i| parent_of(&out.objects[i])).map(|(_, n)| n);
            }
        }
    }
}
