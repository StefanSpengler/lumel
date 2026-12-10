//! Every buffer and image the renderer made, how it was last used, and the
//! barriers a pass's declaration (`gpu12::usage`, shared as it is) needs.
//! Each [`Use`] maps to a pipeline stage, an access and, for images, a
//! layout; a declaration's barriers go out in one `vkCmdPipelineBarrier2`
//! (buffers through one global memory barrier, images one each). Storage
//! used twice in a row gets a barrier too: one dispatch finishes writing
//! before the next reads.
//!
//! An entry owns its resource and any extra views made on it (typed buffer
//! views, one depth view per layer); [`States::remove`] retires all of them
//! together, destroyed once the card is past every frame that could use them.

use super::context::{Buffer, Gpu, Image};
use crate::gpu12::usage::{ResourceId, Use};
use crate::sys::vulkan::*;

pub enum Resource {
    Buffer(Buffer),
    /// An image and its aspect (`ASPECT_COLOR` or `ASPECT_DEPTH`).
    Image(Image, u32),
}

struct Item {
    resource: Resource,
    views: Vec<(Kind, Handle)>,
    /// The last use; `None` for one made and not used yet.
    usage: Option<Use>,
}

/// The stage, access and image layout of a use (`depth`: a depth image).
pub fn access_of(usage: Use, depth: bool) -> (u64, u64, u32) {
    let shaders = STAGE2_VERTEX_SHADER | STAGE2_FRAGMENT_SHADER | STAGE2_COMPUTE_SHADER;
    let tests = STAGE2_EARLY_FRAGMENT_TESTS | STAGE2_LATE_FRAGMENT_TESTS;
    match usage {
        // A pixel-only read takes every shader stage here, as a plain read does: the same layout and
        // access, so going from one to the other is a barrier that changes nothing (harmless).
        Use::ShaderRead | Use::PixelRead if depth => (shaders, ACCESS2_SHADER_READ, LAYOUT_DEPTH_READ_ONLY),
        Use::ShaderRead | Use::PixelRead => (shaders, ACCESS2_SHADER_READ, LAYOUT_SHADER_READ_ONLY),
        Use::ColorTarget => (
            STAGE2_COLOR_ATTACHMENT_OUTPUT,
            ACCESS2_COLOR_ATTACHMENT_READ | ACCESS2_COLOR_ATTACHMENT_WRITE,
            LAYOUT_COLOR_ATTACHMENT,
        ),
        Use::DepthWrite => {
            (tests, ACCESS2_DEPTH_ATTACHMENT_READ | ACCESS2_DEPTH_ATTACHMENT_WRITE, LAYOUT_DEPTH_ATTACHMENT)
        }
        Use::DepthRead => {
            (tests | shaders, ACCESS2_DEPTH_ATTACHMENT_READ | ACCESS2_SHADER_READ, LAYOUT_DEPTH_READ_ONLY)
        }
        Use::Storage => {
            (STAGE2_COMPUTE_SHADER | STAGE2_FRAGMENT_SHADER, ACCESS2_SHADER_READ | ACCESS2_SHADER_WRITE, LAYOUT_GENERAL)
        }
        Use::CopySource => (STAGE2_TRANSFER, ACCESS2_TRANSFER_READ, LAYOUT_TRANSFER_SRC),
        Use::CopyTarget => (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE, LAYOUT_TRANSFER_DST),
        Use::Present => (STAGE2_NONE, ACCESS2_NONE, LAYOUT_PRESENT_SRC),
        Use::AccelStructure => (
            STAGE2_ACCELERATION_STRUCTURE_BUILD | STAGE2_COMPUTE_SHADER,
            ACCESS2_ACCELERATION_STRUCTURE_READ | ACCESS2_ACCELERATION_STRUCTURE_WRITE,
            LAYOUT_GENERAL,
        ),
        Use::Vertices => (STAGE2_VERTEX_INPUT, ACCESS2_VERTEX_ATTRIBUTE_READ, LAYOUT_GENERAL),
        Use::Indirect => (STAGE2_DRAW_INDIRECT, ACCESS2_INDIRECT_COMMAND_READ, LAYOUT_GENERAL),
    }
}

/// True when a use writes (and so must finish before anything after it).
fn writes(usage: Use) -> bool {
    matches!(usage, Use::ColorTarget | Use::DepthWrite | Use::Storage | Use::CopyTarget | Use::AccelStructure)
}

/// Whether going from `before` to `usage` needs a barrier: not for a read after a read. A
/// write after a write does, attachments too: two rendering instances writing one target
/// are ordered only by a dependency (the same layout, write then read or write).
fn needs_barrier(before: Option<Use>, usage: Use) -> bool {
    !(before == Some(usage) && !writes(usage))
}

#[derive(Default)]
pub struct States {
    items: Vec<Option<Item>>,
    free: Vec<u32>,
}

impl States {
    fn add(&mut self, resource: Resource) -> ResourceId {
        let item = Some(Item { resource, views: Vec::new(), usage: None });
        match self.free.pop() {
            Some(i) => {
                self.items[i as usize] = item;
                ResourceId(i)
            }
            None => {
                self.items.push(item);
                ResourceId(self.items.len() as u32 - 1)
            }
        }
    }

    pub fn add_buffer(&mut self, b: Buffer) -> ResourceId {
        self.add(Resource::Buffer(b))
    }

    pub fn add_image(&mut self, i: Image, aspect: u32) -> ResourceId {
        self.add(Resource::Image(i, aspect))
    }

