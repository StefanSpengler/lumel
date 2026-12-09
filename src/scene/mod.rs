//! What to draw. A [`Scene`] owns meshes, textures, the objects that place
//! those meshes in the world with a material, and the [`Environment`] (sun,
//! sky, fog). Nothing here knows how drawing works; that is the `render`
//! module's job.
//!
//! Files: `mod.rs` (Scene with its textures as `Vec<Arc<Texture>>`, Object
//! with its name, MeshId, object_bounds, label, find), `material.rs`
//! (Material, Pattern: Plain, Checker, `Texture(TextureUse: index, tile)`,
//! Missing; Checker), `environment.rs` (sun, sky, fog, how far the sun's
//! shadows reach: `shadow_distance` and its zones), `fog.rs` (the fog as
//! one medium: height, how it scatters light, its light volume), `atmosphere.rs` (the
//! physical sky's air: planet, Rayleigh, Mie, ozone, the sun's disc), `ao.rs` (ambient
//! occlusion and contact shadows from the screen's depth), `bounce.rs` (bounce
//! light's settings: the probe volume, its rays and updates), `light.rs` (Light: point lights and
//! spotlights, placed in the world or on a drawn object; the caps),
//! `model.rs` (models with parts: a carrier mesh, a drawn object per part
//! after it that follows it, `dressed` materials), `rigged.rs` (models that
//! move: their rig, an object's own copy of the meshes, posed vertices and
//! the revisions renderers that keep meshes watch), `marks.rs` (the lines
//! and labels scripts draw for one step, over the picture).
//!
//! Sun shadows follow the camera: whatever lies within `shadow_distance`
//! of it along its view casts and gets them (`render::cascades`).
//!
//! # How to add a material property
//!
//! 1. Add the field with a doc comment to `Material` in `material.rs` and set
//!    it in every constructor (they are `const fn`).
//! 2. Use it in `shading::shade4` (`render/shading.rs`) and in the test-only
//!    one-pixel `shade`, the same maths in the same order: tests compare the
//!    two bit for bit. Keep both pure.
//! 3. Test it in `shading.rs` by comparing two shaded results.
//! 4. The graphics card: no spare slot is left in `Instance`
//!    (`gpu/constants.rs`; images use albedo.w, checker and pick.w). Add a
//!    float4 to `Instance`, fill it in `Instance::new`, add the matching
//!    `instance(...)` element in `scene_elements` (`gpu/pipeline.rs`), and in
//!    `shaders.hlsl` add it to `Instance`, `SceneOut` and `material_of`. Fix
//!    the size in `layouts_match_the_hlsl_constant_buffers`. `tests/gpu.rs`
//!    must still pass.

mod ao;
mod atmosphere;
mod bounce;
mod environment;
mod fog;
mod light;
mod marks;
mod material;
mod model;
mod rigged;

pub use ao::{Ao, Contact};
pub use atmosphere::Atmosphere;
pub use bounce::{Bounce, MAX_PROBES};
pub use environment::{Environment, AMBIENT_FILL, SUN_BRIGHTNESS, SUN_COLOR};
pub use fog::{Fog, FogQuality};
pub use light::{
    Light, LightKind, LightShape, MAX_CLUSTER_LIGHTS, MAX_SHADOWED_SPOTS, MAX_SHADOW_CONE, MAX_VIEW_LIGHTS,
};
pub use marks::{Marks, MAX_MARKS};
pub use material::{
    legacy_reflect, legacy_shiny, Checker, Finish, Maps, Material, Pattern, TextureUse, DEFAULT_FINISH,
};
pub use model::dressed;
pub use rigged::{Pose, Rigged};

use crate::math::{Aabb, Mat4, Vec3};
use crate::mesh::Mesh;
use crate::texture::Texture;
use std::sync::Arc;

/// Handle to a mesh stored in a [`Scene`]. Only [`Scene::add_mesh`] makes one,
/// so a mesh handle can't be mixed up with an object index.
/// Four bytes, not a `usize`: see `an_object_fits_in_two_cache_lines`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshId(u32);

