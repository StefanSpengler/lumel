//! WASAPI, shared mode: finding the default speakers (`IMMDeviceEnumerator`,
//! `IMMDevice`), opening a float stereo 48 kHz stream on them
//! (`IAudioClient`, or `IAudioClient3`'s small periods when the device
//! already mixes in that format), writing into its buffer
//! (`IAudioRenderClient`), and hearing when the default device changes (an
//! `IMMNotificationClient` in `audio_watch`). Slots from `mmdeviceapi.h`,
//! `audioclient.h` and `propsys.h`.

use super::audio_thread::Event;
use super::com::{check, create, Com, Guid, HResult};
use std::ffi::c_void;

#[link(name = "ole32")]
extern "system" {
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        ctx: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> HResult;
    fn CoTaskMemFree(p: *mut c_void);
    fn PropVariantClear(p: *mut PropVariant) -> HResult;
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid { data1, data2, data3, data4 }
}

const CLSID_ENUMERATOR: Guid = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_ENUMERATOR: Guid = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_AUDIO_CLIENT: Guid = guid(0x1CB9AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
const IID_AUDIO_CLIENT3: Guid = guid(0x7ED4EE07, 0x8E67, 0x4CD4, [0x8C, 0x1A, 0x2B, 0x7A, 0x59, 0x87, 0xAD, 0x42]);
const IID_RENDER_CLIENT: Guid = guid(0xF294ACFC, 0x3146, 0x4483, [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2]);
pub(super) const IID_NOTIFICATION_CLIENT: Guid =
    guid(0x7991EEC9, 0x7E89, 0x4D85, [0x83, 0x90, 0x6C, 0x70, 0x3C, 0xEC, 0x60, 0xC0]);
pub(super) const IID_UNKNOWN: Guid = guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const FLOAT_SUBTYPE: Guid = guid(3, 0, 0x10, [0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
const FRIENDLY_NAME: PropertyKey =
    PropertyKey { fmtid: guid(0xA45C254E, 0xDF1C, 0x4EFD, [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0]), pid: 14 };

const CLSCTX_ALL: u32 = 0x17;
const RENDER: u32 = 0; // eRender
const CONSOLE: u32 = 0; // eConsole
const STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
const STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const VT_LPWSTR: u16 = 31;
/// The stream's buffer when not using small periods: 20 ms, in 100 ns units.
const BUFFER_100NS: i64 = 200_000;

/// `WAVEFORMATEX`: 18 bytes, packed.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct WaveFormatEx {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    block_align: u16,
    bits: u16,
    extra: u16,
}

/// `WAVEFORMATEXTENSIBLE`: 40 bytes, packed.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct WaveFormatExtensible {
    format: WaveFormatEx,
    valid_bits: u16,
    channel_mask: u32,
    sub_format: Guid,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}

/// `PROPVARIANT` (24 bytes on 64-bit): the type, then the value.
#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    value: *mut c_void,
    more: *mut c_void,
}

/// The system's list of audio devices.
pub struct Enumerator(Com);

impl Enumerator {
    pub fn new() -> Result<Enumerator, String> {
        create("CoCreateInstance(MMDeviceEnumerator)", |out| unsafe {
            CoCreateInstance(&CLSID_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_ENUMERATOR, out)
        })
        .map(Enumerator)
    }

    /// The default output for games and most sounds (render, console role).
    pub fn default_output(&self) -> Result<Device, String> {
        create("GetDefaultAudioEndpoint (no speakers or headphones?)", |out| unsafe {
            com_call!(self.0, 4, fn(u32, u32, *mut *mut c_void) -> HResult, RENDER, CONSOLE, out)
        })
        .map(Device)
    }

    /// `RegisterEndpointNotificationCallback` with an `IMMNotificationClient`.
    pub(super) fn register(&self, client: *mut c_void) -> Result<(), String> {
        check(
            unsafe { com_call!(self.0, 6, fn(*mut c_void) -> HResult, client) },
            "RegisterEndpointNotificationCallback",
        )
    }

    pub(super) fn unregister(&self, client: *mut c_void) {
        unsafe { com_call!(self.0, 7, fn(*mut c_void) -> HResult, client) };
    }
}

pub struct Device(Com);

impl Device {
    /// The name people see, like "Speakers (Realtek(R) Audio)".
    pub fn name(&self) -> String {
        let Ok(store) = create("OpenPropertyStore", |out| unsafe {
            com_call!(self.0, 4, fn(u32, *mut *mut c_void) -> HResult, 0, out)
        }) else {
            return "unknown device".into();
        };
        let mut v = PropVariant { vt: 0, reserved: [0; 3], value: std::ptr::null_mut(), more: std::ptr::null_mut() };
        let mut name = String::from("unknown device");
        unsafe {
            if com_call!(store, 5, fn(*const PropertyKey, *mut PropVariant) -> HResult, &FRIENDLY_NAME, &mut v) >= 0
                && v.vt == VT_LPWSTR
                && !v.value.is_null()
            {
                let p = v.value as *const u16;
                let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                name = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            }
            PropVariantClear(&mut v);
        }
        name
    }
}

/// An open, not yet started, float stereo 48 kHz stream that sets `event`
/// whenever it wants more frames.
pub struct Stream {
    client: Com,
    render: Com,
    /// Frames the device buffer holds.
    pub buffer_frames: u32,
    /// Frames per device period, when small periods were granted.
    pub period_frames: Option<u32>,
}

