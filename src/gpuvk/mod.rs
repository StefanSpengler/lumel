//! The Vulkan renderer, a third backend beside `gpu` (Direct3D 11) and
//! `gpu12` (Direct3D 12), written against `vulkan-1.dll` through the
//! hand-written bindings in `sys::vulkan`. The end state: Direct3D 12 and
//! Vulkan side by side, the faster one picked per card, and Linux later
//! (only the loader, the surface and the window are Windows-specific).
//!
//! It follows `gpu12`'s shape on purpose and shares its CPU side and its
//! pass declarations (`gpu12::usage`): the same frame, the same shaders
//! (`gpu/shaders.hlsl` and `gpu12/ray_shadows.hlsl`, compiled to SPIR-V by
//! dxc: `spirv.rs`), the same pictures. Frames in flight with one timeline
//! semaphore, an upload ring, barriers from each pass's declaration,
//! descriptor sets written from what each pipeline's shaders bind, and
//! acceleration structures built and compacted the same way. Not here yet,
//! as on Direct3D 12: the boxes overlay, UI, text and the
//! normals/roughness/motion views; they answer with an error naming what is
//! missing.
//!
//! # Files
//!
//! - `mod.rs`: VulkanRenderer: making it, the public calls, reading pixels
//! - `frame.rs`: one frame and one pane, pass by pass
//! - `record.rs`: recording: targets (dynamic rendering), viewport, pipeline, draws
//! - `binds.rs`: what each register holds, descriptor sets made of it
//! - `states.rs`: the resource table, each resource's last use, barriers from the declarations
//! - `pipelines.rs`: every pass's pipeline, set layouts from reflection
//! - `spirv.rs`, `reflect.rs`: compiling the shaders with dxc (cached), reading their bindings
//! - `shadows.rs`, `sky.rs`, `passes.rs`, `bloom.rs`, `ao.rs`, `cutout.rs`, `taa.rs`, `dof.rs`: the
//!   passes, as `gpu12`'s (`ray_cutout.rs`: the traced shadow's alpha test)
//! - `objects.rs`, `culling.rs`, `buffers.rs`: object rows, culling on the card, typed buffers
//! - `meshes.rs`, `images.rs`, `tables.rs`, `targets.rs`: what the passes read and draw into
//! - `accel.rs`, `ray_shadows.rs`: acceleration structures, the traced sun shadow
//! - `timer.rs`: pass times from timestamps
//! - `probe.rs`: which card, and what it can do (ray queries, descriptor indexing, ...)
//! - `context.rs`: Gpu: instance, device, queue, buffers and images
//! - `memory.rs`: big blocks of device memory cut into pieces
//! - `frames.rs`: frames in flight, the timeline, the retire list
//! - `ring.rs`: the upload ring
//! - `swapchain.rs`: presenting to a window (a hidden one for checks)
//! - `fog.rs`: the fog's light volume (two compute passes, as `gpu12/fog.rs`)
//! - `bounce.rs`, `bounce_rays.rs`: bounce light's probes (traced by ray queries or on the processor), their tiles and the lit lookup
//! - `tests.rs`, `pictures.rs`, `pictures_screen.rs`, `pictures_fog.rs`, `rays.rs`, `leaks.rs`: tests on the card
//!   (device, ring and swap chain; pictures against Direct3D 11 and 12; what Vulkan took over
//!   later, against Direct3D 12, and what it costs; the traced shadow against Direct3D 12 and
//!   the CPU; leak cycles, each in a process of its own)

pub mod accel;
mod ao;
mod binds;
mod bloom;
mod bounce;
mod bounce_rays;
mod buffers;
pub mod context;
mod culling;
mod cutout;
mod dof;
mod fog;
mod frame;
pub mod frames;
mod images;
#[cfg(test)]
mod leaks;
pub mod memory;
mod meshes;
mod objects;
mod passes;
#[cfg(test)]
mod pictures;
#[cfg(test)]
mod pictures_bounce;
#[cfg(test)]
mod pictures_cutout;
#[cfg(test)]
mod pictures_fog;
#[cfg(test)]
mod pictures_lens;
#[cfg(test)]
mod pictures_screen;
mod pipelines;
pub mod probe;
mod ray_cutout;
mod ray_shadows;
#[cfg(test)]
mod rays;
mod record;
pub mod reflect;
pub mod ring;
mod shadows;
mod sky;
pub mod spirv;
mod states;
pub mod swapchain;
mod taa;
mod tables;
mod targets;
#[cfg(test)]
mod tests;
mod timer;

