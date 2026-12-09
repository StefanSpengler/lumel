//! What the shader registers hold, and the descriptor sets made of them, as
//! `gpu12/descriptors.rs` copies tables. Callers say "register t21 reads
//! this view" ([`Binds::srv`], [`Binds::uav`], [`Binds::cbv`]); at a draw or
//! dispatch the current pipeline's set is written from them, only the
//! bindings that pipeline's shaders declare (`reflect.rs`), and only when a
//! binding changed or the pipeline wants another set layout. A register
//! nothing is bound to gets a null descriptor (`VK_EXT_robustness2`), so a
//! read gives zeros as on Direct3D.
//!
//! Constant buffers are dynamic uniform buffers: the set names the buffer
//! (the upload ring, mostly) and each draw passes where in it this draw's
//! constants are, so changing constants never writes a set.
//!
//! Sets come from one descriptor pool per frame in flight (another is added
//! when one fills), reset when the frame's slot comes round again, so
//! nothing piles up.

use super::context::Gpu;
use super::frames::FRAMES;
use super::pipelines::Pipe;
use super::ring::Written;
use super::spirv::{T_SHIFT, U_SHIFT};
use crate::sys::vulkan::*;

pub const SRVS: usize = 101;
pub const UAVS: usize = 16;
pub const CBVS: usize = 16;
/// Sets one pool holds.
const SETS: u32 = 1024;

/// What a t or u register holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    None,
    /// An image view and the layout it is in while read.
    Image(Handle, u32),
    /// A typed buffer view.
    Texel(Handle),
    /// A top-level acceleration structure.
    Structure(Handle),
}

/// A constant buffer: its buffer, the window a set shows, and where this draw's values start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Constants {
    pub buffer: Handle,
    pub range: u64,
    pub offset: u64,
}

impl Constants {
    /// Constants written into the ring.
    pub fn ring(w: Written) -> Constants {
        Constants { buffer: w.buffer, range: super::ring::CONSTANT_RANGE, offset: w.offset }
    }
}

pub struct Binds {
    /// A 64 KB buffer of zeros every unset constant buffer register shows (the renderer owns it).
    pub zeros: Handle,
    t: [View; SRVS],
    u: [View; UAVS],
    b: [Option<Constants>; CBVS],
    /// The set written for the current bindings: its set layout and handle.
    set: Option<(Handle, Handle)>,
    /// What the command buffer has bound: (bind point, pipeline layout, set, offsets).
    bound: Option<(u32, Handle, Handle, [u32; CBVS])>,
    pools: [Vec<Handle>; FRAMES],
    /// The pool sets come from now, in the current slot's list.
    pool: usize,
    slot: usize,
    /// Sets written this frame (a test checks a frame's count stays put).
    pub sets_this_frame: usize,
}

fn pool(gpu: &Gpu) -> Result<Handle, String> {
    let sizes = [
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC, count: SETS * 8 },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_SAMPLED_IMAGE, count: SETS * 40 },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_UNIFORM_TEXEL_BUFFER, count: SETS * 16 },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_STORAGE_TEXEL_BUFFER, count: SETS * 4 },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_STORAGE_IMAGE, count: SETS * 2 },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_SAMPLER, count: SETS },
        DescriptorPoolSize { descriptor_type: DESCRIPTOR_ACCELERATION_STRUCTURE, count: 64 },
    ];
    // Without ray tracing the device knows no acceleration structure descriptors.
    let n = if gpu.ray_tracing { sizes.len() } else { sizes.len() - 1 };
    let info = DescriptorPoolCreateInfo {
        s_type: ST_DESCRIPTOR_POOL_CREATE_INFO,
        next: std::ptr::null(),
        flags: 0,
        max_sets: SETS,
        size_count: n as u32,
        sizes: sizes.as_ptr(),
    };
    let d = &gpu.device;
    // SAFETY: a valid info.
    d.create(Kind::DescriptorPool, "vkCreateDescriptorPool", |h| unsafe {
        (d.fns.vkCreateDescriptorPool)(d.handle, &info, std::ptr::null(), h)
    })
}

impl Binds {
    pub fn new() -> Binds {
        Binds {
            t: [View::None; SRVS],
            u: [View::None; UAVS],
            b: [None; CBVS],
            set: None,
            bound: None,
            pools: Default::default(),
            pool: 0,
            slot: 0,
            sets_this_frame: 0,
            zeros: NULL,
        }
    }