impl Stream {
    pub fn open(device: &Device, event: &Event) -> Result<Stream, String> {
        let activate = |iid: &Guid| {
            create("IMMDevice::Activate", |out| unsafe {
                com_call!(
                    device.0,
                    3,
                    fn(*const Guid, u32, *mut c_void, *mut *mut c_void) -> HResult,
                    iid,
                    CLSCTX_ALL,
                    std::ptr::null_mut(),
                    out
                )
            })
        };
        let small = activate(&IID_AUDIO_CLIENT3).ok().and_then(|c| small_periods(&c).map(|p| (c, p)));
        let (client, period_frames) = match small {
            Some((c, p)) => (c, Some(p)),
            None => {
                let c = activate(&IID_AUDIO_CLIENT)?;
                let format = WaveFormatEx {
                    tag: 3,
                    channels: 2,
                    rate: 48_000,
                    bytes_per_second: 48_000 * 8,
                    block_align: 8,
                    bits: 32,
                    extra: 0,
                };
                let flags = STREAMFLAGS_EVENTCALLBACK | STREAMFLAGS_AUTOCONVERTPCM | STREAMFLAGS_SRC_DEFAULT_QUALITY;
                check(
                    unsafe {
                        com_call!(
                            c,
                            3,
                            fn(u32, u32, i64, i64, *const WaveFormatEx, *const Guid) -> HResult,
                            0,
                            flags,
                            BUFFER_100NS,
                            0,
                            &format,
                            std::ptr::null()
                        )
                    },
                    "IAudioClient::Initialize",
                )?;
                (c, None)
            }
        };
        unsafe {
            check(com_call!(client, 13, fn(*mut c_void) -> HResult, event.raw()), "IAudioClient::SetEventHandle")?;
            let mut buffer_frames = 0u32;
            check(com_call!(client, 4, fn(*mut u32) -> HResult, &mut buffer_frames), "IAudioClient::GetBufferSize")?;
            let render = create("IAudioClient::GetService", |out| {
                com_call!(client, 14, fn(*const Guid, *mut *mut c_void) -> HResult, &IID_RENDER_CLIENT, out)
            })?;
            Ok(Stream { client, render, buffer_frames, period_frames })
        }
    }

    pub fn start(&self) -> Result<(), String> {
        check(unsafe { com_call!(self.client, 10, fn() -> HResult) }, "IAudioClient::Start")
    }

    pub fn stop(&self) {
        unsafe { com_call!(self.client, 11, fn() -> HResult) };
    }

    /// Frames the device can take now. An error means the device is gone.
    pub fn room(&self) -> Result<u32, HResult> {
        let mut padding = 0u32;
        let hr = unsafe { com_call!(self.client, 6, fn(*mut u32) -> HResult, &mut padding) };
        if hr < 0 {
            Err(hr)
        } else {
            Ok(self.buffer_frames.saturating_sub(padding))
        }
    }

    /// Lets `fill` write `frames` stereo frames into the device buffer.
    pub fn write(&self, frames: u32, fill: impl FnOnce(&mut [f32])) -> Result<(), HResult> {
        let mut data: *mut u8 = std::ptr::null_mut();
        unsafe {
            let hr = com_call!(self.render, 3, fn(u32, *mut *mut u8) -> HResult, frames, &mut data);
            if hr < 0 || data.is_null() {
                return Err(hr.min(-1));
            }
            fill(std::slice::from_raw_parts_mut(data as *mut f32, frames as usize * 2));
            let hr = com_call!(self.render, 4, fn(u32, u32) -> HResult, frames, 0);
            if hr < 0 {
                return Err(hr);
            }
        }
        Ok(())
    }
}

/// Opens `client` (an IAudioClient3) with the engine's smallest period, if
/// the engine already mixes float stereo at 48 kHz (small periods can't
/// convert formats). Returns the period in frames.
fn small_periods(client: &Com) -> Option<u32> {
    unsafe {
        let mut mix: *mut WaveFormatEx = std::ptr::null_mut();
        if com_call!(client, 8, fn(*mut *mut WaveFormatEx) -> HResult, &mut mix) < 0 || mix.is_null() {
            return None;
        }
        let f = std::ptr::read_unaligned(mix);
        let extensible_float = || {
            let e = std::ptr::read_unaligned(mix as *const WaveFormatExtensible);
            let sub_format = e.sub_format; // a copy: fields of a packed struct can't be borrowed
            sub_format == FLOAT_SUBTYPE
        };
        let (tag, extra) = (f.tag, f.extra);
        let float = tag == 3 || (tag == 0xFFFE && extra >= 22 && extensible_float());
        let (rate, channels, bits) = (f.rate, f.channels, f.bits);
        let mut result = None;
        if float && rate == 48_000 && channels == 2 && bits == 32 {
            let (mut default, mut fundamental, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
            let ok = com_call!(
                client,
                18,
                fn(*const WaveFormatEx, *mut u32, *mut u32, *mut u32, *mut u32) -> HResult,
                mix,
                &mut default,
                &mut fundamental,
                &mut min,
                &mut max
            ) >= 0;
            if ok
                && min > 0
                && com_call!(
                    client,
                    20,
                    fn(u32, u32, *const WaveFormatEx, *const Guid) -> HResult,
                    STREAMFLAGS_EVENTCALLBACK,
                    min,
                    mix,
                    std::ptr::null()
                ) >= 0
            {
                result = Some(min);
            }
        }
        CoTaskMemFree(mix as *mut c_void);
        result
    }
}