pub use context::{Buffer, Gpu, GpuOptions, Image};

use crate::gpu::instances::Instances;
use crate::gpu12::ray_shadows::RayConstants;
use crate::gpu12::usage::Use;
use crate::render::{FrameStats, Pane, PassTimes, RenderSettings};
use crate::scene::Scene;
use crate::sys::vulkan::{Handle, KINDS};
use binds::Binds;
use pipelines::Pipelines;
use record::Recording;
use ring::Ring;
use states::States;
use targets::Targets;

/// The bytes of a slice of plain values, for uploading.
pub(crate) fn as_bytes<T: Copy>(values: &[T]) -> &[u8] {
    // SAFETY: plain values; the slice covers exactly their bytes.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) }
}

/// Counts that must stay flat once a scene has been drawn (the leak tests read them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Live Vulkan objects by kind (`sys::vulkan::Kind`), retired ones included.
    pub live: [isize; KINDS],
    pub resources: usize,
    pub retired: usize,
    pub ring_bytes: u64,
    pub descriptor_pools: usize,
    pub structures: usize,
    /// Memory blocks and pieces the allocator holds.
    pub blocks: usize,
    pub pieces: usize,
}

pub struct VulkanRenderer {
    pub settings: RenderSettings,
    ring: Ring,
    binds: Binds,
    states: States,
    pipes: Pipelines,
    rec: Recording,
    targets: Option<Targets>,
    readback: Option<(Buffer, (u32, u32))>,
    meshes: meshes::Meshes,
    images: images::Images,
    tables: Option<tables::Tables>,
    sky: Option<sky::Sky>,
    instances: Instances,
    lights: crate::gpu::lights::ViewLights,
    sun: Option<shadows::SunMaps>,
    kept: crate::render::zone_keep::Kept,
    spots: Option<shadows::SpotMaps>,
    meter: Option<passes::Meter>,
    store: objects::Store,
    culled: culling::CardCulling,
    bloom: Option<bloom::Bloom>,
    /// Uploaded grade tables, the last used at the end (`render::grade::KEEP` of them).
    grades: Vec<(crate::render::grade::Grade, Buffer, Handle)>,
    meter_last: [Option<i64>; crate::gpu::tone::MAX_METERS],
    particles: Option<passes::Particles>,
    see_order: Vec<crate::render::translucent::Translucent>,
    sprites: crate::render::particles::Prepared,
    timer: timer::Timer,
    accel: Option<accel::Accel>,
    /// What the traced shadow alpha-tests cutouts with (`ray_cutout.rs`).
    cuts: ray_cutout::RayCuts,
    /// Per pane: the temporal history and its targets (`taa.rs`).
    taa: Vec<taa::PaneTaa>,
    /// The fog's light volume (`fog.rs`), made the first time a view builds one.
    fog: fog::Fog,
    /// Bounce light's probes and the volume the lit shading reads (`bounce.rs`).
    bounce: bounce::Bounce,
    /// How many times the sun's zone maps were made (a leak and churn check).
    sun_maps_made: u32,
    /// Depth of field's half-resolution targets (`dof.rs`).
    dof: Option<dof::DofTargets>,
    last_rays: Option<RayConstants>,
    /// `--ray-shadows`: trace whatever the scene says (`set_ray_traced_shadows`).
    force_rays: bool,
    /// Whether the last frame traced the sun's shadow (the window's title says so).
    pub traced: bool,
    cull: bool,
    /// 64 KB of zeros, shown by every constant buffer register a pass didn't set (`binds.rs`).
    zeros: Option<Buffer>,
    /// The window's swap chain, when drawing into one (`for_window`), and frames shown.
    window: Option<swapchain::Swapchain>,
    presents: u32,
    /// Last: everything above hands its objects back to it when the renderer goes.
    gpu: Gpu,
}

