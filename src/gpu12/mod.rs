//! The Direct3D 12 renderer, the graphics card's default: the same frame as
//! the CPU's, from the shaders in `gpu/shaders.hlsl` (shader model 5 DXBC
//! from `build.rs`), with memory, barriers and descriptors in its own hands.
//! A card that can't start it falls back to WARP (`warm.rs`), and failing
//! that the commands draw on the processor. Hardware ray tracing builds on it.
//!
//! It shares the CPU side with Vulkan (`gpuvk`) through `gpu`: the plan of each pane (`gpu::instances`,
//! through `MeshInfo`: culled on the CPU, or grouped for the card's culling),
//! the object rows and their changes (`gpu::objects`, `gpu::spin`), the
//! culling's sorted list and table (`gpu::culling`), the constants' layouts
//! (`gpu::constants`, the sun's, spots', bloom's and tone's), the light grid
//! and spot tile plan (`gpu::lights`), and every plan `render` makes (zones,
//! kept zones, see-through order, particles, auto exposure, grade tables). It
//! runs the same compute shaders on the same registers (scatter u4, spin u4,
//! culling u0-u4, bloom u3, sky u5/u6, meter u0/u1). The card is told through
//! an upload ring, root constant views, one descriptor heap and tables,
//! pipeline states made once, barriers from each pass's declaration
//! (`usage.rs`), and frames in flight with a fence.
//!
//! A frame (`gpu`'s notes): spot tiles, the sun's zones,
//! the prepass and shadow mask if on, the lit pass (or a debug view), the
//! sky, see-through objects with particles between them, temporal
//! anti-aliasing for a temporal camera, auto exposure and
//! the tone map, FXAA or a copy into the output; then, over the output, the
//! boxes and marks, the UI and text, until the frame is read, shown or the
//! next one starts (`close_frame`).
//!
//! # Files
//!
//! - `mod.rs`: D3d12Renderer: making it, the public calls, reading pixels
//! - `frame.rs`: one frame and one pane, pass by pass
//! - `shadows.rs`: the sun's zones and the spot tiles
//! - `ao.rs`: ambient occlusion and contact shadows from the prepass's depth (`gpu::ao`'s passes)
//! - `sky.rs`: the physical sky's constants and tables, the sky-view and aerial marches
//! - `fog.rs`: the fog's light volume (`gpu::fog`'s two passes, the maps read even when the sun is traced)
//! - `passes.rs`: sky, see-through objects and particles, tone map (grade, lens), post
//! - `objects.rs`: object rows on the card (t96): changes scattered, spinners turned
//! - `culling.rs`: culling on the card into lists and indirect draw arguments
//! - `cutout.rs`: alpha cutout: depth passes through the alpha-testing pipelines
//! - `occlusion.rs`: occlusion culling on top of it (the early list, the depth pyramid, the counts' ring)
//! - `bloom.rs`: the glow's chain of levels, down and up
//! - `taa.rs`: temporal anti-aliasing: each pane's history targets, resolve and sharpen
//! - `dof.rs`: depth of field: the half-resolution targets, setup, tiles, gather, combine
//! - `bounce.rs`: bounce light's probes for the lit shading (t80..t83): planned, traced here or on the processor, made into tiles
//! - `bounce_rays.rs`, `bounce_rays.hlsl`: the probes' rays traced on the card (DXR 1.1 ray queries)
//! - `bounce_inputs.rs`: what those rays read and write (normals, looks, outputs)
//! - `buffers.rs`: typed buffers with a read and a write view
//! - `usage.rs`: what each pass reads and writes, API-neutral (a Vulkan backend would take it as is)
//! - `states.rs`: the resource table, each resource's state, barriers from the declarations
//! - `frames.rs`: frames in flight, the fence, the retire list (nothing released early)
//! - `ring.rs`: the upload ring (constants, instances, lists), mapped once
//! - `descriptors.rs`: CPU heaps with free lists, the one shader-visible heap, tables
//! - `pipelines.rs`: the root signature and every pass's pipeline state
//! - `warm.rs`: the device and every pipeline state made up front, on several threads, early
//! - `meshes.rs`, `images.rs`, `tables.rs`: meshes, images, material and split-sum tables
//! - `pool.rs`: the meshes' memory: a few big buffers cut into ranges, given back after the fence
//! - `targets.rs`: light, colors, depth, mask, output; reading pixels back
//! - `ui.rs`: what goes over the output (boxes, marks, UI rectangles) and those passes' pipelines
//! - `ui_shapes.rs`: the UI's shapes and groups; `text.rs`: text and its glyph atlases
//! - `views.rs`: a processor's picture shown in the output, the light read back
//! - `outputs.rs`: each pixel's normal, roughness and motion, and the views that show them
//! - `timer.rs`: pass times from timestamps
//! - `accel.rs`: ray tracing acceleration structures (one per mesh, one over the scene)
//! - `accel_card.rs`: a traced frame's top level, its instances placed on the card from the rows
//! - `ray_shadows.rs` (+ `.hlsl`, built by dxc): the sun's shadow traced into the mask
//! - `ray_reference.rs`: the same rays traced on the CPU, to check the card's
//! - `probe.rs`: `lumel gpu`: binding tier, shader model, ray tracing tier
//! - `card.rs`: Card: the calls `shot` and `bench` make, on either renderer; WindowCard: the window's
//! - `swap.rs`: drawing into a window: the swap chain, presenting, resizing

