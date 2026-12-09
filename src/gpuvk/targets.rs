//! The images a frame is drawn into, as `gpu12/targets.rs` has them: the
//! scene's light (RGBA16F), its display colors (RGBA8), its depth (D32, also
//! sampled by the particles and the traced shadow), the sun's shadow mask
//! (R8, with the prepass; also storage for the traced shadow) and the output
//! (RGBA8). All are in the state table, so each pass's declaration moves
//! them between layouts. Made again on resize; the old ones are retired.

use super::context::Gpu;
use super::pipelines::{COLOR_FORMAT, DEPTH_FORMAT, LIGHT_FORMAT, MASK_FORMAT};
use super::states::States;
use crate::gpu12::usage::ResourceId;
use crate::sys::vulkan::*;

/// An image the passes draw into and read: its entry and its one view.
#[derive(Clone, Copy)]
pub struct Target {
    pub id: ResourceId,
    pub view: Handle,
}

pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub light: Target,
    pub colors: Target,
    pub depth: Target,
    pub output: Target,
    /// The sun's share per pixel, made the first time the prepass runs.
    pub mask: Option<Target>,
    /// Ambient occlusion before and after its blur (R8, `ao.rs`), made the first time it draws.
    pub ao: Option<(Target, Target)>,
}

pub(super) fn image(
    gpu: &mut Gpu,
    s: &mut States,
    (w, h): (u32, u32),
    format: u32,
    usage: u32,
) -> Result<Target, String> {
    let depth = format == DEPTH_FORMAT;
    let info = ImageCreateInfo::new_2d(format, (w, h), 1, usage);
    let aspect = if depth { ASPECT_DEPTH } else { ASPECT_COLOR };
    let image = gpu.image(&info, VIEW_TYPE_2D, aspect)?;
    let view = image.view;
    Ok(Target { id: s.add_image(image, aspect), view })
}

impl Targets {
    /// Every target at `width` x `height`; on an error what was made is retired.
    pub fn new(gpu: &mut Gpu, s: &mut States, (width, height): (u32, u32)) -> Result<Targets, String> {
        let size = (width, height);
        let read = IMAGE_SAMPLED | IMAGE_TRANSFER_SRC;
        let specs = [
            (DEPTH_FORMAT, IMAGE_DEPTH_ATTACHMENT | read),
            (LIGHT_FORMAT, IMAGE_COLOR_ATTACHMENT | read),
            (COLOR_FORMAT, IMAGE_COLOR_ATTACHMENT | read),
            (COLOR_FORMAT, IMAGE_COLOR_ATTACHMENT | read),
        ];
        let mut made = Vec::with_capacity(specs.len());
        for (format, usage) in specs {
            match image(gpu, s, size, format, usage) {
                Ok(t) => made.push(t),
                Err(e) => {
                    made.into_iter().for_each(|t: Target| s.remove(t.id, gpu));
                    return Err(e);
                }
            }
        }
        Ok(Targets {
            width,
            height,
            depth: made[0],
            light: made[1],
            colors: made[2],
            output: made[3],
            mask: None,
            ao: None,
        })
    }

    /// Ambient occlusion's two pictures, made at this size if they aren't yet.
    pub fn ao(&mut self, gpu: &mut Gpu, s: &mut States) -> Result<(Target, Target), String> {
        if self.ao.is_none() {
            let size = (self.width, self.height);
            let usage = IMAGE_COLOR_ATTACHMENT | IMAGE_SAMPLED | IMAGE_TRANSFER_SRC;
            let raw = image(gpu, s, size, MASK_FORMAT, usage)?;
            let blurred = image(gpu, s, size, MASK_FORMAT, usage).inspect_err(|_| s.remove(raw.id, gpu))?;
            self.ao = Some((raw, blurred));
        }
        Ok(self.ao.expect("made above"))
    }

    /// The mask, made at this size if it isn't yet: drawn by the shadow mask pass, or
    /// written as storage by the traced one.
    pub fn mask(&mut self, gpu: &mut Gpu, s: &mut States) -> Result<Target, String> {
        if self.mask.is_none() {
            let usage = IMAGE_COLOR_ATTACHMENT | IMAGE_STORAGE | IMAGE_SAMPLED | IMAGE_TRANSFER_SRC;
            self.mask = Some(image(gpu, s, (self.width, self.height), MASK_FORMAT, usage)?);
        }
        Ok(self.mask.expect("made above"))
    }

    /// Retires every target.
    pub fn release(self, s: &mut States, gpu: &mut Gpu) {
        let ao = self.ao.into_iter().flat_map(|(raw, ao)| [raw, ao]);
        for t in [self.depth, self.light, self.colors, self.output].into_iter().chain(self.mask).chain(ao) {
            s.remove(t.id, gpu);
        }
    }
}