    /// Starts frame slot `slot`: its pools are reset (the card is done with them) and nothing is bound.
    pub fn begin(&mut self, gpu: &Gpu, slot: usize) -> Result<(), String> {
        for &p in &self.pools[slot] {
            // SAFETY: the card finished every set from this slot's pools.
            check(unsafe { (gpu.device.fns.vkResetDescriptorPool)(gpu.device.handle, p, 0) }, "vkResetDescriptorPool")?;
        }
        (self.slot, self.pool, self.sets_this_frame) = (slot, 0, 0);
        self.t = [View::None; SRVS];
        self.u = [View::None; UAVS];
        self.b = [None; CBVS];
        (self.set, self.bound) = (None, None);
        Ok(())
    }

    /// A new command buffer: what it has bound starts empty.
    pub fn forget_bound(&mut self) {
        self.bound = None;
    }

    pub fn srv(&mut self, register: usize, view: View) {
        if self.t[register] != view {
            self.t[register] = view;
            self.set = None;
        }
    }

    pub fn uav(&mut self, register: usize, view: View) {
        if self.u[register] != view {
            self.u[register] = view;
            self.set = None;
        }
    }

    /// What register t`register` holds now.
    pub fn srv_of(&self, register: usize) -> View {
        self.t[register]
    }

    /// What register u`register` holds now.
    pub fn uav_of(&self, register: usize) -> View {
        self.u[register]
    }

    /// What register b`register` holds now.
    pub fn cbv_of(&self, register: usize) -> Option<Constants> {
        self.b[register]
    }

    /// Binds constants to register b`register`; a new buffer or window needs a new set, a new offset doesn't.
    pub fn cbv(&mut self, register: usize, c: Option<Constants>) {
        let old = self.b[register];
        self.b[register] = c;
        if old.map(|o| (o.buffer, o.range)) != c.map(|c| (c.buffer, c.range)) {
            self.set = None;
        }
    }

    /// Writes (if needed) and binds the set `pipe` reads, with this draw's constant offsets.
    pub fn bind(&mut self, gpu: &mut Gpu, pipe: &Pipe) -> Result<(), String> {
        if !matches!(self.set, Some((layout, _)) if layout == pipe.set_layout) {
            let set = self.allocate(gpu, pipe.set_layout)?;
            self.write(gpu, set, pipe);
            self.set = Some((pipe.set_layout, set));
            self.sets_this_frame += 1;
        }
        let set = self.set.expect("written above").1;
        let mut offsets = [0u32; CBVS];
        let mut n = 0;
        for b in pipe.bindings.iter().filter(|b| b.kind == DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC) {
            offsets[n] = self.b[b.binding as usize].map_or(0, |c| c.offset as u32);
            n += 1;
        }
        let want = (pipe.point, pipe.layout, set, offsets);
        if self.bound != Some(want) {
            let cmd = gpu.cmd()?;
            // SAFETY: the set matches the layout; the offsets are one per dynamic binding, in binding order.
            unsafe {
                (gpu.device.fns.vkCmdBindDescriptorSets)(
                    cmd,
                    pipe.point,
                    pipe.layout,
                    0,
                    1,
                    &set,
                    n as u32,
                    offsets.as_ptr(),
                )
            };
            self.bound = Some(want);
        }
        Ok(())
    }

    fn allocate(&mut self, gpu: &mut Gpu, layout: Handle) -> Result<Handle, String> {
        loop {
            if self.pool == self.pools[self.slot].len() {
                let p = pool(gpu)?;
                self.pools[self.slot].push(p);
            }
            let info = DescriptorSetAllocateInfo {
                s_type: ST_DESCRIPTOR_SET_ALLOCATE_INFO,
                next: std::ptr::null(),
                pool: self.pools[self.slot][self.pool],
                count: 1,
                layouts: &layout,
            };
            let mut set = NULL;
            // SAFETY: one set out.
            match unsafe { (gpu.device.fns.vkAllocateDescriptorSets)(gpu.device.handle, &info, &mut set) } {
                SUCCESS => return Ok(set),
                // Out of pool memory or fragmented: the next pool (made if there is none).
                -1_000_069_000 | -12 => self.pool += 1,
                r => return check(r, "vkAllocateDescriptorSets").map(|_| NULL),
            }
        }
    }