pub mod accel;
mod accel_card;
mod ao;
mod bloom;
mod bounce;
mod bounce_inputs;
mod bounce_rays;
mod buffers;
mod card;
mod culling;
mod cutout;
mod descriptors;
pub(crate) mod dof;
mod fog;
mod frame;
mod frames;
mod images;
mod meshes;
mod objects;
mod occlusion;
mod outputs;
mod passes;
mod pipelines;
mod pool;
pub mod probe;
pub mod ray_cutout;
pub mod ray_reference;
pub mod ray_shadows;
mod ring;
mod shadows;
mod sky;
mod states;
mod swap;
mod taa;
mod tables;
mod targets;
mod text;
mod timer;
mod ui;
mod ui_shapes;
pub mod usage;
mod views;
mod warm;

pub use warm::{
    card_missing, pending as warm_up_pending, settle as settle_warm_up, sharing_device, software_line, warm_up,
};

pub use card::{
    bounce_warning, depth_of_field_warning, expect_card, expecting_card, fog_warning, headless as headless_card, Card,
    WindowCard,
};

use crate::gpu::instances::Instances;
use crate::render::{FrameStats, Pane, PassTimes, RenderSettings};
use crate::scene::Scene;
use crate::sys::d3d12::{Device, Features};
use descriptors::{Binds, Descriptors};
use frames::Frames;
use pipelines::Pipelines;
use ring::Ring;
use states::States;
use targets::{Readback, Targets};
use usage::Use;

/// 64 KB of zeros in upload memory, written once.
fn zeros(device: &Device) -> Result<crate::sys::d3d12::Resource, String> {
    use crate::sys::d3d12::{ResourceDesc, HEAP_UPLOAD, STATE_GENERIC_READ};
    const BYTES: usize = 64 << 10;
    let buffer = device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(BYTES as u64, 0), STATE_GENERIC_READ, None)?;
    let data = buffer.map(false)?;
    // SAFETY: the buffer is mapped and holds `BYTES` bytes.
    unsafe { std::ptr::write_bytes(data, 0, BYTES) };
    buffer.unmap();
    Ok(buffer)
}

/// The bytes of a slice of plain values, for uploading.
pub(crate) fn as_bytes<T: Copy>(values: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) }
}

/// Counts that must stay flat once a scene has been drawn (the leak test reads them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub resources: usize,
    pub views: usize,
    pub targets: usize,
    pub retired: usize,
    pub ring_bytes: u64,
    /// Shader-visible descriptors the last frame wrote.
    pub tables: usize,
    pub structures: usize,
    /// Blocks of card memory the meshes' ranges are cut from.
    pub mesh_blocks: usize,
}

