//! Each pixel's normal, roughness and motion on the card, beside the depth:
//! what later passes (ray traced reflections, ambient occlusion, a denoiser,
//! temporal anti-aliasing) start from. The lit pass writes them only when
//! something wants them (today the `normals`, `roughness` and `motion`
//! views, [`wanted`]), so a frame that doesn't pays nothing: it then draws
//! with `vs_scene_motion` / `vs_textured_motion` and `ps_lit_gbuffer` /
//! `ps_textured_gbuffer` into three targets at once:
//! - the light (RGBA16F, as always);
//! - normal and roughness, R10G10B10A2 (t61): the surface's normal (the
//!   normal map's where it has one) folded onto an octahedron, 10 + 10 bits;
//!   the roughness the light used, 10 bits; 2 bits: 3 where a surface was
//!   drawn, 0 where nothing was (cleared);
//! - motion, RG16F (t62): where the pixel's surface was on screen the frame
//!   before minus where it is, in pixels (the convention of FSR, XeSS and NRD).
//!
//! The frame before is the frame this renderer drew before ([`Motion`]):
//! each object's placement then (a per-instance stream, slot 3, the rows of
//! `constants::placement`), each posed mesh's vertices before its last pose
//! (slot 4, `meshes.rs`), and each pane's camera then (b7). The CPU's
//! `render::gbuffer` works out the same numbers. Nothing here reads a clock:
//! a frame's motion follows from the two frames' scenes and cameras alone.
//! The first frame that wants them, an object whose mesh changed, and a
//! mesh's first pose (no pose before it) move by nothing, on both renderers.
//!
//! The views draw the stored numbers as colors (`ps_show_gbuffer`, the CPU's
//! `gbuffer::color`) where the tone map would go. The renderers draw them
//! (`gpu12::outputs`); here: which views want them, and the frame before.

use super::constants::placement;
use crate::math::Mat4;
use crate::render::View;
use crate::scene::Scene;

/// Bytes per instance in the placements the frame before: three float4 rows.
const BEFORE_STRIDE: u32 = 48;

/// Whether a frame in `view` writes the per-pixel outputs.
pub fn wanted(view: View) -> bool {
    matches!(view, View::Normals | View::Roughness | View::Motion)
}

/// One object's placement rows the frame before, and its mesh then.
type Placed = ([[f32; 4]; 3], usize);

/// The frame before, as this renderer drew it (see the module notes).
#[derive(Default)]
pub struct Motion {
    /// Every object's placement and mesh in the last frame drawn with outputs.
    last: Vec<Placed>,
    /// This frame's, becoming `last` when it ends.
    now: Vec<Placed>,
    /// Each object's placement the frame before, for this frame.
    before: Vec<[[f32; 4]; 3]>,
    /// Each pane's camera (view and projection) in the last frame, and in this one.
    last_cameras: Vec<Option<Mat4>>,
    cameras: Vec<Option<Mat4>>,
    /// The frame before's placements by scene instance, and its capacity in instances.
    /// The bytes written into it, kept between frames.
    bytes: Vec<u8>,
    /// The last frame was drawn with outputs, and this one follows it: only
    /// then do posed meshes move (their vertices before the pose, `meshes.rs`).
    tracked: bool,
    continued: bool,
}

impl Motion {
    /// Starts a frame of `scene` at `time`: each object's placement now and
    /// the frame before. Without outputs, forgets the frame before.
    pub fn begin(&mut self, scene: &Scene, time: f32, on: bool) {
        if !on {
            self.last.clear();
            self.last_cameras.clear();
            self.tracked = false;
            return;
        }
        self.continued = self.tracked;
        self.now.clear();
        self.now.extend(scene.objects.iter().map(|o| {
            let rows = placement(o, time);
            ([rows[0], rows[1], rows[2]], o.mesh.index())
        }));
        // Another number of objects: which is which isn't known, so none moved.
        let same = self.last.len() == self.now.len();
        self.before.clear();
        self.before.extend(self.now.iter().enumerate().map(|(i, now)| match self.last.get(i) {
            Some(last) if same && last.1 == now.1 => last.0,
            _ => now.0,
        }));
        self.cameras.clear();
        // Room for every object, however many are in view, so later frames allocate nothing.
        self.bytes.clear();
        self.bytes.reserve(self.now.len() * BEFORE_STRIDE as usize);
    }

    /// Ends the frame: it becomes the frame before.
    pub fn end(&mut self, on: bool) {
        if on {
            // Copied, not swapped: each list keeps its room, so the second frame allocates nothing either.
            self.last.clear();
            self.last.extend_from_slice(&self.now);
            self.last_cameras.clear();
            self.last_cameras.extend_from_slice(&self.cameras);
            self.tracked = true;
        }
    }

    /// The placements the frame before of `objects` (the scene pass's instances, in
    /// order), as the bytes of the per-instance stream (three float4 rows each).
    pub(crate) fn before_bytes(&mut self, objects: &[u32]) -> &[u8] {
        self.bytes.clear();
        for &object in objects {
            let rows = self.before.get(object as usize).copied().unwrap_or_default();
            self.bytes.extend(rows.iter().flatten().flat_map(|f| f.to_le_bytes()));
        }
        &self.bytes
    }

    /// The last frame was drawn with outputs and this one follows it (posed meshes move).
    pub(crate) fn continued(&self) -> bool {
        self.continued
    }

    /// Pane `index`'s camera the frame before (its own now in the first
    /// frame), and remembers `now` for the next.
    pub(crate) fn camera(&mut self, index: usize, now: Mat4) -> Mat4 {
        if self.cameras.len() <= index {
            self.cameras.resize(index + 1, None);
        }
        self.cameras[index] = Some(now);
        self.last_cameras.get(index).copied().flatten().unwrap_or(now)
    }
}
