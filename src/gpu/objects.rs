//! Every object's [`Row`] (its [`Instance`] and its culling sphere), kept on the card between frames. The
//! vertex shaders read an object's row by its number (`instance_of`, t96),
//! so a pass's instance stream is only the numbers of the objects it draws
//! (`instances.rs`), four bytes each, not the 176-byte rows. The culling
//! sphere is what the card culls with in big worlds (`culling.rs`).
//!
//! Each frame the rows are worked out again on the CPU and compared with
//! what the card holds; only the changed ones go up, as (number, row)
//! pairs in one small buffer that `cs_scatter` writes into place. A still
//! scene uploads nothing; spinning objects turn on the card (`spin.rs`). A row
//! depends on the object's placement (kept per object until it moves,
//! [`place`]), its material's pattern and colors, where its image is on the
//! card and whether its mesh has UVs; the store is made again (whole, with
//! its rows as initial data) when the scene outgrows it.

use super::constants::{bytes_of, placement, Instance, Slot};
use super::instances::MeshInfo;
use super::spin;
use crate::math::Vec3;
use crate::scene::{Object, Pattern, Scene, SHADOW_CELLS};

/// The vertex shader slot the rows are read from (`object_rows` in `shaders.hlsl`).
pub const SLOT: u32 = 96;
/// The compute slots of `cs_scatter`: the pairs (t), the rows (u), the count (b).
pub const PATCH_SLOT: u32 = 97;
pub const ROWS_SLOT: u32 = 4;
pub const COUNT_SLOT: u32 = 12;
/// Float4s per row (`ROW_FLOAT4S` in `shaders.hlsl`).
pub const ROW: usize = std::mem::size_of::<Row>() / 16;
/// Threads per `cs_scatter` group.
pub const GROUP: u32 = 64;

/// An object's row on the card: its [`Instance`], then what culling on the
/// card tests (`culling.rs`): its sphere (centre, radius), then its shadow
/// sphere's radius (`render::casters::sphere`), 1 if it casts a full
/// shadow, its layers, and 1 if it is see-through.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Row {
    pub instance: Instance,
    pub cull: [[f32; 4]; 2],
}

/// One changed row on its way up: the object's number (in `x`), then its row.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Patch {
    pub object: [u32; 4],
    pub row: Row,
}

/// What an object's row takes from it besides its placement.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    color: Vec3,
    pattern: Pattern,
    image: Slot,
    uv: bool,
    /// Its mesh and that mesh's radius on the card and in the scene (a posed mesh's changes).
    mesh: (usize, f32, f32),
    layers: u16,
    cells: u8,
    see_through: bool,
    /// Its group kind (`instances::kind_of`): plain, textured or cutout.
    kind: usize,
}

impl Look {
    /// Draws in the scene pass's groups the card culls (`culling.rs`): it
    /// covers what is behind it. Its shadow goes in the zones' groups too
    /// when it casts a full one.
    pub fn plain(&self) -> bool {
        !self.see_through
    }

    /// Casts a shadow drawn alone, cell by cell: see-through or lighter.
    pub fn alone(&self) -> bool {
        self.cells > 0 && (self.see_through || self.cells != SHADOW_CELLS)
    }

    /// What decides its place in the card's groups (`culling.rs`): its
    /// mesh, images, whether it is in the groups and whether its shadow is
    /// drawn alone. A new color or pattern changes its row, not the groups.
    pub fn group(&self) -> (usize, usize, bool, bool) {
        (self.mesh.0, self.kind, self.plain(), self.alone())
    }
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

#[derive(Default)]
pub struct Objects {
    /// What the card holds, per object.
    rows: Vec<Row>,
    placed: Vec<Placed>,
    /// This frame changed the objects, or some object's mesh, layers,
    /// shadow, see-through or textured look: the groups are to be made again.
    pub reshaped: bool,
    /// This frame's changed rows.
    patches: Vec<Patch>,
    /// The objects turned on the card.
    pub spin: spin::Spinners,
}

impl Objects {
    /// Object `i`'s mesh and group kind (`instances::kind_of`), if it is
    /// drawn in the groups the card culls (see [`Look::plain`]).
    pub fn plain(&self, i: usize) -> Option<(usize, usize)> {
        let look = self.placed.get(i)?.look?;
        look.plain().then_some((look.mesh.0, look.kind))
    }

