//! Descriptors: where views live, and how shaders find them.
//!
//! Views are made once into heaps only the CPU sees (one for shader views,
//! one for render targets, one for depth), each slot taken from and given
//! back to a free list. Shaders read through one shader-visible heap,
//! switched only when a frame outgrows it (switching heaps can flush the card): each
//! frame in flight owns a part of it, and a pass's bindings ([`Binds`]: the
//! shader's registers t0..t100 and u0..u7, as `shaders.hlsl` names them) are
//! copied there as three tables when they change: the shader views, the
//! UI's few ([`UI_SRVS`]), and the storage views. Registers nothing is bound
//! to hold a null view of the kind the shader declares, so a read gives
//! zeros as on Direct3D 11.
//!
//! Callers say "register 21 reads this view", never where a table is: when
//! shader model 6.6 is allowed (`ResourceDescriptorHeap`), the same calls
//! can hand out heap indices instead and the tables go, with no caller changed.

use super::frames::{Frames, FRAMES};
use crate::sys::d3d11::{FORMAT_R32_FLOAT, FORMAT_R8G8B8A8_UNORM};
use crate::sys::d3d12::*;

/// Shader registers t0..t101 (the highest `shaders.hlsl` uses is t101, motion blur's placements the frame before).
pub const SRVS: usize = 102;
/// Storage registers u0..u7 (meter, bloom, object rows, culling, the sky's tables, the fog's volume).
pub const UAVS: usize = 8;
/// The UI's shader registers: text t18..t20 and shapes t28..t32. Their own
/// small table, so a run of shapes or a text atlas switch copies these 8
/// views, not all 101 (a busy UI makes thousands of such tables a frame).
pub const UI_SRVS: [usize; 8] = [18, 19, 20, 28, 29, 30, 31, 32];
/// Shader-visible descriptors per frame in flight at first (a frame that
/// binds more makes the heap bigger: [`Descriptors::table`]); 1.5 MB for all.
const PER_FRAME: u32 = 16_384;
/// The most a shader-visible heap may hold on every card (resource binding tier 1).
const MOST_VISIBLE: usize = 1_000_000;
/// Views the CPU-only heaps hold.
const VIEWS: u32 = 4096;
const TARGETS: u32 = 256;

/// A heap only the CPU sees, its slots handed out and taken back.
pub struct CpuHeap {
    pub heap: DescriptorHeap,
    free: Vec<u32>,
    next: u32,
}

impl CpuHeap {
    fn new(device: &Device, kind: u32, count: u32) -> Result<CpuHeap, String> {
        Ok(CpuHeap { heap: device.descriptor_heap(kind, count, false)?, free: Vec::new(), next: 0 })
    }

    /// A free slot. Fails when every slot is taken (a leak: they come back through `free`).
    pub fn take(&mut self) -> Result<CpuHandle, String> {
        let i = match self.free.pop() {
            Some(i) => i,
            None if self.next < self.heap.count => {
                self.next += 1;
                self.next - 1
            }
            None => return Err(format!("all {} descriptors are in use", self.heap.count)),
        };
        Ok(self.heap.cpu_at(i))
    }

    /// Gives a slot back. A view copied into a table stays valid there, so this can be at once.
    pub fn give(&mut self, at: CpuHandle) {
        let i = ((at.0 - self.heap.cpu.0) / self.heap.step as usize) as u32;
        debug_assert!(!self.free.contains(&i), "descriptor {i} given back twice");
        self.free.push(i);
    }

    /// Slots in use (a test checks it stays flat).
    pub fn used(&self) -> usize {
        self.next as usize - self.free.len()
    }
}

/// What kind of null view a register gets, by what the shader declares there.
fn null_kind(register: usize) -> u32 {
    match register {
        21..=23 | 25 | 28..=30 | 35 | 40..=42 | 70..=75 | 80 | 83 | 96..=101 => SRV_BUFFER,
        1 | 18..=20 | 26 | 31..=34 | 36 | 60..=65 => SRV_TEXTURE2D,
        _ => SRV_TEXTURE2DARRAY,
    }
}

pub struct Descriptors {
    pub views: CpuHeap,
    pub rtvs: CpuHeap,
    pub dsvs: CpuHeap,
    pub visible: DescriptorHeap,
    /// The null views by register, shader and storage.
    nulls: [CpuHandle; SRVS],
    null_uavs: [CpuHandle; UAVS],
    /// The current frame's part, the next free descriptor in it, and each part's size.
    slot: usize,
    head: u32,
    per_frame: u32,
    /// Counts the visible heaps made: a table made before the last one is gone.
    pub heap: u32,
}

