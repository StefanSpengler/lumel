//! Ambient occlusion and contact shadows on Direct3D 12: `gpu::ao`'s passes
//! (the same shaders, constants and pictures), declared pass by pass
//! (`usage::passes::SCREEN_*`). The two R8 pictures live with the targets
//! (`targets.rs`), made the first time they draw and released with them.
//! With the sun's shadow traced (`ray_shadows.rs`) contact shadows are not
//! drawn: the rays test the triangles themselves, small ones included.

use super::frame::PaneInstances;
use super::pipelines::Pso;
use super::usage::passes;
use super::D3d12Renderer;
use crate::camera::Camera;
use crate::gpu::ao::{Passes, ScreenConstants, CONSTANTS_SLOT};
use crate::scene::Environment;

/// Where the passes read the depth and the unblurred occlusion, and where everything after reads the occlusion.
const DEPTH_SLOT: usize = 63;
const RAW_SLOT: usize = 64;
pub const AO_SLOT: usize = 65;

impl D3d12Renderer {
    /// Draws `passes` over the pane's `area` from the prepass's depth, seen
    /// by `camera` with `env`'s values (`masked`: the mask is this pane's);
    /// leaves the occlusion bound for the lit pass and the debug views.
    pub(super) fn screen_shadows(
        &mut self,
        (env, camera): (&Environment, &Camera),
        area: [u32; 4],
        screen: Passes,
        (masked, instances): (bool, &PaneInstances),
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.targets.as_mut().expect("targets exist").ao(&self.device, &mut self.states, &mut self.descriptors)?;
        let mut constants = ScreenConstants::new(env, camera, (w as usize, h as usize));
        constants.contact[3] = screen.casters as u32 as f32;
        let at = self.ring.constants(&self.device, &mut self.frames, &constants)?;
        let t = self.targets();
        let (raw, ao) = t.ao.as_ref().map(|(r, a)| ((r.draw, r.read), (a.draw, a.read))).expect("made above");
        let (depth, mask) = (t.depth.read, t.mask.as_ref().map(|m| m.draw));
        self.frames.list.graphics_constants(CONSTANTS_SLOT, at);
        self.binds.srv(&self.descriptors, DEPTH_SLOT, Some(depth));
        self.binds.srv(&self.descriptors, AO_SLOT, None);
        self.frames.list.viewport(x, y, w, h);
        if screen.ao {
            self.declare(passes::SCREEN_AO, false, masked);
            // The raw picture is a block of samples per `scale` pixels: its viewport is that much smaller.
            let scale = env.ao.scale() as u32;
            self.frames.list.viewport(x, y, w.div_ceil(scale), h.div_ceil(scale));
            self.frames.list.render_targets(&[raw.0], None);
            self.flush()?;
            self.pso(Pso::Ao)?;
            self.frames.list.draw(3, 1, 0, 0);
            self.frames.list.viewport(x, y, w, h);
            self.declare(passes::SCREEN_BLUR, false, masked);
            self.binds.srv(&self.descriptors, RAW_SLOT, Some(raw.1));
            self.frames.list.render_targets(&[ao.0], None);
            self.flush()?;
            self.pso(Pso::AoBlur)?;
            self.frames.list.draw(3, 1, 0, 0);
            self.binds.srv(&self.descriptors, RAW_SLOT, None);
        }
        if screen.casters {
            // Which surfaces cast, into the raw occlusion's picture (the blur is done with it).
            self.declare(passes::SCREEN_CASTERS, false, masked);
            let read_only = self.targets().depth_read_only;
            self.frames.list.render_targets(&[raw.0], Some(read_only));
            self.frames.list.clear_target(raw.0, [1.0; 4]);
            self.flush()?;
            self.pso(Pso::Casters)?;
            self.instances.unshadowed().iter().for_each(|b| self.draw_batch(instances, b));
            self.binds.srv(&self.descriptors, RAW_SLOT, Some(raw.1));
        }
        if screen.contact {
            let into_mask = mask.filter(|_| masked && !screen.contact_view);
            let (decl, target, pso) = match (into_mask, screen.casters) {
                (Some(m), false) => (passes::SCREEN_CONTACT, m, Pso::Contact),
                (Some(m), true) => (passes::SCREEN_CONTACT_CASTS, m, Pso::Contact),
                (None, false) => (passes::SCREEN_CONTACT_VIEW, ao.0, Pso::ContactView),
                (None, true) => (passes::SCREEN_CONTACT_VIEW_CASTS, ao.0, Pso::ContactView),
            };
            self.declare(decl, false, masked);
            self.frames.list.render_targets(&[target], None);
            self.flush()?;
            self.pso(pso)?;
            self.frames.list.draw(3, 1, 0, 0);
        }
        self.binds.srv(&self.descriptors, RAW_SLOT, None);
        self.binds.srv(&self.descriptors, DEPTH_SLOT, None);
        self.binds.srv(&self.descriptors, AO_SLOT, Some(ao.1));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::screen_space::ScreenSpace;
    use crate::render::{ao, contact, RenderSettings, View};
    use crate::scene::{Ao, Contact};

    /// The card's pictures are the CPU's math (`render::ao`, `render::contact`)
    /// run on the card's own depth, to 3 levels at every drawn pixel. Against
    /// the CPU's whole frame they differ a little more (`tests/ao.rs`): the
    /// two rasterizers' depths differ by up to ~100 float steps on far, steep
    /// surfaces, which tips a few sectors at the edges of walls.
    #[test]
    fn the_cards_pictures_are_the_cpus_math_on_the_cards_depth() {
        // Its Direct3D 12 devices must not be made beside the Vulkan tests' (the driver hangs).
        let _apart = crate::gpuvk::tests::apart(true);
        let (file, _) = crate::scene_file::read("scenes/showcase.scene").unwrap();
        let mut scene = file.build(std::path::Path::new("scenes")).unwrap();
        scene.env.ao = Ao { on: true, ..Ao::default() };
        scene.env.contact = Contact { on: true, ..Contact::default() };
        let camera = file.start_camera();
        let (w, h) = (320, 180);
        let space = ScreenSpace::new(&camera.projection(w as f32 / h as f32), (w, h));
        let s = scene.env.sun_dir;
        let sun = camera.view().transform(crate::math::Vec4::new(s.x, s.y, s.z, 0.0)).xyz().normalize();
        for (view, resolution) in [(View::Ao, 1), (View::Ao, 2), (View::Contact, 1)] {
            scene.env.ao.resolution = resolution;
            let settings = RenderSettings { view, threads: 4, ..RenderSettings::default() };
            let Ok(mut gpu) = D3d12Renderer::headless(w, h, settings, false) else { return };
            gpu.render(&scene, &camera, 1.0).unwrap();
            let pixels = gpu.pixels().unwrap();
            let (_, depth) = gpu.mask_and_depth().unwrap();
            let depth: Vec<f32> = depth.iter().map(|&d| if d >= 1.0 { f32::INFINITY } else { d }).collect();
            let at = |i: usize| (i % w, i / w);
            let expected: Vec<u8> = match view {
                View::Ao => {
                    let scale = scene.env.ao.scale();
                    let (rw, rh) = ao::raw_size(&space, scale);
                    let raw: Vec<u8> = (0..rw * rh)
                        .map(|i| {
                            let (x, y) = (i % rw, i / rw);
                            ao::to_byte(ao::raw(&space, &depth, (x * scale, y * scale), (x, y), &scene.env.ao))
                        })
                        .collect();
                    (0..w * h).map(|i| ao::to_byte(ao::blur(&space, &depth, (&raw, scale), at(i), 1.0))).collect()
                }
                _ => (0..w * h)
                    .map(|i| ao::to_byte(contact::share(&space, (&depth, None), at(i), &scene.env.contact, sun)))
                    .collect(),
            };
            let drawn = (0..w * h).filter(|&i| depth[i].is_finite());
            let off = drawn.filter(|&i| ((pixels[i] & 255) as i32 - expected[i] as i32).abs() > 3).count();
            assert_eq!(
                off, 0,
                "{view:?} at {resolution}: {off} drawn pixels differ from the CPU's math on the card's depth"
            );
        }
    }
}