    fn write(&self, gpu: &Gpu, set: Handle, pipe: &Pipe) {
        let n = pipe.bindings.len();
        let mut images = Vec::with_capacity(n);
        let mut buffers = Vec::with_capacity(n);
        let mut texels = Vec::with_capacity(n);
        let mut structures = Vec::with_capacity(n);
        // Where each binding's info will be (filled first, so the vectors never move after).
        let mut at = Vec::with_capacity(n);
        for b in pipe.bindings.iter() {
            let r = b.binding as usize;
            let view = match r {
                _ if r >= U_SHIFT as usize => self.u[r - U_SHIFT as usize],
                _ if r >= T_SHIFT as usize => self.t[r - T_SHIFT as usize],
                _ => View::None,
            };
            match b.kind {
                DESCRIPTOR_SAMPLER => at.push(None), // immutable, in the layout
                DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC => {
                    let c = self.b.get(r).copied().flatten();
                    let info = match c {
                        Some(c) => DescriptorBufferInfo { buffer: c.buffer, offset: 0, range: c.range },
                        // Unset: 64 KB of zeros, as an unbound constant buffer reads on Direct3D 11
                        // (a pass may load one it didn't set: the sun's when no zones are drawn).
                        None if self.zeros != NULL => {
                            DescriptorBufferInfo { buffer: self.zeros, offset: 0, range: super::ring::CONSTANT_RANGE }
                        }
                        None => DescriptorBufferInfo { buffer: NULL, offset: 0, range: WHOLE_SIZE },
                    };
                    at.push(Some(buffers.len()));
                    buffers.push(info);
                }
                DESCRIPTOR_SAMPLED_IMAGE | DESCRIPTOR_STORAGE_IMAGE => {
                    let (view, layout) = match view {
                        View::Image(v, l) => (v, l),
                        _ => (
                            NULL,
                            if b.kind == DESCRIPTOR_STORAGE_IMAGE { LAYOUT_GENERAL } else { LAYOUT_SHADER_READ_ONLY },
                        ),
                    };
                    at.push(Some(images.len()));
                    images.push(DescriptorImageInfo { sampler: NULL, view, layout });
                }
                DESCRIPTOR_ACCELERATION_STRUCTURE => {
                    at.push(Some(structures.len()));
                    structures.push(if let View::Structure(s) = view { s } else { NULL });
                }
                _ => {
                    at.push(Some(texels.len()));
                    texels.push(if let View::Texel(v) = view { v } else { NULL });
                }
            }
        }
        let accel: Vec<WriteDescriptorSetAccelerationStructure> = structures
            .iter()
            .map(|s| WriteDescriptorSetAccelerationStructure {
                s_type: ST_WRITE_DESCRIPTOR_SET_ACCELERATION_STRUCTURE,
                next: std::ptr::null(),
                count: 1,
                structures: s,
            })
            .collect();
        let writes: Vec<WriteDescriptorSet> = pipe
            .bindings
            .iter()
            .zip(&at)
            .filter_map(|(b, at)| {
                let i = (*at)?;
                let mut w = WriteDescriptorSet {
                    s_type: ST_WRITE_DESCRIPTOR_SET,
                    next: std::ptr::null(),
                    set,
                    binding: b.binding,
                    array_element: 0,
                    count: 1,
                    descriptor_type: b.kind,
                    images: std::ptr::null(),
                    buffers: std::ptr::null(),
                    texel_views: std::ptr::null(),
                };
                match b.kind {
                    DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC => w.buffers = &buffers[i],
                    DESCRIPTOR_SAMPLED_IMAGE | DESCRIPTOR_STORAGE_IMAGE => w.images = &images[i],
                    DESCRIPTOR_ACCELERATION_STRUCTURE => w.next = &accel[i] as *const _ as *const std::ffi::c_void,
                    _ => w.texel_views = &texels[i],
                }
                Some(w)
            })
            .collect();
        // SAFETY: every pointer points into the vectors above, alive and unmoved for this call.
        unsafe {
            (gpu.device.fns.vkUpdateDescriptorSets)(
                gpu.device.handle,
                writes.len() as u32,
                writes.as_ptr(),
                0,
                std::ptr::null(),
            )
        };
    }

    /// Destroys every pool (the renderer is going; the card is done).
    pub fn release(&mut self, gpu: &mut Gpu) {
        for p in self.pools.iter_mut().flat_map(|v| v.drain(..)) {
            gpu.retire(Kind::DescriptorPool, p);
        }
    }

    /// Pools alive (a leak test watches it).
    pub fn pools(&self) -> usize {
        self.pools.iter().map(Vec::len).sum()
    }
}