    /// Whether object `i` casts a shadow drawn alone (see [`Look::alone`]).
    pub fn alone(&self, i: usize) -> bool {
        self.placed.get(i).and_then(|p| p.look).is_some_and(|look| look.alone())
    }

    /// Every object's row as the card holds it (once the card sent the patches).
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// This frame's changed rows, as `cs_scatter` reads them (t97: the number, then the row).
    pub fn patches(&self) -> &[Patch] {
        &self.patches
    }

    /// The card's store was made again holding every row: nothing left to scatter.
    pub fn forget_patches(&mut self) {
        self.patches.clear();
    }

    /// Brings the rows up to date with `scene` at `time` on the CPU (nothing
    /// sent yet: the card sends [`Objects::patches`]); `images` says
    /// where each scene image is on the card.
    pub fn update(&mut self, scene: &Scene, meshes: &impl MeshInfo, images: &[Slot], time: f32) {
        let count = scene.objects.len();
        let fresh = self.rows.len() != count;
        if fresh {
            // Objects came or went: each number keeps what it held, and is
            // compared below like any other (a spawn sends only the new rows).
            for (i, p) in self.placed.iter().enumerate().skip(count) {
                if p.spun {
                    self.spin.stop(i);
                }
            }
            self.rows.resize(count, Row::default());
            self.placed.resize(count, NOT_PLACED);
            self.spin.resize(count);
            self.patches.reserve(count.saturating_sub(self.patches.capacity()));
        }
        self.patches.clear();
        self.reshaped = fresh;
        for (i, object) in scene.objects.iter().enumerate() {
            let image = match object.material.pattern {
                Pattern::Texture(t) => images.get(t.index as usize).copied().flatten(),
                _ => None,
            };
            let m = object.mesh.index();
            let mesh = if m < meshes.count() { meshes.shape(m) } else { None };
            let look = Look {
                color: object.material.color,
                pattern: object.material.pattern,
                image,
                uv: mesh.is_some_and(|m| m.uvs),
                // A mesh without triangles is never drawn: any radius does (not NaN, which never matches).
                mesh: (m, mesh.map_or(0.0, |m| m.radius), scene.mesh_radius(object.mesh)),
                layers: object.layers,
                cells: object.shadow_cells(),
                see_through: object.translucent(),
                kind: super::instances::kind_of(&object.material),
            };
            let placed = &mut self.placed[i];
            // A spinner turned on the card (`spin.rs`) that kept its look and
            // everything but the time: its row is already right.
            let spun = spin::on_card(object);
            if spun && placed.spun && placed.look == Some(look) && placed.kept(object) {
                continue;
            }
            // A spinner that stops: the card holds the angle it last turned
            // it to, not `rows[i]`, so its row goes up whatever it compares to.
            let stopped = placed.spun && !spun;
            // The card's list follows: this spinner's entry (new or changed), or none.
            if spun {
                self.spin.spin(i, object);
            } else if stopped {
                self.spin.stop(i);
            }
            placed.spun = spun;
            // The usual still object: the same placement and look, so the same row.
            if !place(placed, object, time) && placed.look == Some(look) && !stopped {
                continue;
            }
            self.reshaped |= placed.look.map(|l| l.group()) != Some(look.group());
            placed.look = Some(look);
            let instance = Instance::new(object, i, &placed.rows, image, look.uv);
            let position = placed.position;
            let reach = look.mesh.2 * object.scale.x.abs().max(object.scale.y.abs()).max(object.scale.z.abs());
            // Caster: 1 casts a full shadow (the card's culling lists it in the zones), a fraction a lighter one, 0 none.
            let caster = match look.cells {
                SHADOW_CELLS => 1.0,
                0 => 0.0,
                _ => 0.25,
            };
            let flags = [reach, caster, look.layers as f32, look.see_through as u8 as f32];
            let radius = super::cull::object_radius(look.mesh.1, object.scale);
            let row = Row { instance, cull: [[position.x, position.y, position.z, radius], flags] };
            if stopped || bytes_of(&row) != bytes_of(&self.rows[i]) {
                self.rows[i] = row;
                self.patches.push(Patch { object: [i as u32, 0, 0, 0], row });
            }
        }
    }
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
    fn a_pair_is_twelve_float4s_the_number_first() {
        assert_eq!(std::mem::size_of::<Patch>(), (ROW + 1) * 16);
        assert_eq!(ROW, 11, "ROW_FLOAT4S in shaders.hlsl");
        let p = Patch { object: [7, 0, 0, 0], row: Row::default() };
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
