//! What the traced sun shadow reads to alpha-test a cutout (`cut_keeps` in
//! `ray_shadows.hlsl`), as `gpu12/ray_cutout.rs` makes it and from the same
//! plan (`CutPlan`: which meshes, where each one's triangles start, their
//! corners): every triangle of each mesh a cutout object wears as six float4s
//! in a typed buffer (t98). A cutout's instance gets the force-non-opaque flag
//! and its mesh's first triangle as its shader binding table record offset
//! (what the shader's `CandidateInstanceContributionToHitGroupIndex` reads);
//! every other instance stays opaque and costs nothing more. The buffer is
//! made again, whole, only when the list of cut meshes or one of their
//! revisions changes, and a scene without a cutout makes none.

use super::buffers::{Shape, Typed};
use super::images::upload_buffer;
use super::VulkanRenderer;
use crate::gpu12::ray_cutout::CutPlan;
use crate::gpu12::usage::Use;
use crate::scene::Scene;
use crate::sys::vulkan::*;

/// The register `ray_shadows.hlsl` reads the corners at.
pub const SLOT: usize = crate::gpu12::ray_cutout::SLOT as usize;

#[derive(Default)]
pub struct RayCuts {
    pub plan: CutPlan,
    pub buffer: Option<Typed>,
    /// Times the buffer was made and sent (a check counts them).
    made: usize,
}

impl VulkanRenderer {
    /// How many times the traced shadow's cutout corners were made and sent to the
    /// card (only when the cut meshes change; a check counts them).
    pub fn ray_cut_uploads(&self) -> usize {
        self.cuts.made
    }

    /// Makes the corners buffer again if `scene`'s cut meshes changed, and leaves it ready
    /// for the trace to read (outside rendering: the copy and its barrier come first).
    pub(super) fn sync_ray_cuts(&mut self, scene: &Scene) -> Result<(), String> {
        if let Some(data) = self.cuts.plan.update(scene) {
            if let Some(old) = self.cuts.buffer.take() {
                old.release(&mut self.states, &mut self.gpu);
            }
            if !data.is_empty() {
                // Failing from here forgets the plan, so the next frame works it out and sends again.
                let sent = self.send_corners(&data);
                self.cuts.buffer = Some(sent.inspect_err(|_| self.cuts.plan = CutPlan::default())?);
                self.cuts.made += 1;
            }
        }
        if let Some(b) = self.cuts.buffer {
            self.need(&[(b.id, Use::ShaderRead)])?;
        }
        Ok(())
    }

    /// A new typed buffer holding `data`, filled from a staging copy of its own.
    pub(super) fn send_corners(&mut self, data: &[[f32; 4]]) -> Result<Typed, String> {
        let shape = Shape {
            format: FORMAT_R32G32B32A32_SFLOAT,
            element: 16,
            count: data.len() as u64,
            write: false,
            draws: false,
        };
        let fresh = Typed::new(&mut self.gpu, &mut self.states, shape)?;
        let bytes = super::as_bytes(data);
        let copied = upload_buffer(&mut self.gpu, bytes, BUFFER_TRANSFER_SRC).and_then(|staging| {
            let done = self.need(&[(fresh.id, Use::CopyTarget)]).and_then(|_| {
                let to = self.states.buffer(fresh.id).handle;
                self.copy_buffer((to, 0), (staging.handle, 0), bytes.len() as u64)
            });
            self.gpu.retire_buffer(staging);
            done
        });
        match copied {
            Ok(()) => Ok(fresh),
            Err(e) => {
                fresh.release(&mut self.states, &mut self.gpu);
                Err(e)
            }
        }
    }
}
