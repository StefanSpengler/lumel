//! Pieces in the running world (`scene_file::pieces` has the format and
//! the design). A scene's pieces arrive expanded: plain objects named NAME
//! and NAME.PART with `parent` lines, placed in the world by the build. At
//! load, every `parent` line becomes a link as `attach` makes ([`Game::link_all`]),
//! so a part moves, turns and scales with what it hangs from; the parts are
//! placed from their links at load too, so the first step moves none that stand still.
//!
//! Spawning: each piece a script or command spawns by file
//! (`spawn("pieces/door.piece", at)`) is in the world as templates, made
//! once at load, so spawning reads no file and every copy shares its meshes
//! and images. [`Game::spawn_piece`] copies each part (the root first),
//! names the copy STEM@N in spawn order, counted per file name (`door@1`,
//! its parts `door@1.panel`; a name some object had already is skipped),
//! moves it to `at` and links the parts as in the piece. The root is what
//! `spawn` gives; `part(obj, "hinge")` in a script reaches the others by name.

use super::{Game, ObjectId};
use crate::math::Vec3;
use crate::scene_file::pieces::{join, rename_command, Spawnable};

/// A piece ready to spawn: its file, the name its copies get, its template
/// root's name (lowercase), and its template parts (slot, the part it hangs
/// from, its name after the root's, whether it is a template in the piece too).
#[derive(Clone, Debug)]
pub(super) struct Kind {
    path: String,
    stem: String,
    root: String,
    parts: Vec<(u32, Option<usize>, String, bool)>,
}

/// The pieces a world can spawn, and how many of each name it made.
#[derive(Clone, Debug, Default)]
pub(super) struct Kinds {
    kinds: Vec<Kind>,
    made: Vec<(String, u32)>,
}

impl Game {
    /// Hangs each object from the one its `parent` line names (`parents`, by
    /// slot as built), and readies the pieces of `spawnable` from their templates.
    pub(super) fn load_pieces(&mut self, parents: &[Option<String>], spawnable: &[Spawnable]) {
        if parents.iter().all(Option::is_none) && spawnable.is_empty() {
            return;
        }
        // At load, slot i holds what was built i-th.
        let things: Vec<(ObjectId, String, bool, String)> =
            self.things().map(|(id, t)| (id, t.name.to_ascii_lowercase(), t.template, t.name.clone())).collect();
        let index: std::collections::HashMap<&str, ObjectId> =
            things.iter().map(|(id, n, ..)| (n.as_str(), *id)).collect();
        let parent_of = |i: usize| parents.get(i).cloned().flatten().map(|p| p.to_ascii_lowercase());
        let pairs: Vec<(ObjectId, ObjectId)> =
            (0..things.len()).filter_map(|i| Some((things[i].0, *index.get(parent_of(i)?.as_str())?))).collect();
        self.link_all(&pairs);
        // Placed now, as the first step would place them: that step then
        // finds nothing moved, and the first frame draws the same rows as the
        // load sent (a city's thousands of parts cost the load, not a frame).
        self.place_children();
        for s in spawnable {
            let root = s.root.to_ascii_lowercase();
            let inside = format!("{root}.");
            let mine: Vec<usize> = (0..things.len())
                .filter(|&i| things[i].2 && (things[i].1 == root || things[i].1.starts_with(&inside)))
                .collect();
            let parts = mine.iter().map(|&i| {
                let parent = parent_of(i).and_then(|p| mine.iter().position(|&j| things[j].1 == p));
                let template = s.templates.contains(&things[i].1);
                (things[i].0.index, parent, things[i].3[root.len()..].to_string(), template)
            });
            let parts = parts.collect();
            let (path, stem) = (s.path.clone(), s.stem.clone());
            self.pieces.kinds.push(Kind { path, stem, root, parts });
        }
    }

