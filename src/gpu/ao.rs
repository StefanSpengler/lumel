//! The screen's own shadows on the card: ambient occlusion and contact
//! shadows (`scene::ao`), the CPU's `render::ao` and `render::contact` in
//! `ps_ao`, `ps_ao_blur` and `ps_contact` (`shaders.hlsl`), step for step.
//!
//! They work from the depth of what shows, so a pane that wants either
//! draws the depth prepass first (on for it whatever `depth-prepass` says).
//! Then, before the lit pass, over the pane:
//! - ambient occlusion: `ps_ao` into an R8 picture, `ps_ao_blur` from it
//!   into a second (t65), which the lit pass reads when the frame's `ao_on`
//!   says so, taking the smaller of it and the material's own occlusion;
//! - contact shadows: `ps_contact` multiplied into the sun's shadow mask
//!   (blend: mask times its output), so the lit pass needs nothing new. A
//!   scene with `shadow off` objects first draws which surfaces cast
//!   (`vs_casters`, `ps_casters`: a picture cleared to 1, then the `shadow
//!   off` objects drawn with depth EQUAL writing 0, into the raw occlusion's
//!   picture once the blur is done with it); the march steps over the 0s. A
//!   `shadow off` surface exactly on a casting one wins, as on the CPU.
//!
//! The `ao` and `contact` debug views draw their picture into the second
//! R8 picture and `ps_debug` shows it. The pictures are the size of the
//! scene targets, made the first time they draw and again when the size
//! changes (the old ones go first); nothing is made per frame. Their time
//! counts in the scene's (`ms_pixels`). The renderers draw them
//! (`gpu12::ao`, `gpuvk::ao`); here: which passes, and their constants.

use crate::camera::Camera;
use crate::math::Vec4;
use crate::render::screen_space::ScreenSpace;
use crate::render::View;
use crate::scene::{Environment, Scene};

/// The passes' constant buffer slot (`Screen` in `shaders.hlsl`).
pub const CONSTANTS_SLOT: u32 = 9;

/// The `Screen` constant buffer: the pane's projection (`ScreenSpace`), then the passes' values.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenConstants {
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    pub p2: [f32; 4],
    /// Radius, thickness, intensity, directions.
    pub ao: [f32; 4],
    /// Steps, pixels per side of one raw sample, then unused.
    pub ao_steps: [f32; 4],
    /// The unit way to the sun in view space, the march's length.
    pub sun: [f32; 4],
    /// Thickness, intensity, steps, unused.
    pub contact: [f32; 4],
}

impl ScreenConstants {
    /// For a pane of `size` pixels seen by `camera`, with `env`'s values.
    pub fn new(env: &Environment, camera: &Camera, size: (usize, usize)) -> ScreenConstants {
        let space = ScreenSpace::new(&camera.projection(size.0 as f32 / size.1 as f32), size);
        let s = env.sun_dir;
        let sun = camera.view().transform(Vec4::new(s.x, s.y, s.z, 0.0)).xyz().normalize();
        let (a, c) = (env.ao, env.contact);
        ScreenConstants {
            p0: space.p0,
            p1: space.p1,
            p2: space.p2,
            ao: [a.radius, a.thickness, a.intensity, a.slices as f32],
            ao_steps: [a.steps as f32, a.scale() as f32, 0.0, 0.0],
            sun: [sun.x, sun.y, sun.z, c.length],
            contact: [c.thickness, c.intensity, c.steps as f32, 0.0],
        }
    }
}

/// What a pane's passes draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Passes {
    pub ao: bool,
    pub contact: bool,
    /// The `contact` view: contact into the occlusion's picture, not the mask.
    pub contact_view: bool,
    /// Contact shadows skip `shadow off` surfaces: which ones are drawn first (`ps_casters`).
    pub casters: bool,
}

/// The passes a pane in `view` draws: what `env` turns on in the lit view
/// (contact shadows only with the sun's zones, `sun_zones`), or the debug view's own.
pub fn screen_passes(scene: &Scene, view: View, sun_zones: bool) -> Passes {
    let env = &scene.env;
    let mut passes = match view {
        View::Lit => Passes { ao: env.ao.drawn(), contact: env.contact.drawn() && sun_zones, ..Passes::default() },
        View::Ao => Passes { ao: true, ..Passes::default() },
        View::Contact => Passes { contact: true, contact_view: true, ..Passes::default() },
        _ => Passes::default(),
    };
    passes.casters = passes.contact && scene.has_unshadowed();
    passes
}