impl VulkanRenderer {
    /// A renderer whose frames stay on the card until [`VulkanRenderer::pixels`] reads them.
    /// An error where there is no Vulkan 1.3 device with what it needs, or no dxc to
    /// compile the shaders with (`LUMEL_DXC`) and no compiled ones (`LUMEL_SPIRV`).
    pub fn headless(width: usize, height: usize, settings: RenderSettings) -> Result<Self, String> {
        Self::headless_with(width, height, settings, false)
    }

    /// [`VulkanRenderer::headless`], with `manual_depth_filter` forcing the path a card takes
    /// when it can't filter 32-bit float images (bounce light's distance tiles blended by hand
    /// in the shaders). Cards that can't filter them take it on their own.
    pub fn headless_with(
        width: usize,
        height: usize,
        settings: RenderSettings,
        manual_depth_filter: bool,
    ) -> Result<Self, String> {
        assert!(width > 0 && height > 0, "the picture needs at least one pixel");
        spirv::prepare(&pipelines::ENTRIES)?;
        let validation = std::env::var_os("LUMEL_GPU_DEBUG").is_some();
        let mut gpu = Gpu::new(GpuOptions { validation })?;
        let mut ring = Ring::new(&mut gpu)?;
        let manual = manual_depth_filter || !gpu.filters_float32;
        let mut pipes = match Pipelines::new(&gpu, manual) {
            Ok(p) => p,
            Err(e) => {
                ring.release(&mut gpu);
                return Err(e);
            }
        };
        let timer = match timer::Timer::new(&gpu) {
            Ok(t) => t,
            Err(e) => {
                ring.release(&mut gpu);
                pipes.release(&mut gpu);
                return Err(e);
            }
        };
        let mut r = VulkanRenderer {
            settings,
            ring,
            binds: Binds::new(),
            states: States::default(),
            pipes,
            rec: Recording::default(),
            targets: None,
            readback: None,
            meshes: Default::default(),
            images: Default::default(),
            tables: None,
            sky: None,
            instances: Instances::default(),
            lights: Default::default(),
            sun: None,
            kept: Default::default(),
            spots: None,
            meter: None,
            store: Default::default(),
            culled: Default::default(),
            bloom: None,
            grades: Vec::new(),
            meter_last: [None; crate::gpu::tone::MAX_METERS],
            particles: None,
            see_order: Vec::new(),
            sprites: Default::default(),
            timer,
            accel: None,
            cuts: Default::default(),
            taa: Vec::new(),
            fog: Default::default(),
            // `LUMEL_BOUNCE_ON_PROCESSOR`: probes traced on the processor, so the command-line
            // pictures of every renderer come from the same numbers (as on Direct3D 12).
            bounce: bounce::Bounce::new(std::env::var_os("LUMEL_BOUNCE_ON_PROCESSOR").is_some()),
            sun_maps_made: 0,
            dof: None,
            last_rays: None,
            force_rays: false,
            traced: false,
            cull: true,
            zeros: None,
            window: None,
            presents: 0,
            gpu,
        };
        // From here a failure drops `r`, which hands back what was made.
        let zeros =
            images::upload_buffer(&mut r.gpu, &[0; ring::CONSTANT_RANGE as usize], crate::sys::vulkan::BUFFER_UNIFORM)?;
        r.binds.zeros = zeros.handle;
        r.zeros = Some(zeros);
        r.targets = Some(Targets::new(&mut r.gpu, &mut r.states, (width as u32, height as u32))?);
        r.tables = Some(tables::Tables::new(&mut r.gpu)?);
        r.sky = Some(sky::Sky::new(&mut r.gpu)?);
        Ok(r)
    }

    pub fn width(&self) -> usize {
        self.targets_ref().width as usize
    }

    pub fn height(&self) -> usize {
        self.targets_ref().height as usize
    }

    pub(super) fn targets_ref(&self) -> &Targets {
        self.targets.as_ref().expect("targets exist outside resize")
    }

    /// Whether the device filters 32-bit float images (else bounce light's shaders blend by hand).
    pub fn filters_float32_images(&self) -> bool {
        self.gpu.filters_float32
    }

    pub fn adapter(&self) -> &str {
        &self.gpu.probe.name
    }

    /// Always false: a software Vulkan device (lavapipe, SwiftShader) is never picked.
    pub fn software(&self) -> bool {
        false
    }

