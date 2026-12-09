//! Spinning objects turned on the card. A spinner's placement changes every
//! frame (its turn is `rotation + spin * time`), so worked out on the CPU
//! it costs six sines and cosines and a new row to upload, each frame, for
//! each one: most of a frame's CPU time in a world full of them. Instead the
//! card keeps each spinner's turn, spin, size and place ([`Spinners::list`],
//! uploaded only when one of them changes) and `cs_spin` writes their
//! placement rows into `objects.rs`'s store every frame, from the time
//! alone: `constants::placement`'s maths, the same operations in the same
//! order (`precise`), the angle brought into one turn first so the card's
//! sine is as close as the CPU's. Spinners that slide or are flat
//! ([`on_card`] false) stay on the CPU.

use super::constants::bytes_of;
use crate::math::Vec3;
use crate::scene::{Object, Scene};
use crate::sys::d3d11::*;

/// The compute slots of `cs_spin`: the list (t), the time and count (b). The
/// rows are written at `objects.rs`'s slot (u4).
const LIST_SLOT: u32 = 98;
const CONSTANTS_SLOT: u32 = 13;
const ROWS_SLOT: u32 = 4;
/// Threads per `cs_spin` group.
const GROUP: u32 = 64;

/// Whether `o`'s placement is worked out on the card: it spins, doesn't
/// slide, and has a size on every axis (a flat one takes the CPU's general path).
pub fn on_card(o: &Object) -> bool {
    o.spin != Vec3::ZERO && o.slide.is_none() && o.scale.x != 0.0 && o.scale.y != 0.0 && o.scale.z != 0.0
}

/// One spinner as `cs_spin` reads it: its number (as a float, exact below
/// 2^24), then its rotation, spin, scale and position, a float4 each.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry([[f32; 4]; 5]);

impl Entry {
    fn of(index: usize, o: &Object) -> Entry {
        let v = |v: Vec3| [v.x, v.y, v.z, 0.0];
        Entry([[index as f32, 0.0, 0.0, 0.0], v(o.rotation), v(o.spin), v(o.scale), v(o.position)])
    }
}

#[derive(Default)]
pub struct Spinners {
    list: Vec<Entry>,
    /// The list changed since it was last uploaded.
    stale: bool,
    /// The list on the card, its view and its capacity in spinners.
    buffer: Option<(Buffer, ShaderView, usize)>,
    shader: Option<(ComputeShader, Buffer)>,
}

impl Spinners {
    /// The spinners are now the objects `spun` (numbers in `scene`).
    pub fn list(&mut self, scene: &Scene, spun: impl Iterator<Item = usize>) {
        self.list.clear();
        self.list.extend(spun.map(|i| Entry::of(i, &scene.objects[i])));
        self.stale = true;
    }

    /// Writes every spinner's placement at `time` into the rows (`rows`, the store's view).
    pub fn turn(&mut self, device: &Device, ctx: &Context, rows: &UnorderedView, time: f32) -> Result<(), String> {
        let n = self.list.len();
        if n == 0 {
            return Ok(());
        }
        if self.stale {
            if !matches!(&self.buffer, Some((_, _, capacity)) if *capacity >= n) {
                let capacity = n.next_power_of_two().max(64);
                let desc = BufferDesc {
                    byte_width: (capacity * std::mem::size_of::<Entry>()) as u32,
                    usage: USAGE_DYNAMIC,
                    bind_flags: BIND_SHADER_RESOURCE,
                    cpu_access_flags: CPU_ACCESS_WRITE,
                    ..Default::default()
                };
                let buffer = device.buffer(&desc, None)?;
                let view = ShaderViewDesc {
                    format: FORMAT_R32G32B32A32_FLOAT,
                    view_dimension: SRV_DIMENSION_BUFFER,
                    union: [0, (capacity * 5) as u32, 0, 0],
                };
                let view = device.shader_view(&buffer.0, Some(&view))?;
                self.buffer = Some((buffer, view, capacity));
            }
            let (buffer, _, _) = self.buffer.as_ref().expect("made above");
            let mapped = ctx.map(&buffer.0, MAP_WRITE_DISCARD)?;
            // SAFETY: the buffer holds at least `n` entries and stays mapped until `unmap`.
            unsafe { std::ptr::copy_nonoverlapping(self.list.as_ptr(), mapped.data.cast::<Entry>(), n) };
            ctx.unmap(&buffer.0);
            self.stale = false;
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
    use crate::scene::Material;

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
}
