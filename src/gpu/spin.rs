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

use super::constants::bytes_of;
use crate::math::Vec3;
use crate::scene::Object;
use crate::sys::d3d11::*;

/// The compute slots of `cs_spin`: the list (t), the time and count (b). The
/// rows are written at `objects.rs`'s slot (u4).
pub const LIST_SLOT: u32 = 98;
pub const CONSTANTS_SLOT: u32 = 13;
const ROWS_SLOT: u32 = 4;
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
    /// The list on the card, its view and its capacity in spinners.
    buffer: Option<(Buffer, ShaderView, usize)>,
    shader: Option<(ComputeShader, Buffer)>,
    /// Spinners sent up by the last [`Spinners::turn`] (for tests).
    uploaded: usize,
    /// Entries on the card as of the last [`Spinners::turn`].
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

    /// Writes every spinner's placement at `time` into the rows (`rows`, the store's view).
    pub fn turn(&mut self, device: &Device, ctx: &Context, rows: &UnorderedView, time: f32) -> Result<(), String> {
        let n = self.list.len();
        self.uploaded = 0;
        if n == 0 {
            return Ok(());
        }
        if !matches!(&self.buffer, Some((_, _, capacity)) if *capacity >= n) {
            let capacity = n.next_power_of_two().max(64);
            let desc = BufferDesc {
                byte_width: (capacity * std::mem::size_of::<Entry>()) as u32,
                usage: USAGE_DEFAULT,
                bind_flags: BIND_SHADER_RESOURCE,
                ..Default::default()
            };
            let buffer = device.buffer(&desc, None)?;
            let view = ShaderViewDesc {
                format: FORMAT_R32G32B32A32_FLOAT,
                view_dimension: SRV_DIMENSION_BUFFER,
                union: [0, (capacity * 5) as u32, 0, 0],
            };
            let view = device.shader_view(&buffer.0, Some(&view))?;
            match self.buffer.take() {
                // The entries already up move over on the card; only the changed ones still go up.
                Some((old, _, _)) => {
                    let bytes = self.on_card.min(n) * std::mem::size_of::<Entry>();
                    super::materials::copy_start(ctx, &buffer, &old, bytes);
                }
                None => self.restale(),
            }
            self.buffer = Some((buffer, view, capacity));
        }
        let buffer = self.buffer.as_ref().map(|b| b.0.clone()).expect("made above");
        if let Some((first, bytes)) = self.take_changed() {
            ctx.update_buffer_range(&buffer, first * ENTRY_BYTES, bytes)?;
        }
        if self.shader.is_none() {
            let shader = device.compute_shader(super::pipeline::bytecode("cs_spin"))?;
            self.shader = Some((shader, super::pipeline::constant_buffer(device, 16)?));
        }
        let (shader, constants) = self.shader.as_ref().expect("made above");
        let (_, view, _) = self.buffer.as_ref().expect("made when the list was");
        ctx.write_buffer(constants, bytes_of(&[n as f32, time, 0.0, 0.0]))?;
        // The rows can't be read by the vertex shaders while written here.
        ctx.vs_shader_views(super::objects::SLOT, &[None]);
        ctx.cs_shader(Some(shader));
        ctx.cs_constant_buffers(CONSTANTS_SLOT, &[constants]);
        ctx.cs_shader_views(LIST_SLOT, &[Some(view)]);
        ctx.cs_unordered_views(ROWS_SLOT, &[Some(rows)]);
        ctx.dispatch((n as u32).div_ceil(GROUP), 1, 1);
        ctx.cs_unordered_views(ROWS_SLOT, &[None]);
        ctx.cs_shader_views(LIST_SLOT, &[None]);
        ctx.cs_shader(None);
        Ok(())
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
        let (device, ctx, _) =
            super::super::open_device(super::super::GpuOptions { software: true, debug: false }).expect("WARP opens");
        let rows = super::super::objects::test_rows(&device, 2048);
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
        s.turn(&device, &ctx, &rows, 1.0).unwrap();
        assert_eq!(s.uploaded, 1000, "the first frame sends every spinner");
        (0..1000).for_each(|i| s.spin(i, &scene.objects[i]));
        s.turn(&device, &ctx, &rows, 2.0).unwrap();
        assert_eq!(s.uploaded, 0, "unchanged spinners send nothing");
        add(&mut s, &mut scene, 30);
        s.turn(&device, &ctx, &rows, 3.0).unwrap();
        assert_eq!(s.uploaded, 30, "a spawn sends only the new spinners");
        s.stop(10);
        s.turn(&device, &ctx, &rows, 4.0).unwrap();
        assert_eq!((s.uploaded, s.list.len()), (1, 1029), "the last entry moved into the stopped one's place");
        // Every spinner but 10 is listed once, where its place says.
        for (i, &p) in s.place.iter().enumerate() {
            match i {
                10 => assert_eq!(p, NONE),
                _ => assert_eq!(s.list[p as usize].0[0][0] as usize, i),
            }
        }
    }
}