    pub fn set_culling(&mut self, on: bool) {
        self.cull = on;
    }

    pub fn times(&self) -> Option<PassTimes> {
        self.timer.last
    }

    /// Waits for the card to finish every frame; the last one's times.
    pub fn finish(&mut self) -> Result<Option<PassTimes>, String> {
        self.end_rendering();
        self.gpu.wait_idle()?;
        self.timer.collect(&self.gpu);
        Ok(self.timer.last)
    }

    pub fn take_average_times(&mut self) -> Option<PassTimes> {
        self.timer.take_average()
    }

    /// How many frames have been drawn: the newest one's number.
    pub fn frames_drawn(&self) -> u64 {
        self.timer.begun
    }

    /// Waits until the card has finished frame number `frame` (and older ones), so a timed
    /// run keeps at most one frame in flight. Every frame is sent when it ends.
    pub fn wait_for_frame(&mut self, frame: u64) -> Result<(), String> {
        if let Some(value) = self.timer.fence_of(frame) {
            self.gpu.frames.wait_for(&self.gpu.device, value)?;
        }
        self.timer.collect(&self.gpu);
        Ok(())
    }

    /// Each finished frame's whole time on the card since the last call: (frame number, ms).
    pub fn take_frame_times(&mut self) -> Vec<(u64, f32)> {
        self.timer.collect(&self.gpu);
        self.timer.take_done()
    }

    /// The first `bytes` of buffer `id`, copied out through a one-off readback buffer (checks, not frames). Waits.
    fn read_buffer(&mut self, id: crate::gpu12::usage::ResourceId, bytes: u64) -> Result<Vec<u8>, String> {
        if bytes == 0 {
            return Ok(Vec::new());
        }
        let back = self.gpu.buffer(bytes, crate::sys::vulkan::BUFFER_TRANSFER_DST, memory::Usage::Readback)?;
        self.need(&[(id, Use::CopySource)])?;
        let from = self.states.buffer(id).handle;
        use crate::sys::vulkan::*;
        let host = MemoryBarrier2::new((STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE), (STAGE2_HOST, ACCESS2_HOST_READ));
        let copied = (self.copy_buffer((back.handle, 0), (from, 0), bytes))
            .and_then(|_| self.gpu.barrier(&[host], &[]))
            .and_then(|_| self.gpu.wait_idle());
        if let Err(e) = copied {
            self.gpu.retire_buffer(back);
            return Err(e);
        }
        let mut out = vec![0u8; bytes as usize];
        // SAFETY: the mapped readback buffer holds `bytes` bytes the copy wrote (waited above).
        unsafe { std::ptr::copy_nonoverlapping(back.mapped(), out.as_mut_ptr(), out.len()) };
        self.gpu.free_buffer(back);
        Ok(out)
    }

    /// Validation layer messages (none without the layer, `LUMEL_GPU_DEBUG`).
    pub fn debug_messages(&self) -> Vec<String> {
        self.gpu.messages()
    }

    /// True when the validation layer watches this renderer.
    pub fn debug_layer(&self) -> bool {
        self.gpu.instance.validation()
    }

    pub fn render(&mut self, scene: &Scene, camera: &crate::camera::Camera, time: f32) -> Result<FrameStats, String> {
        self.render_panes(scene, &[Pane::full(*camera)], time)
    }