impl MeshId {
    /// Where the mesh sits in [`Scene::meshes`].
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// An object's name: one pointer wide (a `Box<str>` is two), and no
/// allocation for an empty one; reads as a `&str`. See `an_object_fits_in_two_cache_lines`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Name(Option<Box<Box<str>>>);

impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        self.0.as_deref().map_or("", |s| s)
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Name {
        Name((!s.is_empty()).then(|| Box::new(s.into())))
    }
}

impl From<String> for Name {
    fn from(s: String) -> Name {
        Name::from(s.as_str())
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self)
    }
}

/// [`Object::shadow_opacity`] when it follows the object's opacity (the default).
pub const SHADOW_FOLLOWS_OPACITY: f32 = -1.0;
/// The cells of the 3x3 shadow pattern: a full shadow covers them all.
pub const SHADOW_CELLS: u8 = 9;

/// One mesh placed in the world. Build it with the chained setters:
/// `Object::new(mesh, material).at(0.0, 1.0, 0.0).spinning(0.0, 1.0, 0.0)`.
#[derive(Clone, Debug)]
pub struct Object {
    /// What reports and warnings call it ("red sphere"). Empty = "object N".
    pub name: Name,
    pub mesh: MeshId,
    pub position: Vec3,
    /// Euler angles in radians, applied Z, then X, then Y.
    pub rotation: Vec3,
    pub scale: Vec3,
    /// Extra rotation per second (radians), for simple animation.
    pub spin: Vec3,
    /// A straight slide away from `position` and back (doors, lifts), or none.
    /// Boxed: most objects have none, and `Object` must stay small (see the test above).
    pub slide: Option<Box<Slide>>,
    pub material: Material,
    pub casts_shadow: bool,
    /// The layers it is in, a bit each (a scene file's `layer` names, else
    /// [`DEFAULT_LAYER`]): a camera that hides one of them doesn't draw it
    /// (`render::Pane::hide`), and every system that collides, touches or
    /// asks the world reads the same bits (`collision::Filter`).
    pub layers: Layers,
    /// How much it covers what is behind it, 0 to 1 (default 1). Below 1 it
    /// is drawn see-through, after the opaque objects (`render::translucent`).
    pub opacity: f32,
    /// How dark its shadow is, 0 (none) to 1, or [`SHADOW_FOLLOWS_OPACITY`]
    /// (the default); [`Object::shadow_cells`] is what drawing uses.
    pub shadow_opacity: f32,
    /// Where it goes among see-through objects: lower draws first, the
    /// camera distance only breaks ties (default 0).
    pub order: f32,
}

/// A set of layers, one bit each: the scene's named layers from bit 0 up
/// (at most [`MAX_LAYERS`]) and [`DEFAULT_LAYER`] on top (16 bits keep
/// [`Object`] at 128 bytes; a wider set made it 136).
pub type Layers = u16;
/// The layer every object is in until a `layer` line says otherwise (named `default`).
pub const DEFAULT_LAYER: Layers = 1 << (Layers::BITS - 1);
/// Every layer: what a mask meets when nothing narrows it (`all`).
pub const ALL_LAYERS: Layers = Layers::MAX;
/// How many layer names one world can have besides `default`.
pub const MAX_LAYERS: usize = Layers::BITS as usize - 1;

/// A slide from the object's `position` to `to`: back and forth for ever
/// (`repeat`), or once and then it stays. Where it is depends only on the
/// animation time, so any frame between two steps is an in-between picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub to: Vec3,
    /// Seconds from one end to the other.
    pub seconds: f32,
    pub repeat: bool,
    /// Seconds it slid in earlier runs (before it was last stopped).
    pub done: f32,
    /// The animation time it last started at, or `None` while stopped.
    pub since: Option<f32>,
    /// A turn along the slide, as two unit quaternions (x, y, z, w), from
    /// the start to the end. When set it replaces the object's `rotation`
    /// and `spin` (a physics body's pose between two steps; `physics`).
    pub turn: Option<[[f32; 4]; 2]>,
}

