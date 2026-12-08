//! Tags: free names on objects (`tag enemy flying` lines, `tag(obj, "x")`
//! in scripts, the `tags` property), so rules, scripts and queries can pick
//! out groups of objects. Any number per object, any names, changed while
//! the game runs; copies get their template's.
//!
//! Each name is interned once per game into a small number (any case reads
//! as lowercase, like object names), at most [`MAX_TAGS`] names a game,
//! and each object has a 256-bit [`TagSet`] (testing one is a bit test),
//! kept here by slot rather than in the object (see `Thing`'s last line);
//! a removed object's slot is cleared, and a copy is given its source's.
//! Each tag also keeps the slots of the live objects that carry it,
//! ascending, so `tagged("enemy")` is a list read in ID order, never a
//! search, and never depends on when tags were added. Templates keep their
//! set (their copies inherit it) but are in no list: they are not in the
//! world. An object destroyed this step is already left out of `tagged`
//! (`Game::going`), as it is of queries.

use super::{Game, ObjectId};

/// The most tag names one game may use.
pub const MAX_TAGS: usize = 256;

/// The tags of one object, a bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TagSet([u64; 4]);

impl TagSet {
    pub fn has(&self, tag: u8) -> bool {
        self.0[tag as usize / 64] & (1 << (tag % 64)) != 0
    }

    pub fn put(&mut self, tag: u8, on: bool) {
        let (word, bit) = (tag as usize / 64, 1u64 << (tag % 64));
        self.0[word] = if on { self.0[word] | bit } else { self.0[word] & !bit };
    }

    pub fn is_empty(&self) -> bool {
        self.0 == [0; 4]
    }

    /// Whether the two share a tag.
    pub fn meets(&self, other: &TagSet) -> bool {
        self.0.iter().zip(&other.0).any(|(a, b)| a & b != 0)
    }

    /// Its tags, ascending.
    pub fn iter(&self) -> impl Iterator<Item = u8> + '_ {
        (0..=255u8).filter(|&t| self.has(t))
    }
}

/// Every tag name of a game and who carries each.
#[derive(Clone, Debug, Default)]
pub struct Tags {
    /// Lowercase, by number, in the order first used.
    names: Vec<String>,
    /// For each tag, the slots of the live objects carrying it, ascending.
    lists: Vec<Vec<u32>>,
    /// Each slot's tags (empty past the end).
    sets: Vec<TagSet>,
}

/// What a tag name may not be, or `None` when it is fine.
pub fn bad_name(name: &str) -> Option<String> {
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return Some(format!("'{name}' is not a tag name (one word, no spaces)"));
    }
    if name.eq_ignore_ascii_case("none") || name.len() > 64 {
        return Some(format!("'{name}' can't be a tag name (none means no tags; at most 64 letters)"));
    }
    None
}

impl Tags {
    /// The number of tag `name` (any case), if the game has used it.
    pub fn find(&self, name: &str) -> Option<u8> {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| i as u8)
    }

    /// The number of tag `name`, new if it is new; an error past [`MAX_TAGS`] names.
    pub fn intern(&mut self, name: &str) -> Result<u8, String> {
        if let Some(i) = self.find(name) {
            return Ok(i);
        }
        if let Some(what) = bad_name(name) {
            return Err(what);
        }
        if self.names.len() >= MAX_TAGS {
            return Err(format!(
                "a game can use at most {MAX_TAGS} tag names, and '{name}' would be the {}th \
                 (reuse a name, or tell objects apart with values in a script)",
                MAX_TAGS + 1
            ));
        }
        self.names.push(name.to_ascii_lowercase());
        self.lists.push(Vec::new());
        Ok((self.names.len() - 1) as u8)
    }

    /// Every tag name, in the order first used.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The slots carrying tag `tag`, ascending.
    pub fn slots(&self, tag: u8) -> &[u32] {
        &self.lists[tag as usize]
    }

    /// `set`'s names, sorted, as one text ("none" for no tags).
    pub fn text(&self, set: &TagSet) -> String {
        let mut names: Vec<&str> = set.iter().map(|t| self.names[t as usize].as_str()).collect();
        names.sort_unstable();
        if names.is_empty() {
            "none".into()
        } else {
            names.join(" ")
        }
    }

    /// The object in `slot` now carries tag `tag` (`on`) or not.
    fn list(&mut self, slot: u32, tag: u8, on: bool) {
        let list = &mut self.lists[tag as usize];
        match (list.binary_search(&slot), on) {
            (Err(at), true) => list.insert(at, slot),
            (Ok(at), false) => {
                list.remove(at);
            }
            _ => {}
        }
    }

    /// The live object in `slot` came (`on`) or went, with these tags.
    pub fn listed(&mut self, slot: u32, set: &TagSet, on: bool) {
        for tag in set.iter() {
            self.list(slot, tag, on);
        }
    }

    /// The tags of the object in `slot`.
    pub fn set_of(&self, slot: u32) -> TagSet {
        self.sets.get(slot as usize).copied().unwrap_or_default()
    }

    /// The object in `slot` now has `set`, and is in the per-tag lists if
    /// `listed` (not a template); returns what it had.
    pub(super) fn give(&mut self, slot: u32, set: TagSet, listed: bool) -> TagSet {
        let old = self.set_of(slot);
        if listed {
            self.listed(slot, &old, false);
            self.listed(slot, &set, true);
        }
        if self.sets.len() <= slot as usize {
            if set.is_empty() {
                return old;
            }
            self.sets.resize(slot as usize + 1, TagSet::default());
        }
        self.sets[slot as usize] = set;
        old
    }
}