pub struct D3d12Renderer {
    pub settings: RenderSettings,
    device: Device,
    features: Features,
    frames: Frames,
    ring: Ring,
    descriptors: Descriptors,
    binds: Binds,
    states: States,
    pipes: Pipelines,
    targets: Option<Targets>,
    readback: Option<Readback>,
    meshes: meshes::Meshes,
    images: images::Images,
    tables: tables::Tables,
    sky: sky::Sky,
    /// The fog's light volume (`fog.rs`), made the first time a view builds one.
    fog: fog::Fog,
    /// How many times the sun's zone maps were made (a leak and churn check).
    sun_maps_made: u32,
    /// Bounce light's probes, traced on the card or the processor (`bounce.rs`).
    bounce: bounce::Bounce,
    instances: Instances,
    lights: crate::gpu::lights::ViewLights,
    sun: Option<shadows::SunMaps>,
    kept: crate::render::zone_keep::Kept,
    spots: Option<shadows::SpotMaps>,
    meter: Option<passes::Meter>,
    /// Every object's row on the card and the spinners' list (`objects.rs`).
    store: objects::Store,
    /// Culling on the card for big worlds (`culling.rs`).
    culled: culling::CardCulling,
    /// The glow's levels, made the first time a film has bloom (`bloom.rs`).
    bloom: Option<bloom::Bloom>,
    /// Uploaded grade tables, the last used at the end (`render::grade::KEEP` of them).
    grades: Vec<(crate::render::grade::Grade, crate::sys::d3d12::Resource, crate::sys::d3d12::CpuHandle)>,
    /// The world step of each view's last frame with auto exposure on (as `GpuTone`).
    meter_last: [Option<i64>; crate::gpu::tone::MAX_METERS],
    particles: Option<passes::Particles>,
    /// Temporal anti-aliasing's history and targets per pane (`taa.rs`).
    taa: Vec<taa::PaneTaa>,
    /// Depth of field's half-resolution targets, made the first time a camera has it (`dof.rs`).
    dof: Option<dof::DofTargets>,
    see_order: Vec<crate::render::translucent::Translucent>,
    sprites: crate::render::particles::Prepared,
    timer: timer::Timer,
    /// Views remade every pane on the ring (lights' lists, sprites): fixed slots.
    pane_views: [crate::sys::d3d12::CpuHandle; 3],
    accel: Option<accel::Accel>,
    /// The top level's instance descriptions, placed on the card (`accel_card.rs`).
    card_instances: Option<accel_card::CardInstances>,
    /// The window's swap chain, when drawing into one (`swap.rs`).
    swap: Option<swap::Swap>,
    /// 64 KB of zeros (the most a constant buffer reads), bound to every root constant buffer first.
    zeros: crate::sys::d3d12::Resource,
    /// Whether the last frame traced the sun's shadow (the window's title says so).
    pub traced: bool,
    /// A picture is in the output and not yet ended: UI and text still go over it
    /// (`close_frame`); true when it is a frame whose timestamps are open.
    frame_open: Option<bool>,
    /// The UI's and text's passes and what they keep (`ui.rs`, `ui_shapes.rs`, `text.rs`).
    ui: ui::Ui,
    /// Each pixel's normal, roughness and motion, for the views that show them (`outputs.rs`).
    outputs: outputs::Outputs,
    /// Occlusion culling on top of the card's culling (`occlusion.rs`).
    occl: occlusion::Occlusion,
    /// The ray traced sun shadow's pipeline, made the first time a frame traces.
    rays: Option<ray_shadows::RayShadows>,
    /// `--ray-shadows`: trace whatever the scene says (`set_ray_traced_shadows`).
    force_rays: bool,
    cull: bool,
    software: bool,
}