impl Slide {
    /// Seconds it has slid by animation time `time`.
    pub fn elapsed(&self, time: f32) -> f32 {
        self.done + self.since.map_or(0.0, |since| (time - since).max(0.0))
    }

    /// How far along at `time`: 0 at the object's position, 1 at `to`.
    pub fn progress(&self, time: f32) -> f32 {
        let u = self.elapsed(time) / self.seconds;
        if !self.repeat {
            return u.min(1.0);
        }
        let back_and_forth = u.rem_euclid(2.0);
        if back_and_forth <= 1.0 {
            back_and_forth
        } else {
            2.0 - back_and_forth
        }
    }

    /// Starts it at `time` (nothing if it runs already).
    pub fn start(&mut self, time: f32) {
        self.since = self.since.or(Some(time));
    }

    /// Stops it where it is at `time`.
    pub fn stop(&mut self, time: f32) {
        self.done = self.elapsed(time);
        self.since = None;
    }

    /// The turn at `time` as a unit quaternion, if it turns: the two blended
    /// by the progress and made unit again (no sines: plain maths at any frame).
    pub fn turn_quat(&self, time: f32) -> Option<[f32; 4]> {
        let [a, b] = self.turn?;
        if a == b {
            return Some(a);
        }
        let t = self.progress(time);
        // The shorter way round: q and -q are the same turn.
        let sign = if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] < 0.0 { -1.0 } else { 1.0 };
        let q: [f32; 4] = std::array::from_fn(|i| a[i] + (b[i] * sign - a[i]) * t);
        let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        Some(q.map(|c| c / len))
    }

    /// The turn at `time` as a matrix, if it turns ([`Slide::turn_quat`]).
    pub fn turn_at(&self, time: f32) -> Option<Mat4> {
        let [x, y, z, w] = self.turn_quat(time)?;
        Some(Mat4 {
            m: [
                [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y), 0.0],
                [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x), 0.0],
                [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y), 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        })
    }
}

impl Object {
    pub fn new(mesh: MeshId, material: Material) -> Self {
        Self {
            name: Name::default(),
            mesh,
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
            spin: Vec3::ZERO,
            slide: None,
            material,
            casts_shadow: true,
            layers: DEFAULT_LAYER,
            opacity: 1.0,
            shadow_opacity: SHADOW_FOLLOWS_OPACITY,
            order: 0.0,
        }
    }

    /// Whether it is drawn see-through (translucent): opacity below 1 (`render::translucent`).
    pub fn translucent(&self) -> bool {
        self.opacity < 1.0
    }

    /// How dark its shadow is, 0 to 1: its `shadow_opacity`, or its opacity
    /// while that follows it; 0 with `casts_shadow` off.
    pub fn shadow_amount(&self) -> f32 {
        match (self.casts_shadow, self.shadow_opacity) {
            (false, _) => 0.0,
            (true, s) if s == SHADOW_FOLLOWS_OPACITY => self.opacity,
            (true, s) => s,
        }
    }

    /// How many of the 9 cells of the shadow pattern it covers
    /// ([`SHADOW_CELLS`]), its shadow amount rounded to ninths: 0 casts no
    /// shadow, 9 a full one, anything between a lighter one
    /// (`render::translucent::covers`).
    pub fn shadow_cells(&self) -> u8 {
        match self.shadow_amount() {
            // Full and no shadows (nearly every object) without rounding.
            a if a >= 1.0 => SHADOW_CELLS,
            a if a > 0.0 => (a * SHADOW_CELLS as f32).round() as u8,
            _ => 0,
        }
    }

    pub fn named(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }

    pub fn at(mut self, x: f32, y: f32, z: f32) -> Self {
        self.position = Vec3::new(x, y, z);
        self
    }

    pub fn scaled(mut self, x: f32, y: f32, z: f32) -> Self {
        self.scale = Vec3::new(x, y, z);
        self
    }

