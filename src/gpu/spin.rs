//! Spinning objects turned on the card. A spinner's placement changes every
//! frame (its turn is `rotation + spin * time`), so worked out on the CPU
//! it costs six sines and cosines and a new row to upload, each frame, for
//! each one: most of a frame's CPU time in a world full of them. Instead the
//! card keeps each spinner's turn, spin, size and place ([`Spinners::spin`];
//! only the entries that changed go up, so a spawn sends only the new
//! spinners) and `cs_spin` writes their
//! placement rows into `objects.rs`'s store every frame, from the time
//! alone: `constants::placement`'s maths, the same operations in the same
//! order (`precise`), the angle brought into one turn first so the card's
//! sine is as close as the CPU's. Spinners that slide or are flat
//! ([`on_card`] false) stay on the CPU.

use crate::math::Vec3;
use crate::scene::Object;

/// The compute slots of `cs_spin`: the list (t), the time and count (b). The
/// rows are written at `objects.rs`'s slot (u4).
pub const LIST_SLOT: u32 = 98;
pub const CONSTANTS_SLOT: u32 = 13;
/// Threads per `cs_spin` group.
pub const GROUP: u32 = 64;
/// Bytes of one spinner's entry (five float4s).
pub const ENTRY_BYTES: usize = std::mem::size_of::<Entry>();

/// Whether `o`'s placement is worked out on the card: it spins, doesn't
/// slide, and has a size on every axis (a flat one takes the CPU's general path).
pub fn on_card(o: &Object) -> bool {
    o.spin != Vec3::ZERO && o.slide.is_none() && o.scale.x != 0.0 && o.scale.y != 0.0 && o.scale.z != 0.0
}

/// One spinner as `cs_spin` reads it: its number (as a float, exact below
/// 2^24), then its rotation, spin, scale and position, a float4 each.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Entry([[f32; 4]; 5]);

impl Entry {
    fn of(index: usize, o: &Object) -> Entry {
        let v = |v: Vec3| [v.x, v.y, v.z, 0.0];
        Entry([[index as f32, 0.0, 0.0, 0.0], v(o.rotation), v(o.spin), v(o.scale), v(o.position)])
    }
}

/// No place in the list.
const NONE: u32 = u32::MAX;

#[derive(Default)]
pub struct Spinners {
    /// The spinners, in no particular order (each writes only its own rows).
    list: Vec<Entry>,
    /// Each object's place in `list`, or [`NONE`].
    place: Vec<u32>,
    /// The span of `list` changed since it was last uploaded.
    stale: (usize, usize),
    /// Spinners sent up by the last [`Spinners::take_changed`] (for tests).
    uploaded: usize,
    /// Entries on the card as of the last [`Spinners::take_changed`].
    on_card: usize,
}

impl Spinners {
    /// The scene now has `count` objects; those past it must have been [`Spinners::stop`]ped.
    pub fn resize(&mut self, count: usize) {
        debug_assert!(self.place.iter().skip(count).all(|&p| p == NONE), "a removed object still spins");
        self.place.resize(count, NONE);
    }

    /// Object `i` spins as `o` says: added, or its entry updated if it changed.
    pub fn spin(&mut self, i: usize, o: &Object) {
        let entry = Entry::of(i, o);
        match self.place[i] {
            NONE => {
                self.place[i] = self.list.len() as u32;
                self.list.push(entry);
                self.changed(self.list.len() - 1);
            }
            p if self.list[p as usize] != entry => {
                self.list[p as usize] = entry;
                self.changed(p as usize);
            }
            _ => {}
        }
    }

    /// Object `i` no longer spins on the card: the last entry takes its place.
    pub fn stop(&mut self, i: usize) {
        let p = std::mem::replace(&mut self.place[i], NONE);
        if p == NONE {
            return;
        }
        self.list.swap_remove(p as usize);
        if let Some(moved) = self.list.get(p as usize) {
            self.place[moved.0[0][0] as usize] = p;
            self.changed(p as usize);
        }
    }