impl D3d12Renderer {
    /// A renderer whose frames stay on the card until [`D3d12Renderer::pixels`] reads them.
    pub fn headless(width: usize, height: usize, settings: RenderSettings, software: bool) -> Result<Self, String> {
        assert!(width > 0 && height > 0, "the picture needs at least one pixel");
        // The device and every pipeline state, started early by `warm_up` if the program asked (`warm.rs`).
        let warm::Core { device, pipes } = warm::core(software)?;
        let mut frames = Frames::new(&device)?;
        let mut descriptors = Descriptors::new(&device)?;
        let mut states = States::default();
        let size = (width as u32, height as u32);
        let targets = Targets::new(&device, &mut states, &mut descriptors, &mut frames, size)?;
        let pane_views = [descriptors.views.take()?, descriptors.views.take()?, descriptors.views.take()?];
        let r = D3d12Renderer {
            settings,
            features: device.features(),
            ring: Ring::new(&device)?,
            binds: Binds::new(&descriptors),
            pipes,
            readback: None,
            meshes: Default::default(),
            images: Default::default(),
            tables: tables::Tables::new(&device, &mut descriptors)?,
            sky: sky::Sky::new(&device, &mut descriptors)?,
            fog: Default::default(),
            sun_maps_made: 0,
            // `LUMEL_BOUNCE_ON_PROCESSOR`: probes traced on the processor, so the command-line
            // checks against the CPU (`tests/gpu12_scenes.rs`) compare the same numbers.
            bounce: bounce::Bounce::new(std::env::var_os("LUMEL_BOUNCE_ON_PROCESSOR").is_some()),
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
            taa: Vec::new(),
            dof: None,
            see_order: Vec::new(),
            sprites: Default::default(),
            timer: timer::Timer::new(&device, &frames)?,
            pane_views,
            accel: None,
            card_instances: None,
            swap: None,
            zeros: zeros(&device)?,
            traced: false,
            frame_open: None,
            ui: Default::default(),
            outputs: Default::default(),
            occl: Default::default(),
            rays: None,
            force_rays: false,
            cull: true,
            software: device.adapter == "Microsoft Basic Render Driver",
            targets: Some(targets),
            descriptors,
            states,
            frames,
            device,
        };
        Ok(r)
    }

    pub fn width(&self) -> usize {
        self.targets().width as usize
    }

    pub fn height(&self) -> usize {
        self.targets().height as usize
    }

    fn targets(&self) -> &Targets {
        self.targets.as_ref().expect("targets exist outside resize")
    }

    pub fn adapter(&self) -> &str {
        &self.device.adapter
    }

    pub fn software(&self) -> bool {
        self.software
    }

    /// What the device supports (`lumel gpu`).
    pub fn features(&self) -> Features {
        self.features
    }

    pub fn set_culling(&mut self, on: bool) {
        self.cull = on;
    }

    pub fn times(&self) -> Option<PassTimes> {
        self.timer.last
    }

    /// Ends the drawn frame, if one is open: its post time ran from the tone map through the UI
    /// and text drawn over it, up to here; then the copy into the window, and the frame is sent.
    /// Also sends whatever else was recorded since the last send.
    fn close_frame(&mut self) -> Result<(), String> {
        if let Some(timed) = self.frame_open.take() {
            self.ready()?;
            if timed {
                self.timer.mark(&self.frames, 4);
                self.timer.end(&self.frames);
            }
            self.copy_to_window()?;
        }
        self.frames.submit(&self.device)?;
        self.timer.collect(&self.frames);
        Ok(())
    }

    /// Waits for the card to finish every frame; the last one's times.
    pub fn finish(&mut self) -> Result<Option<PassTimes>, String> {
        self.close_frame()?;
        self.frames.wait_idle(&self.device)?;
        self.timer.collect(&self.frames);
        Ok(self.timer.last)
    }

    pub fn take_average_times(&mut self) -> Option<PassTimes> {
        self.timer.take_average()
    }

    /// How many frames have been drawn: the newest one's number.
    pub fn frames_drawn(&self) -> u64 {
        self.timer.begun
    }

    /// Waits until the card has finished frame number `frame` (and older
    /// ones), so a timed run keeps at most one frame in flight. Every frame
    /// is sent when it ends.
    pub fn wait_for_frame(&mut self, frame: u64) -> Result<(), String> {
        self.close_frame()?;
        if let Some(value) = self.timer.fence_of(frame) {
            self.frames.wait_for(&self.device, value)?;
        }
        self.timer.collect(&self.frames);
        Ok(())
    }

