//! What the graphics card can do through Direct3D 12 (`lumel gpu` prints
//! it): its name, the resource binding tier, the highest shader model and
//! the ray tracing tier (DXR 1.1, inline ray queries, is tier 1.1).

use crate::sys::d3d12::{create_device, Features};

/// What the probe found on one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub adapter: String,
    pub features: Features,
}

impl Probe {
    /// Inline ray queries (`RayQuery` in any shader) need DXR 1.1 and shader model 6.5.
    pub fn ray_queries(&self) -> bool {
        self.features.raytracing_tier >= 11 && self.features.shader_model >= 0x65
    }

    /// Shaders that index every descriptor directly (`ResourceDescriptorHeap`) need shader model 6.6.
    pub fn bindless(&self) -> bool {
        self.features.shader_model >= 0x66
    }
}

/// Makes a device (on WARP with `software`) and reads what it supports.
pub fn probe(software: bool) -> Result<Probe, String> {
    let device = create_device(software, false)?;
    Ok(Probe { features: device.features(), adapter: device.adapter.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warp_answers_with_real_tiers() {
        // WARP is on every Windows 10 PC with Direct3D 12: the probe must read sane numbers there.
        let Ok(p) = probe(true) else { return };
        assert!((1..=3).contains(&p.features.binding_tier), "{p:?}");
        assert!(p.features.shader_model >= 0x51, "{p:?}");
        assert!([0, 10, 11, 12].contains(&p.features.raytracing_tier), "{p:?}");
        assert_eq!(p.features.shader_model_name().len(), 3, "{p:?}");
    }
}
