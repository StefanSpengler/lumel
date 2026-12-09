//! Every object's [`Instance`] row, kept on the card between frames. The
//! vertex shaders read an object's row by its number (`instance_of`, t96),
//! so a pass's instance stream is only the numbers of the objects it draws
//! (`instances.rs`), four bytes each, not the 144-byte rows.
//!
//! Each frame the rows are worked out again on the CPU and compared with
//! what the card holds; only the changed ones go up, as (number, row)
//! pairs in one small buffer that `cs_scatter` writes into place. A still
//! scene uploads nothing; a spinning object costs one pair a frame. A row
//! depends on the object's placement (kept per object until it moves,
//! [`place`]), its material's pattern and colors, where its image is on the
//! card and whether its mesh has UVs; the store is made again (whole, with
//! its rows as initial data) when the scene outgrows it.

use super::constants::{bytes_of, placement, Instance, Slot};
use super::meshes::Meshes;
use super::spin;
use crate::math::Vec3;
use crate::scene::{Object, Pattern, Scene};
use crate::sys::d3d11::*;

/// The vertex shader slot the rows are read from (`object_rows` in `shaders.hlsl`).
pub const SLOT: u32 = 96;
/// The compute slots of `cs_scatter`: the pairs (t), the rows (u), the count (b).
const PATCH_SLOT: u32 = 97;
const ROWS_SLOT: u32 = 4;
const COUNT_SLOT: u32 = 12;
/// Float4s per row: an [`Instance`].
const ROW: usize = std::mem::size_of::<Instance>() / 16;
/// Threads per `cs_scatter` group.
const GROUP: u32 = 64;

/// One changed row on its way up: the object's number (in `x`), then its row.
#[repr(C)]
#[derive(Clone, Copy)]
struct Patch {
    object: [u32; 4],
    row: Instance,
}

/// What an object's row takes from it besides its placement.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    color: Vec3,
    pattern: Pattern,
    image: Slot,
    uv: bool,
}

/// An object's placement as last worked out, and what it was worked out
/// from; and the look its row was last made with (`None`: not yet).
#[derive(Clone, Copy)]
struct Placed {
    position: Vec3,
    rotation: Vec3,
    scale: Vec3,
    spin: Vec3,
    /// A physics body's quaternion at `time` (zeros for anything else).
    turn: [f32; 4],
    time: f32,
    rows: [[f32; 4]; 6],
    look: Option<Look>,
    /// Turned on the card (`spin.rs`): its placement rows there are the card's.
    spun: bool,
}

impl Placed {
    /// Whether `o` is where, as turned, as big and as spinning as when last placed.
    fn kept(&self, o: &Object) -> bool {
        self.position == o.position && self.rotation == o.rotation && self.scale == o.scale && self.spin == o.spin
    }
}

/// Matches no object (NaN equals nothing), so the first use works it out.
const NOT_PLACED: Placed = Placed {
    position: Vec3::splat(f32::NAN),
    rotation: Vec3::ZERO,
    scale: Vec3::ZERO,
    spin: Vec3::ZERO,
    turn: [0.0; 4],
    time: 0.0,
    rows: [[0.0; 4]; 6],
    look: None,
    spun: false,
};

/// The rows on the card: the buffer, read as float4s and written by `cs_scatter`.
struct Store {
    _buffer: Buffer,
    view: ShaderView,
    write: UnorderedView,
    capacity: usize,
}

#[derive(Default)]
pub struct Objects {
    /// What the card holds, per object.
    rows: Vec<Instance>,
    placed: Vec<Placed>,
    /// This frame's changed rows.
    patches: Vec<Patch>,
    store: Option<Store>,
    /// The pairs' buffer and its view, and its capacity in pairs.
    upload: Option<(Buffer, ShaderView, usize)>,
    scatter: Option<(ComputeShader, Buffer)>,
    /// The objects turned on the card.
    spin: spin::Spinners,
}

impl Objects {
    /// The rows' view, for the vertex shaders at [`SLOT`] (`None` before the first sync).
    pub fn view(&self) -> Option<&ShaderView> {
        self.store.as_ref().map(|s| &s.view)
    }