    /// A new copy of the piece file `path` (relative to the scene's folder;
    /// one the scene readied, see the module doc) with its root at `at`
    /// (`None`: where the piece file puts it); every part sends `spawned`
    /// with `cause` as its other. Gives the root.
    pub fn spawn_piece(&mut self, path: &str, at: Option<Vec3>, cause: Option<ObjectId>) -> Result<ObjectId, String> {
        let want = join("", path);
        let Some(kind) = self.pieces.kinds.iter().find(|k| k.path.eq_ignore_ascii_case(&want)).cloned() else {
            return Err(format!(
                "the piece {path} was not made ready: name it as text in a spawn of this scene \
                 (spawn(\"{path}\", ...) in a script, or a spawn command), with its path from the scene's folder"
            ));
        };
        let id = |slot: u32| ObjectId { index: slot, generation: self.slots[slot as usize].generation };
        let sources: Vec<ObjectId> = kind.parts.iter().map(|(slot, ..)| id(*slot)).collect();
        let gone = || format!("the template of {path} is gone");
        let root_at = self.get(*sources.first().ok_or_else(gone)?).ok_or_else(gone)?.at;
        let at = at.unwrap_or(root_at);
        let stem = kind.stem.to_ascii_lowercase();
        let count = match self.pieces.made.iter().position(|(s, _)| *s == stem) {
            Some(i) => i,
            None => {
                self.pieces.made.push((stem, 0));
                self.pieces.made.len() - 1
            }
        };
        let name = loop {
            self.pieces.made[count].1 += 1;
            let name = format!("{}@{}", kind.stem, self.pieces.made[count].1);
            if !self.ever_had(&name) {
                break name;
            }
        };
        // What the piece's lines name: its root and parts become the copy's, but
        // its own template parts stay the templates' (they are copied from there).
        let inside = format!("{}.", kind.root);
        let templates: Vec<String> =
            kind.parts.iter().filter(|p| p.3).map(|p| format!("{}{}", kind.root, p.2.to_ascii_lowercase())).collect();
        let to = |n: &str| {
            let low = n.to_ascii_lowercase();
            if low == kind.root {
                Some(name.clone())
            } else if low.starts_with(&inside) && !templates.contains(&low) {
                Some(format!("{name}{}", &n[kind.root.len()..]))
            } else {
                None
            }
        };
        let mut made: Vec<Option<ObjectId>> = Vec::with_capacity(sources.len());
        for (i, (&source, (_, _, rest, template))) in sources.iter().zip(&kind.parts).enumerate() {
            if *template && i > 0 {
                made.push(None);
                continue;
            }
            let place = self.get(source).ok_or_else(|| format!("a template part of {path} is gone"))?.at;
            let copy = self.copy_as(source, Some(place - root_at + at), cause, format!("{name}{rest}"))?;
            let thing = self.get_mut(copy).expect("just made");
            rename_names(thing, &to);
            made.push(Some(copy));
        }
        let pairs: Vec<(ObjectId, ObjectId)> = kind
            .parts
            .iter()
            .zip(&made)
            .filter_map(|((_, parent, ..), &child)| Some((child?, made[(*parent)?]?)))
            .collect();
        self.link_all(&pairs);
        Ok(made[0].expect("the root is always copied"))
    }
}

/// Renames what a copied part's lines name (`to`: the template's names to the copy's).
fn rename_names(thing: &mut super::Thing, to: &dyn Fn(&str) -> Option<String>) {
    let name = |n: &mut String| {
        if let Some(full) = to(n) {
            *n = full;
        }
    };
    for (action, target) in &mut thing.triggers {
        if *action != crate::scene_file::Action::Camera {
            name(target);
        }
    }
    if let Some(s) = thing.spawner.as_mut() {
        name(&mut s.template);
    }
    for c in &mut thing.commands {
        rename_command(c, to);
    }
    for r in &mut thing.rules {
        rename_command(&mut r.command, to);
    }
}
