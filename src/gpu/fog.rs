//! The fog's light volume on the card (`render::fog_volume`, its notes):
//! built per pane after the sun's zones and before the lit pass, from the
//! same inputs as the CPU's. `cs_fog_light` works out every slice of every
//! column at once (the share it hides and its light gathered over the
//! three columns around it in its row, written through u7 into the
//! segments, slice by slice), then `cs_fog_sum` sums each column front to
//! back into the volume (t74), which the lit, see-through and sky shaders read
//! (`fogged`, `ps_sky`). The fog's numbers ride in the `Frame` constants
//! (`constants::fog_rows`; `fog_far` 0: no volume, the shaders take the
//! closed-form fog alone).
//!
//! Both buffers hold the whole picture's grid: a resize or another quality
//! makes them again (the old ones first), smaller as well as bigger, and a
//! frame whose fog needs no volume lets them go (`gpu12::fog`).

/// The volume's slot for the pixel shaders (the segments' is the next).
pub const SLOT: u32 = 74;
/// The segments' slot for `cs_fog_sum`.
pub const SEGMENTS_SLOT: u32 = 75;
/// Both passes' output slot (u0-u6: meter, bloom, scatter, culling, sky).
/// Direct3D 12's storage table reaches u7 for it (`gpu12::descriptors::UAVS`).
pub const OUT_SLOT: u32 = 7;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fog_writes_through_its_own_slots_and_nothing_else_shares_them() {
        let hlsl = include_str!("shaders.hlsl");
        assert!(hlsl.contains(&format!("fog_out : register(u{OUT_SLOT})")));
        assert!(hlsl.contains(&format!("fog_volume : register(t{SLOT})")));
        assert!(hlsl.contains(&format!("fog_segments : register(t{SEGMENTS_SLOT})")));
        for slot in [format!("u{OUT_SLOT}"), format!("t{SLOT}"), format!("t{SEGMENTS_SLOT}")] {
            let uses = hlsl.matches(&format!("register({slot})")).count();
            assert_eq!(uses, 1, "{slot} is declared {uses} times");
        }
    }
}