    /// Brings the card's rows up to date with `scene` at `time`; `images`
    /// says where each scene image is on the card. Unbinds the rows from the
    /// vertex shaders when it writes them: bind [`Objects::view`] after.
    pub fn sync(
        &mut self,
        device: &Device,
        ctx: &Context,
        (scene, meshes, images): (&Scene, &Meshes, &[Slot]),
        time: f32,
    ) -> Result<(), String> {
        let count = scene.objects.len();
        let fresh = self.rows.len() != count;
        if fresh {
            self.rows.clear();
            self.rows.resize(count, Instance::default());
            self.placed.clear();
            self.placed.resize(count, NOT_PLACED);
            self.patches.reserve(count.saturating_sub(self.patches.capacity()));
        }
        self.patches.clear();
        let mut spinners_changed = fresh;
        for (i, object) in scene.objects.iter().enumerate() {
            let image = match object.material.pattern {
                Pattern::Texture(t) => images.get(t.index as usize).copied().flatten(),
                _ => None,
            };
            let uv = meshes.meshes.get(object.mesh.index()).and_then(Option::as_ref).is_some_and(|m| m.has_uvs());
            let placed = &mut self.placed[i];
            let look = Look { color: object.material.color, pattern: object.material.pattern, image, uv };
            // A spinner turned on the card (`spin.rs`) that kept its look and
            // everything but the time: its row is already right.
            let spun = spin::on_card(object);
            if spun && placed.spun && placed.look == Some(look) && placed.kept(object) {
                continue;
            }
            spinners_changed |= spun != placed.spun || spun;
            placed.spun = spun;
            // The usual still object: the same placement and look, so the same row.
            if !place(placed, object, time) && placed.look == Some(look) {
                continue;
            }
            placed.look = Some(look);
            let row = Instance::new(object, i, &placed.rows, image, uv);
            if bytes_of(&row) != bytes_of(&self.rows[i]) {
                self.rows[i] = row;
                self.patches.push(Patch { object: [i as u32, 0, 0, 0], row });
            }
        }
        if !matches!(&self.store, Some(s) if s.capacity >= count.max(1)) {
            // Made whole with every row, nothing left to scatter.
            self.store = None;
            self.store = Some(store(device, &self.rows, count.max(1).next_power_of_two().max(1024))?);
            self.patches.clear();
        }
        if spinners_changed {
            let spun = self.placed.iter().enumerate().filter(|(_, p)| p.spun).map(|(i, _)| i);
            self.spin.list(scene, spun);
        }
        if !self.patches.is_empty() {
            self.scatter(device, ctx)?;
        }
        // After the scatter: the spinners' placements over whatever it wrote.
        let store = self.store.as_ref().expect("made above");
        self.spin.turn(device, ctx, &store.write, time)
    }

    /// Writes this frame's changed rows into place on the card.
    fn scatter(&mut self, device: &Device, ctx: &Context) -> Result<(), String> {
        let n = self.patches.len();
        if !matches!(&self.upload, Some((_, _, capacity)) if *capacity >= n) {
            let capacity = n.next_power_of_two().max(256);
            let desc = BufferDesc {
                byte_width: (capacity * std::mem::size_of::<Patch>()) as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_SHADER_RESOURCE,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            let buffer = device.buffer(&desc, None)?;
            let view = buffer_view(device, &buffer, FORMAT_R32G32B32A32_UINT, capacity * (ROW + 1))?;
            self.upload = Some((buffer, view, capacity));
        }
        if self.scatter.is_none() {
            let shader = device.compute_shader(super::pipeline::bytecode("cs_scatter"))?;
            self.scatter = Some((shader, super::pipeline::constant_buffer(device, 16)?));
        }
        let (upload, upload_view, _) = self.upload.as_ref().expect("made above");
        let mapped = ctx.map(&upload.0, MAP_WRITE_DISCARD)?;
        // SAFETY: the mapped buffer holds at least `n` pairs and stays mapped until `unmap`.
        unsafe { std::ptr::copy_nonoverlapping(self.patches.as_ptr(), mapped.data.cast::<Patch>(), n) };
        ctx.unmap(&upload.0);
        let (shader, constants) = self.scatter.as_ref().expect("made above");
        ctx.write_buffer(constants, bytes_of(&[n as u32, 0, 0, 0]))?;
        let store = self.store.as_ref().expect("made by sync");
        // The rows can't be read by the vertex shaders while written here.
        ctx.vs_shader_views(SLOT, &[None]);
        ctx.cs_shader(Some(shader));
        ctx.cs_constant_buffers(COUNT_SLOT, &[constants]);
        ctx.cs_shader_views(PATCH_SLOT, &[Some(upload_view)]);
        ctx.cs_unordered_views(ROWS_SLOT, &[Some(&store.write)]);
        ctx.dispatch((n as u32).div_ceil(GROUP), 1, 1);
        ctx.cs_unordered_views(ROWS_SLOT, &[None]);
        ctx.cs_shader_views(PATCH_SLOT, &[None]);
        ctx.cs_shader(None);
        Ok(())
    }
}

/// A store of `capacity` rows holding `rows` first.
fn store(device: &Device, rows: &[Instance], capacity: usize) -> Result<Store, String> {
    let bytes = capacity * std::mem::size_of::<Instance>();
    let mut initial = vec![0u8; bytes];
    // SAFETY: `Instance` is plain f32s; `rows` fits in `initial` (capacity >= its length).
    let from = unsafe { std::slice::from_raw_parts(rows.as_ptr().cast::<u8>(), std::mem::size_of_val(rows)) };
    initial[..from.len()].copy_from_slice(from);
    let desc = BufferDesc {
        byte_width: bytes as u32,
        usage: USAGE_DEFAULT,
        bind_flags: BIND_SHADER_RESOURCE | BIND_UNORDERED_ACCESS,
        ..Default::default()
    };
    let buffer = device.buffer(&desc, Some(&initial))?;
    let elements = capacity * ROW;
    let view = buffer_view(device, &buffer, FORMAT_R32G32B32A32_FLOAT, elements)?;
    let uav = UnorderedViewDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        view_dimension: UAV_DIMENSION_BUFFER,
        union: [0, elements as u32, 0],
    };
    let write = device.unordered_view(&buffer.0, &uav)?;
    Ok(Store { _buffer: buffer, view, write, capacity })
}