impl Descriptors {
    pub fn new(device: &Device) -> Result<Descriptors, String> {
        let mut views = CpuHeap::new(device, HEAP_CBV_SRV_UAV, VIEWS)?;
        let mut kinds = [CpuHandle(0); 3];
        for (k, dimension) in [SRV_BUFFER, SRV_TEXTURE2D, SRV_TEXTURE2DARRAY].into_iter().enumerate() {
            let format = if dimension == SRV_BUFFER { FORMAT_R32_FLOAT } else { FORMAT_R8G8B8A8_UNORM };
            let desc = SrvDesc { format, dimension, mapping: DEFAULT_MAPPING, union: [0; 7] };
            kinds[k] = views.take()?;
            device.shader_view(None, &desc, kinds[k]);
        }
        let nulls = std::array::from_fn(|r| match null_kind(r) {
            SRV_BUFFER => kinds[0],
            SRV_TEXTURE2D => kinds[1],
            _ => kinds[2],
        });
        // u3 is bloom's texture; every other storage register a typed buffer (bounce light's
        // tiles at u1 and u2 are always bound while their pass runs).
        let (buffer_uav, texture_uav) = (views.take()?, views.take()?);
        let desc = UavDesc { format: FORMAT_R32_FLOAT, dimension: UAV_BUFFER, ..Default::default() };
        device.unordered_view(None, &desc, buffer_uav);
        let desc = UavDesc { format: FORMAT_R8G8B8A8_UNORM, dimension: UAV_TEXTURE2D, ..Default::default() };
        device.unordered_view(None, &desc, texture_uav);
        let null_uavs = std::array::from_fn(|u| if u == 3 { texture_uav } else { buffer_uav });
        Ok(Descriptors {
            views,
            rtvs: CpuHeap::new(device, HEAP_RTV, TARGETS)?,
            dsvs: CpuHeap::new(device, HEAP_DSV, TARGETS)?,
            visible: device.descriptor_heap(HEAP_CBV_SRV_UAV, PER_FRAME * FRAMES as u32, true)?,
            nulls,
            null_uavs,
            slot: 0,
            head: 0,
            per_frame: PER_FRAME,
            heap: 0,
        })
    }

    /// Starts frame slot `slot`'s tables (the card is done with that part).
    pub fn begin(&mut self, slot: usize) {
        (self.slot, self.head) = (slot, 0);
    }

    /// Copies `views` into the frame's part as one table. A frame that fills its
    /// part goes on in a visible heap twice as big, set on the list from here
    /// (the old one is released once the frames using it are done), up to
    /// [`MOST_VISIBLE`]; tables made before it are gone ([`Descriptors::heap`]).
    pub fn table(&mut self, device: &Device, frames: &mut Frames, views: &[CpuHandle]) -> Result<GpuHandle, String> {
        let n = views.len() as u32;
        if self.head + n > self.per_frame {
            let per_frame = self.per_frame * 2;
            if per_frame as usize * FRAMES > MOST_VISIBLE {
                return Err(format!("a frame bound more than {} views", self.per_frame));
            }
            let bigger = device.descriptor_heap(HEAP_CBV_SRV_UAV, per_frame * FRAMES as u32, true)?;
            frames.retire(std::mem::replace(&mut self.visible, bigger).com);
            frames.list.descriptor_heap(&self.visible);
            (self.per_frame, self.head, self.heap) = (per_frame, 0, self.heap + 1);
        }
        let at = self.slot as u32 * self.per_frame + self.head;
        self.head += n;
        device.gather_descriptors(self.visible.cpu_at(at), views, HEAP_CBV_SRV_UAV);
        Ok(self.visible.gpu_at(at))
    }

    /// The null view for shader register t`register`.
    pub fn null(&self, register: usize) -> CpuHandle {
        self.nulls[register]
    }

    /// Tables used this frame so far (a test checks a frame's count stays put).
    pub fn used_this_frame(&self) -> u32 {
        self.head
    }
}

/// The views bound to the shader registers, and the tables made of them.
pub struct Binds {
    srv: [CpuHandle; SRVS],
    uav: [CpuHandle; UAVS],
    srv_table: Option<GpuHandle>,
    ui_table: Option<GpuHandle>,
    uav_table: Option<GpuHandle>,
    /// The visible heap the tables are in ([`Descriptors::heap`]).
    heap: u32,
}

/// The tables for the current bindings: shader views (all but the UI's), the UI's, storage.
#[derive(Clone, Copy)]
pub struct Tables {
    pub srv: GpuHandle,
    pub ui: GpuHandle,
    pub uav: GpuHandle,
}

impl Tables {
    /// Sets them for the compute passes that follow on `list`.
    pub fn compute(&self, list: &CommandList) {
        use super::pipelines::{SRV_TABLE, UAV_TABLE, UI_TABLE};
        list.compute_table(SRV_TABLE, self.srv);
        list.compute_table(UAV_TABLE, self.uav);
        list.compute_table(UI_TABLE, self.ui);
    }
}

