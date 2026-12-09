//! Ambient occlusion and contact shadows on Vulkan: `gpu::ao`'s passes (the
//! same shaders, constants and pictures) in the order `gpu12/ao.rs` draws
//! them, each declared first (`gpu12::usage::passes::SCREEN_*`). The two R8
//! pictures live with the targets (`targets.rs`), made the first time they
//! draw and released with them. With the sun's shadow traced contact shadows
//! are not drawn: the rays test the triangles themselves.

use super::binds::{Constants, View};
use super::pipelines::Pso;
use super::record::Attach;
use super::VulkanRenderer;
use crate::camera::Camera;
use crate::gpu::ao::{Passes, ScreenConstants, CONSTANTS_SLOT};
use crate::gpu12::usage::passes;
use crate::scene::Environment;
use crate::sys::vulkan::*;

/// Where the passes read the depth and the unblurred occlusion, and where everything after reads the occlusion.
const DEPTH_SLOT: usize = 63;
const RAW_SLOT: usize = 64;
pub const AO_SLOT: usize = 65;

impl VulkanRenderer {
    /// Draws `screen`'s passes over the pane's `area` from the prepass's depth, seen
    /// by `camera` with `env`'s values (`masked`: the mask is this pane's); leaves
    /// the occlusion bound for the lit pass and the debug views.
    pub(super) fn screen_shadows(
        &mut self,
        (env, camera): (&Environment, &Camera),
        area: [u32; 4],
        screen: Passes,
        masked: bool,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        let (raw, ao) = self.targets.as_mut().expect("targets exist").ao(&mut self.gpu, &mut self.states)?;
        let constants = ScreenConstants::new(env, camera, (w as usize, h as usize));
        let at = self.ring.constants(&mut self.gpu, &constants)?;
        let t = self.targets_ref();
        let (depth, mask) = (t.depth, t.mask.filter(|_| masked));
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        self.binds.cbv(CONSTANTS_SLOT as usize, Some(Constants::ring(at)));
        self.binds.srv(DEPTH_SLOT, View::Image(depth.view, LAYOUT_DEPTH_READ_ONLY));
        self.binds.srv(AO_SLOT, View::None);
        let attach = |t: super::targets::Target| Attach { id: t.id, view: t.view, clear: None };
        if screen.ao {
            self.declare(passes::SCREEN_AO, false, masked)?;
            self.targets(Some(attach(raw)), None, false)?;
            self.viewport(x, y, w, h)?;
            self.pso(Pso::Ao)?;
            self.draw(3, 1, 0, 0)?;
            self.declare(passes::SCREEN_BLUR, false, masked)?;
            self.binds.srv(RAW_SLOT, read(raw.view));
            self.targets(Some(attach(ao)), None, false)?;
            self.viewport(x, y, w, h)?;
            self.pso(Pso::AoBlur)?;
            self.draw(3, 1, 0, 0)?;
            self.binds.srv(RAW_SLOT, View::None);
        }
        if screen.contact {
            let into_mask = mask.filter(|_| !screen.contact_view);
            let (decl, target, pso) = match into_mask {
                Some(m) => (passes::SCREEN_CONTACT, m, Pso::Contact),
                None => (passes::SCREEN_CONTACT_VIEW, ao, Pso::ContactView),
            };
            self.declare(decl, false, masked)?;
            self.targets(Some(attach(target)), None, false)?;
            self.viewport(x, y, w, h)?;
            self.pso(pso)?;
            self.draw(3, 1, 0, 0)?;
        }
        self.binds.srv(DEPTH_SLOT, View::None);
        self.binds.srv(AO_SLOT, read(ao.view));
        Ok(())
    }
}
