//! The physical sky on the card (`render::sky_view`, `sky-model physical`).
//! The transmittance and multiple-scattering tables are the CPU's own texels
//! (`render::ambient` builds them only when the air changes), uploaded when
//! they change (t71, t72); the sky-view table is marched on the card by
//! `cs_sky_view` into t70, again only when the sun's rounded height, Mie's g
//! or the tables change, so a still sun costs nothing but the lookups. The
//! `Sky` constants (b10) say which sky `haze_color` and `sky_color` draw;
//! with the gradient they say only that. Slots t70 to t73 and b10 are bound
//! once per frame for every pixel shader and nothing else uses them.
//!
//! Aerial perspective (`render::aerial`): `cs_aerial` marches its table into
//! t73 (through u4) together with the sky-view table, from the same inputs,
//! so a camera that moves costs nothing; the lit shader's `aerial` reads it
//! before the fog. The renderers keep the tables (`gpu12::sky`, `gpuvk::sky`).

use crate::render::ambient::SkyLight;
use crate::render::atmosphere::{eye_radius, PER_KM};

/// The slot of the sky-view table; transmittance and multiple scattering are the next two.
pub const SLOT: u32 = 70;
/// The compute shader's output slot (u0-u4 are the meter's, bloom's, the
/// object scatter's and the card culling's).
pub const OUT_SLOT: u32 = 5;
/// `cs_aerial`'s output slot.
pub const AERIAL_OUT_SLOT: u32 = 6;

/// `shaders.hlsl`'s `Sky` constant buffer, byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct SkyConstants {
    pub physical: f32,
    pub bottom: f32,
    pub top: f32,
    pub eye: f32,
    pub scale: [f32; 3],
    pub mu_s: f32,
    pub sun: [f32; 3],
    pub disc: f32,
    pub rayleigh: [f32; 3],
    pub rayleigh_height: f32,
    pub ozone: [f32; 3],
    pub mie_height: f32,
    pub albedo: [f32; 3],
    pub mie_g: f32,
    pub mie_scattering: f32,
    pub mie_extinction: f32,
    pub disc_radius: f32,
    /// Km of air per metre to a surface (`aerial::per_metre`); 0: no aerial perspective.
    pub aerial: f32,
    pub ground: [f32; 3],
    pub pad2: f32,
}

impl SkyConstants {
    /// What the shaders need of `light`'s physical sky (`physical` 0 without one).
    pub fn new(light: &SkyLight) -> SkyConstants {
        let Some(p) = &light.physical else { return SkyConstants::default() };
        let a = &p.atmosphere;
        let v = |c: crate::math::Vec3| [c.x, c.y, c.z];
        let (scale, sun) = (p.scale(), a.sun);
        SkyConstants {
            physical: 1.0,
            bottom: a.planet_radius,
            top: a.planet_radius + a.height,
            eye: eye_radius(a),
            scale: v(scale),
            mu_s: p.sun_mu,
            sun: v(sun),
            disc: a.disc_brightness,
            rayleigh: v(a.rayleigh * PER_KM),
            rayleigh_height: a.rayleigh_height,
            ozone: v(a.ozone * PER_KM),
            mie_height: a.mie_height,
            albedo: v(a.ground_albedo),
            mie_g: a.mie_g,
            mie_scattering: a.mie_scattering * PER_KM,
            mie_extinction: a.mie_scattering * PER_KM + a.mie_absorption * PER_KM,
            disc_radius: a.sun_size.max(0.0) * (0.5 * std::f32::consts::PI / 180.0),
            aerial: crate::render::aerial::per_metre(a),
            ground: v(p.ground_sky),
            pad2: 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::aerial::AERIAL;
    use crate::render::atmosphere::{MULTI, TRANSMITTANCE};
    use crate::render::sky_view::VIEW;

    fn hlsl_has(line: &str) -> bool {
        include_str!("shaders.hlsl").contains(line)
    }

    #[test]
    fn the_sky_writes_through_its_own_unordered_slots_and_nothing_else_shares_one() {
        assert!(hlsl_has(&format!("sky_view_out : register(u{OUT_SLOT})")));
        assert!(hlsl_has(&format!("sky_aerial_out : register(u{AERIAL_OUT_SLOT})")));
        let hlsl = include_str!("shaders.hlsl");
        for slot in [OUT_SLOT, AERIAL_OUT_SLOT] {
            let uses = hlsl.matches(&format!("register(u{slot})")).count();
            assert_eq!(uses, 1, "u{slot} is declared {uses} times");
        }
    }

    #[test]
    fn the_sky_constants_match_the_hlsl_and_the_sizes_too() {
        let hlsl = include_str!("shaders.hlsl");
        let block = hlsl.split("cbuffer Sky").nth(1).and_then(|s| s.split("};").next()).expect("the Sky block");
        let block = block.split_once('{').expect("its fields").1;
        let code: String = block.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
        let floats: usize = code
            .split(';')
            .filter_map(|d| d.split_whitespace().next())
            .map(|ty| match ty {
                "float" => 1,
                "float3" => 3,
                _ => 0,
            })
            .sum();
        assert_eq!(floats * 4, std::mem::size_of::<SkyConstants>());
        for (name, n) in [
            ("SKY_VIEW_W", VIEW.0),
            ("SKY_VIEW_H", VIEW.1),
            ("SKY_VIEW_STEPS", VIEW.2),
            ("SKY_TRANS_W", TRANSMITTANCE.0),
            ("SKY_TRANS_H", TRANSMITTANCE.1),
            ("SKY_MULTI", MULTI),
            ("SKY_AERIAL_W", AERIAL.0),
            ("SKY_AERIAL_H", AERIAL.1),
            ("SKY_AERIAL_D", AERIAL.2),
            ("SKY_AERIAL_STEPS", AERIAL.3),
        ] {
            assert!(hlsl.contains(&format!("static const uint {name} = {n};")), "{name} {n}");
        }
    }
}
