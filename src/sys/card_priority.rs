//! The graphics card scheduler's priority for this process's work
//! (`D3DKMTSetProcessSchedulingPriorityClass`, gdi32, `d3dkmthk.h`): a
//! process's card work runs at normal priority whatever its processor
//! priority, so a timed run started ahead of other programs on the
//! processor asks for the same place on the card.

use super::win32::GetCurrentProcess;
use std::ffi::c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetPriorityClass(process: *mut c_void) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    /// 0 on success (`STATUS_INVALID_PARAMETER` was seen for a process that never touched the card).
    fn D3DKMTSetProcessSchedulingPriorityClass(process: *mut c_void, class: i32) -> i32;
}

/// Gives this process's card work the scheduling class matching its
/// processor priority class (`D3DKMT_SCHEDULINGPRIORITYCLASS`: idle 0 up to
/// real-time 5). Call it once the process has used the card. Returns the
/// class set, `None` if it didn't take.
pub fn match_card_priority() -> Option<i32> {
    // SAFETY: this process's pseudo handle and plain values.
    unsafe {
        let me = GetCurrentProcess();
        let class = match GetPriorityClass(me) {
            0x40 => 0,   // IDLE_PRIORITY_CLASS
            0x4000 => 1, // BELOW_NORMAL_PRIORITY_CLASS
            0x8000 => 3, // ABOVE_NORMAL_PRIORITY_CLASS
            0x80 => 4,   // HIGH_PRIORITY_CLASS
            0x100 => 5,  // REALTIME_PRIORITY_CLASS
            _ => 2,      // NORMAL_PRIORITY_CLASS
        };
        (D3DKMTSetProcessSchedulingPriorityClass(me, class) == 0).then_some(class)
    }
}