    /// Each finished frame's whole time on the card since the last call:
    /// (frame number, ms), oldest first; only the newest 64 are kept.
    pub fn take_frame_times(&mut self) -> Vec<(u64, f32)> {
        self.timer.collect(&self.frames);
        self.timer.take_done()
    }

    /// The first `bytes` of buffer `id`, copied out through a one-off readback buffer (checks, not frames). Waits.
    fn read_buffer(&mut self, id: usage::ResourceId, bytes: u64) -> Result<Vec<u8>, String> {
        self.close_frame()?;
        self.ready()?;
        if bytes == 0 {
            return Ok(Vec::new());
        }
        let back = self.device.resource(
            crate::sys::d3d12::HEAP_READBACK,
            &crate::sys::d3d12::ResourceDesc::buffer(bytes, 0),
            crate::sys::d3d12::STATE_COPY_DEST,
            None,
        )?;
        self.states.need(&self.frames.list, &[(id, Use::CopySource)]);
        self.frames.list.copy_buffer(&back, 0, self.states.get(id), 0, bytes);
        self.frames.wait_idle(&self.device)?;
        let data = back.map(true)?;
        let mut out = vec![0u8; bytes as usize];
        // SAFETY: the mapped readback buffer holds `bytes` bytes.
        unsafe { std::ptr::copy_nonoverlapping(data, out.as_mut_ptr(), out.len()) };
        back.unmap();
        Ok(out)
    }

    /// The first `texels` float4s of the table `pick` names (a buffer kept readable by every
    /// shader: the sky's, the fog volume), copied out as `read_buffer` does. Waits.
    fn read_float4s(
        &mut self,
        pick: fn(&Self) -> Option<&crate::sys::d3d12::Resource>,
        texels: usize,
    ) -> Result<Vec<[f32; 4]>, String> {
        use crate::sys::d3d12::*;
        const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;
        self.close_frame()?;
        self.ready()?;
        let bytes = texels as u64 * 16;
        let Some(table) = pick(self).filter(|_| bytes > 0) else { return Ok(Vec::new()) };
        let back = self.device.resource(HEAP_READBACK, &ResourceDesc::buffer(bytes, 0), STATE_COPY_DEST, None)?;
        let list = &self.frames.list;
        list.barriers(&[meshes::transition(table, READ, STATE_COPY_SOURCE)]);
        list.copy_buffer(&back, 0, table, 0, bytes);
        list.barriers(&[meshes::transition(table, STATE_COPY_SOURCE, READ)]);
        self.frames.wait_idle(&self.device)?;
        let data = back.map(true)?;
        // SAFETY: the mapped readback buffer holds `texels` float4s.
        let out = unsafe { std::slice::from_raw_parts(data.cast::<[f32; 4]>(), texels) }.to_vec();
        back.unmap();
        Ok(out)
    }

    pub fn debug_messages(&self) -> Vec<String> {
        self.device.messages()
    }

    /// True when the debug layer watches this renderer (`LUMEL_GPU_DEBUG`, Graphics Tools installed).
    pub fn debug_layer(&self) -> bool {
        self.device.has_messages()
    }

    pub fn render(&mut self, scene: &Scene, camera: &crate::camera::Camera, time: f32) -> Result<FrameStats, String> {
        self.render_panes(scene, &[Pane::full(*camera)], time)
    }

    /// Opens the command list if it isn't and sets what a new list forgets: the heap and the root signature.
    fn ready(&mut self) -> Result<(), String> {
        if !self.frames.is_open() {
            self.frames.open(&self.device)?;
            self.list_state();
        }
        Ok(())
    }

    /// A new frame: the next allocator once the card is done with it, and its parts of the
    /// upload ring and the shader-visible heap (what that frame wrote there is free again).
    fn begin_frame(&mut self) -> Result<(), String> {
        self.frames.begin(&self.device)?;
        self.list_state();
        self.ring.begin(self.frames.slot);
        self.descriptors.begin(self.frames.slot);
        Ok(())
    }