impl Game {
    /// Gives the objects their scene-file `tag` lines (by slot, as built).
    pub(super) fn load_tags(&mut self, lines: Vec<Vec<String>>) -> Result<(), String> {
        for (slot, names) in lines.into_iter().enumerate() {
            let mut set = TagSet::default();
            for name in names {
                set.put(self.tags.intern(&name)?, true);
            }
            let template = self.slots[slot].thing.as_ref().expect("just built").template;
            self.tags.give(slot as u32, set, !template);
        }
        Ok(())
    }

    /// The tags of `id` (none once it is gone).
    pub fn tag_set(&self, id: ObjectId) -> TagSet {
        match self.get(id) {
            Some(_) => self.tags.set_of(id.index),
            None => TagSet::default(),
        }
    }

    /// Replaces the tags of `id` (the `tags` property: names apart by spaces, or none).
    pub(super) fn set_tags(&mut self, id: ObjectId, words: &str) -> Result<(), String> {
        self.get(id).ok_or("that object is gone")?;
        let mut set = TagSet::default();
        for name in words.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("none")) {
            set.put(self.tags.intern(name)?, true);
        }
        self.retag(id, set);
        Ok(())
    }

    /// Gives the live object `id` the tags `set`.
    pub(super) fn retag(&mut self, id: ObjectId, set: TagSet) {
        let template = self.get(id).expect("checked by the caller").template;
        self.tags.give(id.index, set, !template);
    }

    /// Puts tag `name` on `id` (`on`) or takes it off.
    pub fn tag(&mut self, id: ObjectId, name: &str, on: bool) -> Result<(), String> {
        self.get(id).ok_or("that object is gone")?;
        let mut set = self.tags.set_of(id.index);
        let tag = match on {
            true => self.tags.intern(name)?,
            false => match self.tags.find(name) {
                Some(t) => t,
                None => return bad_name(name).map_or(Ok(()), Err),
            },
        };
        set.put(tag, on);
        self.retag(id, set);
        Ok(())
    }

    /// Whether `id` carries tag `name`.
    pub fn has_tag(&self, id: ObjectId, name: &str) -> Result<bool, String> {
        self.get(id).ok_or("that object is gone")?;
        Ok(self.tags.find(name).is_some_and(|tag| self.tags.set_of(id.index).has(tag)))
    }

    /// The live objects tagged `name`, in ID order, leaving out those going this step.
    pub fn tagged(&self, name: &str) -> Vec<ObjectId> {
        let Some(tag) = self.tags.find(name) else { return Vec::new() };
        let going = self.going();
        let ids = self.tags.slots(tag).iter().filter(|s| going.binary_search(s).is_err());
        ids.map(|&index| ObjectId { index, generation: self.slots[index as usize].generation }).collect()
    }

    /// The tag names of `id`, sorted.
    pub fn tags_of(&self, id: ObjectId) -> Result<Vec<String>, String> {
        self.get(id).ok_or("that object is gone")?;
        let set = self.tags.set_of(id.index);
        let mut names: Vec<String> = set.iter().map(|i| self.tags.names()[i as usize].clone()).collect();
        names.sort_unstable();
        Ok(names)
    }

    /// The game's tag names and who carries them.
    pub fn tag_index(&self) -> &Tags {
        &self.tags
    }

    /// The slots a destroy this step will remove, ascending (usually none).
    pub(super) fn going(&self) -> Vec<u32> {
        let mut slots: Vec<u32> = self.rules.doomed.iter().map(|d| d.0.index).collect();
        slots.sort_unstable();
        slots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_holds_any_of_256_tags() {
        let mut s = TagSet::default();
        for t in [0, 63, 64, 200, 255] {
            s.put(t, true);
        }
        assert_eq!(s.iter().collect::<Vec<_>>(), [0, 63, 64, 200, 255]);
        s.put(64, false);
        assert!(!s.has(64) && s.has(63) && !s.is_empty());
    }

    #[test]
    fn the_257th_tag_name_is_a_clear_error() {
        let mut tags = Tags::default();
        for i in 0..MAX_TAGS {
            assert_eq!(tags.intern(&format!("t{i}")), Ok(i as u8));
        }
        assert_eq!(tags.intern("T7"), Ok(7), "any case finds the same tag");
        let e = tags.intern("one-more").unwrap_err();
        assert!(e.contains("at most 256 tag names") && e.contains("'one-more' would be the 257th"), "{e}");
        assert!(Tags::default().intern("none").unwrap_err().contains("none means no tags"));
    }

    #[test]
    fn lists_stay_in_slot_order_whenever_tags_come() {
        let mut tags = Tags::default();
        let mut set = TagSet::default();
        set.put(tags.intern("enemy").unwrap(), true);
        for slot in [9, 2, 5, 2] {
            tags.listed(slot, &set, true);
        }
        assert_eq!(tags.slots(0), [2, 5, 9]);
        tags.listed(5, &set, false);
        assert_eq!(tags.slots(0), [2, 9]);
        assert_eq!(tags.text(&set), "enemy");
        assert_eq!(tags.text(&TagSet::default()), "none");
    }
}