    fn changed(&mut self, p: usize) {
        self.stale = (self.stale.0.min(p), self.stale.1.max(p + 1));
    }

    /// How many spinners there are.
    pub fn count(&self) -> usize {
        self.list.len()
    }

    /// Entries on the card as of the last [`Spinners::take_changed`] (a grown buffer keeps them).
    pub fn on_card(&self) -> usize {
        self.on_card
    }

    /// The card's list holds nothing (a new buffer nothing moved into): every entry goes up next.
    pub fn restale(&mut self) {
        self.stale = (0, self.list.len());
    }

    /// The entries changed since they last went up, as (first entry, their
    /// bytes), now counted as sent; `None` when none changed. Any card's.
    pub fn take_changed(&mut self) -> Option<(usize, &[u8])> {
        let n = self.list.len();
        let (first, end) = (self.stale.0, self.stale.1.min(n));
        self.stale = (usize::MAX, 0);
        self.on_card = n;
        self.uploaded = end.saturating_sub(first);
        let entries = self.list.get(first..end).filter(|_| first < end)?;
        // SAFETY: an entry is plain floats.
        Some((first, unsafe {
            std::slice::from_raw_parts(entries.as_ptr().cast::<u8>(), std::mem::size_of_val(entries))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Scene};

    #[test]
    fn only_spinners_that_neither_slide_nor_are_flat_turn_on_the_card() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        let still = Object::new(cube, Material::matte(Vec3::ONE));
        assert!(!on_card(&still));
        let spinning = still.clone().spinning(0.0, 1.0, 0.0);
        assert!(on_card(&spinning));
        assert!(!on_card(&spinning.clone().scaled(1.0, 0.0, 1.0)), "flat: the CPU's general path");
        let e = Entry::of(70_000, &spinning);
        assert_eq!(e.0[0][0], 70_000.0);
        assert_eq!(e.0[2], [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(std::mem::size_of::<Entry>(), 80);
    }

    #[test]
    fn a_spawn_sends_only_the_new_spinners_and_a_stop_moves_one_entry() {
        // What a card sends each frame (`gpu12::objects`): the entries changed since the last.
        let send = |s: &mut Spinners| s.take_changed().map(|(first, bytes)| (first, bytes.len() / ENTRY_BYTES));
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        let spinner = |k: usize| Object::new(cube, Material::matte(Vec3::ONE)).spinning(0.0, 1.0 + k as f32, 0.0);
        let mut s = Spinners::default();
        let add = |s: &mut Spinners, scene: &mut Scene, k: usize| {
            for _ in 0..k {
                let i = scene.add(spinner(scene.objects.len()));
                s.resize(scene.objects.len());
                s.spin(i, &scene.objects[i]);
            }
        };
        add(&mut s, &mut scene, 1000);
        assert_eq!(send(&mut s), Some((0, 1000)), "the first frame sends every spinner");
        assert_eq!(s.uploaded, 1000);
        (0..1000).for_each(|i| s.spin(i, &scene.objects[i]));
        assert_eq!(send(&mut s), None, "unchanged spinners send nothing");
        assert_eq!(s.uploaded, 0);
        add(&mut s, &mut scene, 30);
        assert_eq!(send(&mut s), Some((1000, 30)), "a spawn sends only the new spinners");
        assert_eq!((s.uploaded, s.on_card()), (30, 1030));
        s.stop(10);
        assert_eq!(send(&mut s), Some((10, 1)), "the last entry moved into the stopped one's place");
        assert_eq!((s.uploaded, s.list.len()), (1, 1029));
        // Every spinner but 10 is listed once, where its place says.
        for (i, &p) in s.place.iter().enumerate() {
            match i {
                10 => assert_eq!(p, NONE),
                _ => assert_eq!(s.list[p as usize].0[0][0] as usize, i),
            }
        }
    }
}