fn buffer_view(device: &Device, buffer: &Buffer, format: u32, count: usize) -> Result<ShaderView, String> {
    let desc = ShaderViewDesc { format, view_dimension: SRV_DIMENSION_BUFFER, union: [0, count as u32, 0, 0] };
    device.shader_view(&buffer.0, Some(&desc))
}

/// Brings `placed.rows` to the object's placement at `time`; true if they
/// had to be worked out again (it moved, or it spins and the time changed).
/// The rows depend only on where it is at `time` (slid), its turn (a
/// slide's quaternion at `time`, for a physics body), size and spin.
fn place(placed: &mut Placed, o: &Object, time: f32) -> bool {
    let position = o.position_at(time);
    let turn = o.slide.as_ref().and_then(|s| s.turn_quat(time)).unwrap_or([0.0; 4]);
    let same = placed.position == position
        && placed.rotation == o.rotation
        && placed.scale == o.scale
        && placed.spin == o.spin
        && placed.turn == turn
        && (o.spin == Vec3::ZERO || placed.time == time);
    if !same {
        let rows = placement(o, time);
        let (look, spun) = (placed.look, placed.spun);
        *placed = Placed { position, rotation: o.rotation, scale: o.scale, spin: o.spin, turn, time, rows, look, spun };
    }
    !same
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_is_ten_float4s_the_number_first() {
        assert_eq!(std::mem::size_of::<Patch>(), (ROW + 1) * 16);
        assert_eq!(ROW, 9);
        let p = Patch { object: [7, 0, 0, 0], row: Instance::default() };
        assert_eq!(&bytes_of(&p)[..4], &7u32.to_le_bytes());
    }

    #[test]
    fn a_still_object_keeps_its_placement_and_a_spinning_one_follows_time() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(crate::mesh::Mesh::cube(1.0));
        let still = Object::new(cube, crate::scene::Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0);
        let spinning = still.clone().spinning(0.0, 1.0, 0.0);
        let mut placed = NOT_PLACED;
        assert!(place(&mut placed, &still, 0.0), "worked out the first time");
        assert_eq!(placed.rows, placement(&still, 0.0));
        assert!(!place(&mut placed, &still, 5.0), "a still object doesn't change with time");
        let moved = still.clone().at(1.0, 2.0, 4.0);
        assert!(place(&mut placed, &moved, 5.0));
        assert_eq!(placed.rows, placement(&moved, 5.0));
        let mut turning = NOT_PLACED;
        place(&mut turning, &spinning, 0.0);
        assert!(place(&mut turning, &spinning, 1.0));
        assert!(!place(&mut turning, &spinning, 1.0), "the same time twice: kept");
        assert_eq!(turning.rows, placement(&spinning, 1.0));
    }
}
