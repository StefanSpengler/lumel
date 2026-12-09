//! Patching the drawn scene for a few objects that came or went, instead
//! of rebuilding it (`Game::sync`). The drawn scene is each drawn slot's
//! object (a model's parts right after it) in slot order, then the tail:
//! the walk map's drawing and the player's body. A spawn or a removal
//! changes only its own slot's run of objects, so a patch replaces that
//! run, moves the later slots' places by the difference and makes the tail
//! again: the scene a rebuild would make (`drawn_tests.rs` compares them).
//! More than [`MOST`] changes at once, or objects a tool added after the
//! tail (`Game::scene_mut`), rebuild instead, as before.

use super::rules::NOT_DRAWN;
use super::Game;
use crate::scene::Object;

/// Most slots patched at once; more rebuild the whole scene.
pub(super) const MOST: usize = 32;

impl Game {
    /// Patches the drawn scene for the slots spawned or emptied since the
    /// last rebuild; false if there were none (or it rebuilt instead).
    pub(super) fn patch_drawn(&mut self) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        let mut slots = std::mem::take(&mut self.pending);
        let end = self.scene.objects.len().checked_sub(self.tail);
        if slots.len() > MOST || self.scene.objects.len() != self.drawn_len || end.is_none() {
            self.dirty = true;
            self.sync();
            return false;
        }
        slots.sort_unstable();
        slots.dedup();
        self.scene.objects.truncate(end.expect("checked above"));
        self.drawn.resize(self.slots.len(), NOT_DRAWN);
        // From the last slot back, so each patch only moves slots already patched.
        for &slot in slots.iter().rev() {
            self.patch_slot(slot as usize);
        }
        self.push_tail();
        true
    }

    /// Replaces `slot`'s run of drawn objects with what its thing draws now.
    fn patch_slot(&mut self, slot: usize) {
        let later = self.drawn[slot + 1..].iter().copied().find(|&i| i != NOT_DRAWN);
        let next = later.map_or(self.scene.objects.len(), |i| i as usize);
        let at = self.drawn[slot];
        let start = if at == NOT_DRAWN { next } else { at as usize };
        let mut run: Vec<Object> = Vec::new();
        let thing = self.slots[slot].thing.as_ref();
        // A hidden object (`visible off`) is not drawn, but is still there.
        if let Some((thing, object)) =
            thing.filter(|t| !(t.template || t.hidden)).and_then(|t| Some((t, t.object.as_ref()?)))
        {
            let old = (at != NOT_DRAWN).then(|| &mut self.scene.objects[start]);
            let name = match old.filter(|o| *o.name == *thing.name) {
                Some(o) => std::mem::take(&mut o.name),
                None => thing.name.as_str().into(),
            };
            let carrier = object.renamed(name);
            let parts = self.scene.parts_for(&carrier);
            run.push(carrier);
            run.extend(parts);
        }
        let (was, now) = (next - start, run.len());
        self.scene.objects.splice(start..next, run);
        self.drawn[slot] = if now == 0 { NOT_DRAWN } else { start as u32 };
        if now != was {
            for i in self.drawn[slot + 1..].iter_mut().filter(|i| **i != NOT_DRAWN) {
                *i = (*i as usize + now - was) as u32;
            }
        }
    }

    /// Adds the tail after the slots' objects: the walk map's drawing and the player's body.
    pub(super) fn push_tail(&mut self) {
        let before = self.scene.objects.len();
        if let Some(w) = &self.walkmap {
            self.scene.objects.extend(w.drawing.iter().cloned());
        }
        if let Some(body) = self.body.as_ref().filter(|b| !b.hidden) {
            self.scene.objects.push(body.object.clone());
        }
        self.tail = self.scene.objects.len() - before;
        self.drawn_len = self.scene.objects.len();
    }
}