    pub fn rotated(mut self, x: f32, y: f32, z: f32) -> Self {
        self.rotation = Vec3::new(x, y, z);
        self
    }

    pub fn spinning(mut self, x: f32, y: f32, z: f32) -> Self {
        self.spin = Vec3::new(x, y, z);
        self
    }

    pub fn no_shadow(mut self) -> Self {
        self.casts_shadow = false;
        self
    }

    /// Where the object is at animation time `time`: `position`, moved along its slide.
    pub fn position_at(&self, time: f32) -> Vec3 {
        match &self.slide {
            None => self.position,
            Some(slide) => self.position + (slide.to - self.position) * slide.progress(time),
        }
    }

    /// Whether it looks different at different times (it spins or slides).
    pub fn moves(&self) -> bool {
        self.spin != Vec3::ZERO || self.slide.is_some()
    }

    /// Whether its slide turns it (a physics body; see [`Slide::turn`]).
    pub fn turns_by_slide(&self) -> bool {
        self.slide.as_ref().is_some_and(|s| s.turn.is_some())
    }

    /// Its turn at animation time `time` (no move, no size).
    pub fn turn_matrix(&self, time: f32) -> Mat4 {
        if let Some(turn) = self.slide.as_ref().and_then(|s| s.turn_at(time)) {
            return turn;
        }
        let r = self.rotation + self.spin * time;
        Mat4::rotation_y(r.y) * Mat4::rotation_x(r.x) * Mat4::rotation_z(r.z)
    }

    /// A copy of it called `name`, without copying its own name first.
    pub fn renamed(&self, name: Name) -> Object {
        Object {
            name,
            mesh: self.mesh,
            position: self.position,
            rotation: self.rotation,
            scale: self.scale,
            spin: self.spin,
            slide: self.slide.clone(),
            material: self.material.clone(),
            casts_shadow: self.casts_shadow,
            layers: self.layers,
            opacity: self.opacity,
            shadow_opacity: self.shadow_opacity,
            order: self.order,
        }
    }

    /// Object-to-world matrix at animation time `time` (seconds).
    pub fn model_matrix(&self, time: f32) -> Mat4 {
        if let Some(turn) = self.slide.as_ref().and_then(|s| s.turn_at(time)) {
            return Mat4::translation(self.position_at(time)) * turn * Mat4::scale(self.scale);
        }
        let r = self.rotation + self.spin * time;
        Mat4::translation(self.position_at(time))
            * Mat4::rotation_y(r.y)
            * Mat4::rotation_x(r.x)
            * Mat4::rotation_z(r.z)
            * Mat4::scale(self.scale)
    }
}

#[derive(Clone, Debug)]
pub struct Scene {
    /// Names this exact list of meshes: new for every new scene, every
    /// added mesh and every posed one (`rigged.rs`), kept by a clone. Renderers that keep meshes (the graphics
    /// card) start over when it changes, as when the window reloads a scene file.
    meshes_id: u64,
    meshes: Vec<Mesh>,
    /// The box around each mesh, worked out once when it is added.
    mesh_bounds: Vec<Option<Aabb>>,
    /// The farthest vertex of each mesh from its own origin, worked out once when it is added.
    mesh_radius: Vec<f32>,
    /// Whether each mesh is closed, once something asked ([`Scene::mesh_closed`]).
    closed: Vec<std::sync::OnceLock<bool>>,
    /// What each mesh is: plain, a model's carrier, or one of its parts (`model.rs`).
    roles: Vec<model::Role>,
    /// Some mesh is a model's carrier ([`Scene::follow_all_parts`] has work).
    has_models: bool,
    /// Each mesh's (shape, vertices) revision: unique numbers, the second new
    /// whenever [`Scene::pose_mesh`] moves its vertices (`rigged.rs`).
    revisions: Vec<[u64; 2]>,
    /// Models that move: each carrier with its rig and its parts' skins (`rigged.rs`).
    rigs: Vec<(MeshId, rigged::Rigged)>,
    /// Drawn grouped by mesh in this order ([`Scene::draw_order`]). Put big
    /// objects that cover a lot (the floor) last, so pixels hidden behind
    /// nearer objects are not shaded first.
    pub objects: Vec<Object>,
    /// The images objects show (`TextureUse::index`). Shared, so cloning a
    /// scene copies no texels; renderers notice a different list by its pointers.
    pub textures: Vec<Arc<Texture>>,
    pub env: Environment,
    /// Point lights and spotlights, added to the sun and sky (`light.rs`).
    /// Empty in most scenes, which then cost nothing more to draw.
    pub lights: Vec<Light>,
    /// Particle emitters and their live particles (`crate::particles`),
    /// drawn after the opaque objects, sorted among the see-through ones.
    /// Empty in most scenes, which then cost nothing more to draw.
    pub particles: Vec<crate::particles::Swarm>,
    /// The names of the layer bits in [`Object::layers`] (bit `i` is
    /// `layers[i]`), for reports; drawing reads only the bits.
    pub layers: Vec<String>,
    /// Lines and labels scripts drew this step (`marks.rs`), over the picture.
    /// Empty in most scenes, which then cost nothing more to draw.
    pub marks: Marks,
}