    /// The output's pixels, `0x00RRGGBB`, row by row from the top. Waits for the card.
    pub fn pixels(&mut self) -> Result<Vec<u32>, String> {
        let t = self.targets_ref();
        let (size, output) = ((t.width, t.height), t.output.id);
        if !matches!(&self.readback, Some((_, s)) if *s == size) {
            if let Some((old, _)) = self.readback.take() {
                self.gpu.retire_buffer(old);
            }
            let bytes = size.0 as u64 * size.1 as u64 * 4;
            let b = self.gpu.buffer(bytes, crate::sys::vulkan::BUFFER_TRANSFER_DST, memory::Usage::Readback)?;
            self.readback = Some((b, size));
        }
        let handle = self.readback.as_ref().expect("made above").0.handle;
        self.copy_image_out(output, handle)?;
        self.end_rendering();
        self.gpu.wait_idle()?;
        let b = &self.readback.as_ref().expect("made above").0;
        let n = size.0 as usize * size.1 as usize;
        // SAFETY: the mapped buffer holds `n` RGBA texels the copy wrote (waited above).
        let texels = unsafe { std::slice::from_raw_parts(b.mapped(), n * 4) };
        Ok(texels.chunks_exact(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect())
    }

    /// Changes the picture size.
    pub fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        let (w, h) = (width.max(1) as u32, height.max(1) as u32);
        if (w, h) == (self.targets_ref().width, self.targets_ref().height) {
            return Ok(());
        }
        self.end_rendering();
        // The new targets first: if they can't be made, the renderer keeps drawing at the old size.
        let fresh = Targets::new(&mut self.gpu, &mut self.states, (w, h))?;
        let old = self.targets.replace(fresh).expect("targets exist outside resize");
        old.release(&mut self.states, &mut self.gpu);
        self.resize_window()
    }

    /// The side of the sun's zone maps, in texels, once made.
    pub fn sun_map_size(&self) -> Option<usize> {
        self.sun.as_ref().map(|s| s.size as usize)
    }

    /// How many times the sun's zone maps have been made so far.
    pub fn sun_maps_made(&self) -> u32 {
        self.sun_maps_made
    }

    /// Whether the sun's zones have been made (traced frames make them only for see-through objects).
    pub fn has_sun_maps(&self) -> bool {
        self.sun.is_some()
    }

    /// What is alive on the card's side: flat after warm-up, or something leaks.
    pub fn usage(&self) -> Usage {
        let m = self.gpu.memory.usage();
        Usage {
            live: self.gpu.device.live(),
            resources: self.states.live(),
            retired: self.gpu.frames.retired(),
            ring_bytes: self.ring.part(),
            descriptor_pools: self.binds.pools(),
            structures: self.structures_alive(),
            blocks: m.blocks,
            pieces: m.pieces,
        }
    }

    /// Descriptor sets the last frame wrote.
    pub fn sets_last_frame(&self) -> usize {
        self.binds.sets_this_frame
    }

    /// Draws UI over the output: not on Vulkan yet, unless there is nothing to draw.
    pub fn draw_ui(&mut self, frame: &crate::ui::Frame, _glyphs: &mut crate::text::Glyphs) -> Result<(), String> {
        match frame.parts.is_empty() {
            true => Ok(()),
            false => Err("--vulkan doesn't draw UI yet; leave out --vulkan for scenes with UI".into()),
        }
    }

    /// Draws text over the output: not on Vulkan yet, unless there is none.
    pub fn draw_text(
        &mut self,
        _glyphs: &mut crate::text::Glyphs,
        items: &[crate::text::TextDraw],
    ) -> Result<(), String> {
        match items.is_empty() {
            true => Ok(()),
            false => Err("--vulkan doesn't draw text yet".into()),
        }
    }
}

impl Drop for VulkanRenderer {
    fn drop(&mut self) {
        // Everything is handed to the frames, destroyed once the card is done (the Gpu waits).
        self.end_rendering();
        self.release_passes();
        self.release_objects();
        self.release_culling();
        if let Some(b) = self.bloom.take() {
            b.release(&mut self.states, &mut self.gpu);
        }
        if let Some(s) = self.sun.take() {
            s.release(&mut self.states, &mut self.gpu);
        }
        if let Some(s) = self.spots.take() {
            self.states.remove(s.maps.id, &mut self.gpu);
        }
        if let Some(t) = self.targets.take() {
            t.release(&mut self.states, &mut self.gpu);
        }
        if let Some((b, _)) = self.readback.take() {
            self.gpu.retire_buffer(b);
        }
        if let Some(mut a) = self.accel.take() {
            a.release(&mut self.gpu);
        }
        if let Some(b) = self.cuts.buffer.take() {
            b.release(&mut self.states, &mut self.gpu);
        }
        self.release_fog();
        self.release_bounce();
        for pane in &mut self.taa {
            pane.release(&mut self.states, &mut self.gpu);
        }
        if let Some(d) = self.dof.take() {
            d.release(&mut self.states, &mut self.gpu);
        }
        self.meshes.release(&mut self.gpu);
        self.images.release(&mut self.gpu);
        if let Some(t) = self.tables.take() {
            t.release(&mut self.gpu);
        }
        if let Some(s) = self.sky.take() {
            s.release(&mut self.gpu);
        }
        self.timer.release(&mut self.gpu);
        self.binds.release(&mut self.gpu);
        self.pipes.release(&mut self.gpu);
        self.ring.release(&mut self.gpu);
        if let Some(z) = self.zeros.take() {
            self.gpu.retire_buffer(z);
        }
        if let Some(w) = self.window.take() {
            w.release(&mut self.gpu);
        }
        self.states.remove_all(&mut self.gpu);
    }
}