    fn list_state(&mut self) {
        self.list_roots();
        self.binds.reset(&self.descriptors);
    }

    /// The heap and root signatures on a list just opened (the bindings stay as they are:
    /// each pass sets its tables and constants before it draws).
    fn list_roots(&self) {
        let list = &self.frames.list;
        list.descriptor_heap(&self.descriptors.visible);
        list.graphics_root(&self.pipes.root);
        list.compute_root(&self.pipes.root);
        // Every constant buffer starts as zeros, as an unbound one reads elsewhere: a
        // shader may load one its pass didn't set (the sun's when no zones are drawn).
        let zeros = self.zeros.address();
        for b in 0..pipelines::CONSTANT_BUFFERS {
            list.graphics_constants(b, zeros);
            list.compute_constants(b, zeros);
        }
    }

    /// The output's pixels, `0x00RRGGBB`, row by row from the top. Waits for the card.
    pub fn pixels(&mut self) -> Result<Vec<u32>, String> {
        self.close_frame()?;
        self.ready()?;
        let (w, h) = (self.targets().width, self.targets().height);
        if !matches!(&self.readback, Some(r) if r.size == (w, h)) {
            if let Some(old) = self.readback.take() {
                self.frames.retire(old.buffer.0);
            }
            self.readback = Some(Readback::new(&self.device, w, h)?);
        }
        let output = self.targets().output.id;
        self.states.need(&self.frames.list, &[(output, Use::CopySource)]);
        let readback = self.readback.as_ref().expect("made above");
        readback.record(&self.frames.list, self.states.get(output));
        self.frames.wait_idle(&self.device)?;
        self.readback.as_ref().expect("made above").pixels()
    }

    /// Changes the picture size.
    pub fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        let (w, h) = (width.max(1) as u32, height.max(1) as u32);
        if (w, h) == (self.targets().width, self.targets().height) {
            return Ok(());
        }
        self.close_frame()?;
        // The new targets first: if they can't be made, the renderer keeps drawing at the old size.
        let fresh = Targets::new(&self.device, &mut self.states, &mut self.descriptors, &mut self.frames, (w, h))?;
        let old = self.targets.replace(fresh).expect("targets exist outside resize");
        old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
        self.resize_window((w, h))
    }

    /// Whether the sun's zones have been made (traced frames make them only for see-through objects).
    pub fn has_sun_maps(&self) -> bool {
        self.sun.is_some()
    }

    /// The side of the sun's zone maps, in texels, once made.
    pub fn sun_map_size(&self) -> Option<usize> {
        self.sun.as_ref().map(|s| s.size as usize)
    }

    /// How many times the sun's zone maps have been made so far.
    pub fn sun_maps_made(&self) -> u32 {
        self.sun_maps_made
    }

    /// How many texels each of the fog volume's two buffers holds (0: none on the card).
    pub fn fog_held(&self) -> usize {
        self.fog.held()
    }

    /// The last light volume the card built, column by column (at most `count` texels). Waits.
    pub fn fog_texels(&mut self, count: usize) -> Result<Vec<[f32; 4]>, String> {
        self.read_float4s(|r| r.fog.volume(), count.min(self.fog.held()))
    }

    /// What is alive on the card's side: flat after warm-up, or something leaks.
    pub fn usage(&self) -> Usage {
        Usage {
            resources: self.states.live(),
            views: self.descriptors.views.used(),
            targets: self.descriptors.rtvs.used() + self.descriptors.dsvs.used(),
            retired: self.frames.retired(),
            ring_bytes: self.ring.part(),
            tables: self.descriptors.used_this_frame() as usize,
            structures: self.accel.as_ref().map_or(0, accel::Accel::count),
            mesh_blocks: self.meshes.blocks(),
        }
    }
}

impl Drop for D3d12Renderer {
    fn drop(&mut self) {
        // Nothing may be released while the card still reads it.
        let _ = self.close_frame();
        let _ = self.frames.wait_idle(&self.device);
        // The swap chain holds the queue: gone first, the queue's last release is its own, alone (`com::alone`).
        self.swap = None;
    }
}