/// The next `Scene::meshes_id` (only ever counts up; never part of a picture).
static NEXT_MESHES_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_meshes_id() -> u64 {
    NEXT_MESHES_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for Scene {
    fn default() -> Self {
        Scene {
            meshes_id: next_meshes_id(),
            meshes: Vec::new(),
            mesh_bounds: Vec::new(),
            mesh_radius: Vec::new(),
            closed: Vec::new(),
            roles: Vec::new(),
            has_models: false,
            revisions: Vec::new(),
            rigs: Vec::new(),
            objects: Vec::new(),
            textures: Vec::new(),
            env: Environment::default(),
            lights: Vec::new(),
            particles: Vec::new(),
            layers: Vec::new(),
            marks: Marks::default(),
        }
    }
}

impl Scene {
    /// Names the scene's list of meshes: two scenes with the same id have the same meshes.
    pub fn meshes_id(&self) -> u64 {
        self.meshes_id
    }

    /// The farthest vertex of mesh `id` from the mesh's own origin.
    pub fn mesh_radius(&self, id: MeshId) -> f32 {
        self.mesh_radius[id.index()]
    }

    /// The box around mesh `id` in its own space, `None` if it has no vertices.
    pub fn mesh_box(&self, id: MeshId) -> Option<Aabb> {
        self.mesh_bounds[id.index()]
    }

    /// Stores a mesh; use the returned handle in [`Object::new`].
    pub fn add_mesh(&mut self, mesh: Mesh) -> MeshId {
        self.meshes_id = next_meshes_id();
        self.revisions.push([self.meshes_id; 2]);
        self.mesh_bounds.push(mesh.bounds());
        self.mesh_radius.push(mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max));
        self.roles.push(model::Role::Plain);
        self.closed.push(std::sync::OnceLock::new());
        self.meshes.push(mesh);
        MeshId(u32::try_from(self.meshes.len() - 1).expect("at most 4 billion meshes"))
    }

    /// Whether mesh `id` is closed ([`Mesh::is_closed`]), worked out the
    /// first time a see-through object asks.
    pub fn mesh_closed(&self, id: MeshId) -> bool {
        *self.closed[id.index()].get_or_init(|| self.meshes[id.index()].is_closed())
    }

    /// The order both renderers draw the objects in, so where two are at
    /// exactly the same depth the same one (the first drawn) shows on both:
    /// meshes in the order the objects first use them, and for each mesh its
    /// objects without an image, then those with one, each in scene order;
    /// then the cutouts (`Material::cutout`) the same way, after all the rest.
    /// The card draws each of those runs as one instanced draw.
    pub fn draw_order(&self) -> Vec<usize> {
        let mut rank = vec![usize::MAX; self.meshes.len()];
        let mut ranks = 0;
        for o in &self.objects {
            if rank[o.mesh.index()] == usize::MAX {
                (rank[o.mesh.index()], ranks) = (ranks, ranks + 1);
            }
        }
        let run = |o: &Object| match o.material.cutout() {
            Some(_) => ranks * 2 + rank[o.mesh.index()],
            None => rank[o.mesh.index()] * 2 + o.material.is_textured() as usize,
        };
        // Where each run starts, counted, then filled in scene order.
        let mut next = vec![0; ranks * 3 + 1];
        for o in &self.objects {
            next[run(o) + 1] += 1;
        }
        for r in 1..next.len() {
            next[r] += next[r - 1];
        }
        let mut order = vec![0; self.objects.len()];
        for (i, o) in self.objects.iter().enumerate() {
            order[next[run(o)]] = i;
            next[run(o)] += 1;
        }
        order
    }

    /// The world-space box around object `index` at animation time `time`,
    /// or `None` if its mesh is empty.
    pub fn object_bounds(&self, index: usize, time: f32) -> Option<Aabb> {
        let object = &self.objects[index];
        self.mesh_bounds[object.mesh.index()].map(|b| b.transformed(&object.model_matrix(time)))
    }

    /// [`Scene::object_bounds`] with the object's model matrix already worked out.
    pub fn placed_bounds(&self, index: usize, model: &Mat4) -> Option<Aabb> {
        self.mesh_bounds[self.objects[index].mesh.index()].map(|b| b.transformed(model))
    }

    /// What to call object `index` in reports: its name, or "object N".
    pub fn label(&self, index: usize) -> String {
        match &*self.objects[index].name {
            "" => format!("object {index}"),
            name => name.to_string(),
        }
    }

    /// Finds an object by its index ("3") or its name ("red sphere", any case).
    pub fn find(&self, index_or_name: &str) -> Option<usize> {
        match index_or_name.trim().parse::<usize>() {
            Ok(i) => (i < self.objects.len()).then_some(i),
            Err(_) => self.objects.iter().position(|o| o.name.eq_ignore_ascii_case(index_or_name.trim())),
        }
    }

    pub fn mesh(&self, id: MeshId) -> &Mesh {
        &self.meshes[id.index()]
    }

    /// Every mesh, in the order [`Scene::add_mesh`] stored them.
    pub fn meshes(&self) -> &[Mesh] {
        &self.meshes
    }

    /// Adds an object and returns its index in `objects`; a model's parts
    /// follow it (`model.rs`). Panics if its mesh handle points past this
    /// scene's meshes (a handle from a bigger scene). A handle from another
    /// scene that happens to be in range is not caught.
    pub fn add(&mut self, object: Object) -> usize {
        assert!(object.mesh.index() < self.meshes.len(), "object uses an unknown mesh (a handle from another scene?)");
        self.objects.push(object);
        let index = self.objects.len() - 1;
        self.push_parts(index);
        index
    }

    pub fn triangle_count(&self) -> usize {
        self.objects.iter().map(|o| self.mesh(o.mesh).triangles.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_matrix_places_and_spins() {
        let mut scene = Scene::default();
        let mesh = scene.add_mesh(Mesh::cube(1.0));
        let obj = Object::new(mesh, Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0).spinning(0.0, 1.0, 0.0);
        assert_eq!(obj.model_matrix(0.0).transform_point(Vec3::ZERO), Vec3::new(1.0, 2.0, 3.0));
        let turned = obj.model_matrix(std::f32::consts::FRAC_PI_2).transform_point(Vec3::new(1.0, 0.0, 0.0));
        assert!((turned - Vec3::new(1.0, 2.0, 2.0)).length() < 1e-5, "{turned:?}");
    }

    #[test]
    fn objects_are_drawn_by_mesh_plain_before_textured_each_in_scene_order() {
        let mut scene = Scene::default();
        let (unused, a, b) =
            (scene.add_mesh(Mesh::cube(1.0)), scene.add_mesh(Mesh::cube(2.0)), scene.add_mesh(Mesh::cube(3.0)));
        let (plain, image) = (Material::matte(Vec3::ONE), Material::matte(Vec3::ONE).textured(0, [1.0, 1.0]));
        for (mesh, material) in [(b, &image), (a, &plain), (b, &plain), (a, &image), (b, &image), (a, &plain)] {
            scene.objects.push(Object::new(mesh, material.clone()));
        }
        let _ = unused;
        assert_eq!(scene.draw_order(), [2, 0, 4, 1, 5, 3]);
    }

    #[test]
    fn an_object_fits_in_two_cache_lines() {
        // Measured: 8 bytes more (136) made the 10,000-object world 0.15 ms
        // (25%) slower a frame on the graphics card, where the processor walks
        // every object each frame. New fields go behind a Box, or make room.
        assert!(std::mem::size_of::<Object>() <= 128, "{}", std::mem::size_of::<Object>());
    }

    #[test]
    fn slides_go_back_and_forth_or_once_and_can_stop_and_go_on() {
        let mut scene = Scene::default();
        let mesh = scene.add_mesh(Mesh::cube(1.0));
        let slide =
            Slide { to: Vec3::new(4.0, 0.0, 0.0), seconds: 2.0, repeat: true, done: 0.0, since: Some(0.0), turn: None };
        let mut o = Object::new(mesh, Material::matte(Vec3::ONE));
        o.slide = Some(Box::new(slide));
        let x = |o: &Object, t: f32| o.position_at(t).x;
        assert_eq!([x(&o, 0.0), x(&o, 1.0), x(&o, 2.0), x(&o, 3.0), x(&o, 4.0)], [0.0, 2.0, 4.0, 2.0, 0.0]);
        assert_eq!(o.model_matrix(1.0).transform_point(Vec3::ZERO).x, 2.0, "the drawn place is the slid one");
        o.slide = Some(Box::new(Slide { repeat: false, since: None, ..slide }));
        assert_eq!(x(&o, 9.0), 0.0, "waits while stopped");
        o.slide.as_mut().unwrap().start(5.0);
        assert_eq!([x(&o, 4.0), x(&o, 6.0), x(&o, 99.0)], [0.0, 2.0, 4.0], "once, then stays");
        let s = o.slide.as_mut().unwrap();
        s.stop(5.5);
        s.start(10.0);
        assert_eq!(x(&o, 10.5), 2.0, "goes on from where it stopped");
        assert!(o.moves() && !Object::new(mesh, Material::matte(Vec3::ONE)).moves());
    }

    #[test]
    fn counts_triangles_of_every_object() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(2.0, 0.0, 0.0));
        assert_eq!(scene.triangle_count(), 24);
    }

    #[test]
    fn objects_have_world_boxes_labels_and_can_be_found() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(2.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).named("Big Box").at(5.0, 1.0, 0.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).scaled(2.0, 1.0, 1.0));
        let b = scene.object_bounds(0, 0.0).unwrap();
        assert!(
            (b.min - Vec3::new(4.0, 0.0, -1.0)).length() < 1e-5 && (b.max - Vec3::new(6.0, 2.0, 1.0)).length() < 1e-5
        );
        assert!((scene.object_bounds(1, 0.0).unwrap().size().x - 4.0).abs() < 1e-5);
        assert_eq!((scene.label(0), scene.label(1)), ("Big Box".to_string(), "object 1".to_string()));
        assert_eq!(
            (scene.find("big box"), scene.find("1"), scene.find("7"), scene.find("nope")),
            (Some(0), Some(1), None, None)
        );
    }

    #[test]
    #[should_panic(expected = "unknown mesh")]
    fn a_mesh_handle_past_the_scenes_meshes_is_rejected() {
        let mut big = Scene::default();
        big.add_mesh(Mesh::cube(1.0));
        let second = big.add_mesh(Mesh::cube(1.0));
        let mut small = Scene::default();
        small.add_mesh(Mesh::cube(1.0));
        small.add(Object::new(second, Material::matte(Vec3::ONE)));
    }
}