impl crate::gpu12::WindowCard for VulkanRenderer {
    fn wait_for_window(&self) {
        VulkanRenderer::wait_for_window(self)
    }
    fn present(&mut self, vsync: bool) -> Result<bool, String> {
        VulkanRenderer::present(self, vsync)
    }
    fn present_count(&self) -> Option<u32> {
        VulkanRenderer::present_count(self)
    }
    fn last_shown(&self) -> Option<(u32, i64)> {
        VulkanRenderer::last_shown(self)
    }
    fn times(&self) -> Option<PassTimes> {
        VulkanRenderer::times(self)
    }
    fn show_pixels(&mut self, _: &[u32], _: usize, _: usize) -> Result<(), String> {
        Err("--cpu shows its pictures through Direct3D 11; leave out --vulkan".into())
    }
    fn draws_ui(&self) -> bool {
        false
    }
    fn label(&self) -> String {
        let rays = if self.traced { ", ray shadows" } else { "" };
        format!("GPU {} | Vulkan{rays}", self.adapter())
    }
    unsafe fn attach_window(&mut self, hwnd: *mut std::ffi::c_void) -> Result<(), String> {
        unsafe { VulkanRenderer::attach_window(self, hwnd) }
    }
    fn release_window(&mut self) -> Result<(), String> {
        VulkanRenderer::release_window(self)
    }
}

impl crate::gpu12::Card for VulkanRenderer {
    fn draws_depth_of_field(&self) -> bool {
        true
    }
    fn draws_fog(&self) -> bool {
        true
    }
    fn draws_bounce(&self) -> bool {
        true
    }
    fn api_name(&self) -> &'static str {
        "Vulkan"
    }
    fn set_settings(&mut self, settings: RenderSettings) {
        self.settings = settings;
    }
    fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        VulkanRenderer::resize(self, width, height)
    }
    fn settings(&self) -> &RenderSettings {
        &self.settings
    }
    fn width(&self) -> usize {
        VulkanRenderer::width(self)
    }
    fn height(&self) -> usize {
        VulkanRenderer::height(self)
    }
    fn adapter(&self) -> &str {
        VulkanRenderer::adapter(self)
    }
    fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String> {
        VulkanRenderer::render_panes(self, scene, panes, time)
    }
    fn draw_ui(&mut self, frame: &crate::ui::Frame, glyphs: &mut crate::text::Glyphs) -> Result<(), String> {
        VulkanRenderer::draw_ui(self, frame, glyphs)
    }
    fn draw_text(&mut self, glyphs: &mut crate::text::Glyphs, items: &[crate::text::TextDraw]) -> Result<(), String> {
        VulkanRenderer::draw_text(self, glyphs, items)
    }
    fn finish(&mut self) -> Result<Option<PassTimes>, String> {
        VulkanRenderer::finish(self)
    }
    fn take_average_times(&mut self) -> Option<PassTimes> {
        VulkanRenderer::take_average_times(self)
    }
    fn frames_drawn(&self) -> u64 {
        VulkanRenderer::frames_drawn(self)
    }
    fn wait_for_frame(&mut self, frame: u64) -> Result<(), String> {
        VulkanRenderer::wait_for_frame(self, frame)
    }
    fn take_frame_times(&mut self) -> Vec<(u64, f32)> {
        VulkanRenderer::take_frame_times(self)
    }
    fn pixels(&mut self) -> Result<Vec<u32>, String> {
        VulkanRenderer::pixels(self)
    }
    fn debug_messages(&self) -> Vec<String> {
        VulkanRenderer::debug_messages(self)
    }
}