impl Binds {
    pub fn new(d: &Descriptors) -> Binds {
        Binds { srv: d.nulls, uav: d.null_uavs, srv_table: None, ui_table: None, uav_table: None, heap: d.heap }
    }

    /// Binds `view` (a slot of `Descriptors::views`) to register t`register`; `None` unbinds.
    pub fn srv(&mut self, d: &Descriptors, register: usize, view: Option<CpuHandle>) {
        let v = view.unwrap_or(d.nulls[register]);
        if self.srv[register] != v {
            self.srv[register] = v;
            match UI_SRVS.contains(&register) {
                true => self.ui_table = None,
                false => self.srv_table = None,
            }
        }
    }

    /// The view bound to t`register` now (its null view when none).
    pub fn bound(&self, register: usize) -> CpuHandle {
        self.srv[register]
    }

    pub fn uav(&mut self, d: &Descriptors, register: usize, view: Option<CpuHandle>) {
        let v = view.unwrap_or(d.null_uavs[register]);
        if self.uav[register] != v {
            self.uav[register] = v;
            self.uav_table = None;
        }
    }

    /// A bound view was rewritten in place: the next draw needs fresh tables.
    pub fn changed(&mut self) {
        (self.srv_table, self.ui_table) = (None, None);
    }

    /// A bound UI view ([`UI_SRVS`]) was rewritten in place: the next draw needs a fresh UI table.
    pub fn changed_ui(&mut self) {
        self.ui_table = None;
    }

    /// Unbinds everything (a new frame: last frame's tables are gone).
    pub fn reset(&mut self, d: &Descriptors) {
        *self = Binds::new(d);
    }

    /// The tables for the current bindings, each made again if it changed (or the
    /// visible heap did, while making them).
    pub fn tables(&mut self, device: &Device, d: &mut Descriptors, frames: &mut Frames) -> Result<Tables, String> {
        loop {
            if self.heap != d.heap {
                (self.srv_table, self.ui_table, self.uav_table, self.heap) = (None, None, None, d.heap);
            }
            if self.srv_table.is_none() {
                let mut main = [CpuHandle(0); SRVS - UI_SRVS.len()];
                let kept = (0..SRVS).filter(|r| !UI_SRVS.contains(r)).map(|r| self.srv[r]);
                main.iter_mut().zip(kept).for_each(|(to, v)| *to = v);
                self.srv_table = Some(d.table(device, frames, &main)?);
            }
            if self.ui_table.is_none() {
                let ui = UI_SRVS.map(|r| self.srv[r]);
                self.ui_table = Some(d.table(device, frames, &ui)?);
            }
            if self.uav_table.is_none() {
                self.uav_table = Some(d.table(device, frames, &self.uav)?);
            }
            if self.heap == d.heap {
                let (srv, ui, uav) = (self.srv_table, self.ui_table, self.uav_table);
                return Ok(Tables { srv: srv.expect("made"), ui: ui.expect("made"), uav: uav.expect("made") });
            }
        }
    }
}

/// Descriptor ranges of the registers t0..t100 in table order: those not in
/// [`UI_SRVS`] (`ui` false) or those in it (`ui` true), each run of
/// consecutive registers one range.
pub fn srv_ranges(ui: bool) -> Vec<DescriptorRange> {
    let mut out: Vec<DescriptorRange> = Vec::new();
    for (offset, r) in (0..SRVS).filter(|r| UI_SRVS.contains(r) == ui).enumerate() {
        let (r, offset) = (r as u32, offset as u32);
        match out.last_mut() {
            Some(last) if last.base_register + last.count == r => last.count += 1,
            _ => out.push(DescriptorRange { kind: RANGE_SRV, count: 1, base_register: r, space: 0, offset }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_views_match_what_the_shaders_declare() {
        // Every `TYPE<...> name : register(tN)` in shaders.hlsl: its null view is of that kind.
        let hlsl = include_str!("../gpu/shaders.hlsl");
        let mut seen = 0;
        for line in hlsl.lines().map(str::trim_start).filter(|l| !l.starts_with("//")) {
            let Some((decl, rest)) = line.split_once(": register(t") else { continue };
            let n: usize = rest.split(')').next().and_then(|n| n.parse().ok()).expect("a register number");
            let kind = match decl.split(['<', ' ']).next() {
                Some("Buffer") => SRV_BUFFER,
                Some("Texture2D") => SRV_TEXTURE2D,
                Some("Texture2DArray") => SRV_TEXTURE2DARRAY,
                other => panic!("t{n}: a {other:?} needs a null view kind here"),
            };
            assert!(n < SRVS, "t{n} is past the table's {SRVS} registers");
            assert_eq!(null_kind(n), kind, "t{n}: {line}");
            seen += 1;
        }
        assert!(seen > 50, "the declarations were found ({seen})");
        assert!(!hlsl.contains(&format!("register(u{UAVS})")), "a storage register past the table");
    }
}