    /// Gives entry `id` a view of its own, destroyed with it.
    pub fn own(&mut self, id: ResourceId, kind: Kind, view: Handle) {
        self.item_mut(id).views.push((kind, view));
    }

    fn item(&self, id: ResourceId) -> &Item {
        self.items[id.0 as usize].as_ref().expect("a live resource")
    }

    fn item_mut(&mut self, id: ResourceId) -> &mut Item {
        self.items[id.0 as usize].as_mut().expect("a live resource")
    }

    pub fn buffer(&self, id: ResourceId) -> &Buffer {
        match &self.item(id).resource {
            Resource::Buffer(b) => b,
            Resource::Image(..) => panic!("resource {id:?} is an image"),
        }
    }

    pub fn image(&self, id: ResourceId) -> &Image {
        match &self.item(id).resource {
            Resource::Image(i, _) => i,
            Resource::Buffer(_) => panic!("resource {id:?} is a buffer"),
        }
    }

    /// Takes the resource out; it and its views are destroyed once the card is past this frame.
    pub fn remove(&mut self, id: ResourceId, gpu: &mut Gpu) {
        if let Some(item) = self.items[id.0 as usize].take() {
            for (kind, h) in item.views {
                gpu.retire(kind, h);
            }
            match item.resource {
                Resource::Buffer(b) => gpu.retire_buffer(b),
                Resource::Image(i, _) => gpu.retire_image(i),
            }
            self.free.push(id.0);
        }
    }

    /// Every resource out (the renderer is going).
    pub fn remove_all(&mut self, gpu: &mut Gpu) {
        for i in 0..self.items.len() {
            self.remove(ResourceId(i as u32), gpu);
        }
    }

    /// How many resources are alive (a test watches it stay flat).
    pub fn live(&self) -> usize {
        self.items.iter().flatten().count()
    }

    /// Records the barriers that make every resource of `accesses` ready for its use.
    pub fn need(&mut self, gpu: &mut Gpu, accesses: &[(ResourceId, Use)]) -> Result<(), String> {
        let mut global = MemoryBarrier2::new((0, 0), (0, 0));
        let mut images: Vec<ImageMemoryBarrier2> = Vec::new();
        for &(id, usage) in accesses {
            let item = self.items[id.0 as usize].as_mut().expect("a live resource");
            let (image, depth) = match &item.resource {
                Resource::Image(i, aspect) => (Some((i.handle, *aspect)), *aspect == ASPECT_DEPTH),
                Resource::Buffer(_) => (None, false),
            };
            let to = access_of(usage, depth);
            let before = item.usage;
            if !needs_barrier(before, usage) {
                continue;
            }
            item.usage = Some(usage);
            let from = before.map(|u| access_of(u, depth));
            let (src_stage, src_access, old) = from.unwrap_or((STAGE2_NONE, ACCESS2_NONE, LAYOUT_UNDEFINED));
            match image {
                Some((handle, aspect)) => {
                    let layouts = (old, to.2);
                    images.push(ImageMemoryBarrier2::new(
                        handle,
                        aspect,
                        layouts,
                        (src_stage, src_access),
                        (to.0, to.1),
                    ));
                }
                None if before.is_some() => {
                    global.src_stage |= src_stage;
                    global.src_access |= src_access;
                    global.dst_stage |= to.0;
                    global.dst_access |= to.1;
                }
                None => {}
            }
        }
        let memory = if global.dst_stage != 0 { std::slice::from_ref(&global) } else { &[] };
        if memory.is_empty() && images.is_empty() {
            return Ok(());
        }
        gpu.barrier(memory, &images)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_drawn_into_twice_in_a_row_gets_a_barrier_and_a_read_twice_does_not() {
        use Use::*;
        for u in [ColorTarget, DepthWrite, Storage] {
            assert!(needs_barrier(Some(u), u), "{u:?} twice");
            let (stage, access, layout) = access_of(u, u == DepthWrite);
            assert!(
                stage != 0
                    && access
                        & (ACCESS2_COLOR_ATTACHMENT_WRITE | ACCESS2_DEPTH_ATTACHMENT_WRITE | ACCESS2_SHADER_WRITE)
                        != 0
            );
            assert_eq!(layout, access_of(u, u == DepthWrite).2);
        }
        let (_, access, _) = access_of(ColorTarget, false);
        assert!(access & ACCESS2_COLOR_ATTACHMENT_READ != 0, "blending reads what an earlier instance wrote");
        assert!(!needs_barrier(Some(ShaderRead), ShaderRead));
        assert!(needs_barrier(None, ColorTarget));
    }

    #[test]
    fn every_use_maps_to_a_stage_and_writes_have_write_access() {
        use Use::*;
        for u in [
            ShaderRead,
            PixelRead,
            ColorTarget,
            DepthWrite,
            DepthRead,
            Storage,
            CopySource,
            CopyTarget,
            AccelStructure,
            Vertices,
            Indirect,
        ] {
            let (stage, access, _) = access_of(u, false);
            assert!(stage != 0 && access != 0, "{u:?}");
            let write_bits = ACCESS2_SHADER_WRITE
                | ACCESS2_COLOR_ATTACHMENT_WRITE
                | ACCESS2_DEPTH_ATTACHMENT_WRITE
                | ACCESS2_TRANSFER_WRITE
                | ACCESS2_ACCELERATION_STRUCTURE_WRITE;
            assert_eq!(access & write_bits != 0, writes(u), "{u:?}");
        }
        // A depth image read by shaders stays in the read-only depth layout, so it can stay attached.
        assert_eq!(access_of(ShaderRead, true).2, access_of(DepthRead, true).2);
    }
}
