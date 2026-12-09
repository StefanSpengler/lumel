//! The composite slot: the one place lighting worked out as a picture of its
//! own (bounce light, reflections, ambient occlusion; ray traced or not) is
//! combined into the frame's light, after the lit pass, the sky and the
//! see-through objects, before the tone map. A pass like that replaces one
//! picture and the lit pass stays as it is. None exists yet, so the slot
//! leaves the light as it is and costs nothing; the card's is
//! `GpuRenderer::composite` (`gpu/foundations.rs`). Bounce light doesn't
//! need it: its probes are read per surface in the lit shading, where the
//! sky light was (`render::bounce`), so ambient occlusion darkens it there.

/// Combines the frame's lighting pictures into `light` (halves, `half`). None yet.
pub fn apply(light: &mut [u64]) {
    let _ = light;
}
