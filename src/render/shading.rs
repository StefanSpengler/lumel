//! Lighting for visible pixels. Pure function of its inputs: the sun (with
//! shadow), the point lights and spotlights of the pixel's cluster
//! (`lights`, `clusters`), the sky's light (`ambient`: diffuse from its
//! harmonics, specular from the reflected sky; ambient occlusion, when on,
//! dims only these two, and contact shadows only the sun: `screen_shadows`), the light the surface gives
//! itself, then distance fog. Every light goes through one surface model,
//! `brdf` (glTF's metal/roughness: Lambert, GGX, Smith, Schlick, energy
//! compensation). Returns linear HDR color; `tone` makes it displayable.
//!
//! What a pixel's surface is comes in as [`Surf4`] (base color, metallic,
//! roughness, occlusion, light given, the normal map's normal) from
//! `surface`, and the object's row of the material table
//! (`materials::MaterialRow`) for what doesn't vary across it.
//!
//! The renderer runs [`shade4`], four pixels at once. `shade` (tests only)
//! is the same math for one pixel, written plainly; tests hold `shade4` to
//! it bit for bit, so change both together.

use super::ambient::{self, SkyLight};
use super::bounce::Volume;
use super::brdf::{self, clamp_roughness, d_ggx_pi, energy_compensation, schlick_weight, v_smith, MIN_NOV};
use super::clusters::LightGrid;
use super::lanes::{Vec3x4, F4};
use super::materials::MaterialRow;
#[cfg(test)]
use super::raster::Fragment;
use super::screen_shadows::Lookup;
use super::sky;
use super::spot_shadows::SpotShadows;
use super::sun_shadows::SunShadows;
use crate::math::Vec3;
use crate::scene::Environment;
#[cfg(test)]
use crate::scene::Material;

/// Everything shading needs besides the material and the pixel itself.
#[derive(Clone, Copy)]
pub struct ShadeContext<'a> {
    pub env: &'a Environment,
    /// The sky's light (`ambient`), up to date with `env`.
    pub sky: &'a SkyLight,
    /// Camera position.
    pub eye: Vec3,
    /// `None` when shadows are off.
    pub shadow: Option<&'a SunShadows>,
    /// The view's point lights and spotlights, and the shadowed spots'
    /// tiles; `None` when the scene has none.
    pub lights: Option<(&'a LightGrid, &'a SpotShadows)>,
    /// An orthographic camera's unit forward (`Camera::parallel`): every
    /// pixel then looks along it from the camera's plane, so the way to the
    /// eye is `eye - world` cut down to its part along `forward`.
    pub parallel: Option<Vec3>,
    /// The view's ambient occlusion and contact shadows (`screen_shadows`),
    /// when on: the first on the sky's light, the second on the sun.
    pub screen: Option<&'a Lookup<'a>>,
    /// The fog's light volume of this view (`fog_volume`), when it scatters light.
    pub fog: Option<&'a super::fog_volume::FogVolume>,
    /// Bounce light's probes (`bounce`), while on: they replace the sky light inside their box.
    pub bounce: Option<&'a Volume>,
}

/// The light from around (`fill`, before occlusion) at four pixels: the
/// sky light `sky`, or inside the bounce volume what its probes hold.
#[inline]
fn around4(ctx: &ShadeContext, sky: Vec3x4, world: Vec3x4, geo: Vec3x4, n: Vec3x4, v: Vec3x4) -> Vec3x4 {
    let Some(volume) = ctx.bounce else { return sky };
    Vec3x4::new(std::array::from_fn(|k| {
        let s = sky.lane(k);
        match volume.sample(world.lane(k), geo.lane(k), n.lane(k), v.lane(k)) {
            Some((e, keep)) => s.lerp(e, keep),
            None => s,
        }
    }))
}

impl ShadeContext<'_> {
    /// From a surface point to where its pixel looks from (see `parallel`).
    pub fn eye_offset(&self, world: Vec3) -> Vec3 {
        let to_eye = self.eye - world;
        match self.parallel {
            None => to_eye,
            Some(f) => f * to_eye.dot(f),
        }
    }
}

/// Four pixels' surface, as `surface` reads it.
#[derive(Clone, Copy, Debug)]
pub struct Surf4 {
    /// Base color (a metal's reflection color).
    pub albedo: Vec3x4,
    pub metallic: F4,
    /// Perceptual, before shading's clamp.
    pub roughness: F4,
    /// How much of the sky's light reaches it, 0 to 1.
    pub occlusion: F4,
    /// The light it gives off.
    pub glow: Vec3x4,
    /// The normal map's normal (unit, world space); `None`: the interpolated normal.
    pub normal: Option<Vec3x4>,
}

impl Surf4 {
    /// An unmapped surface: the row's finish everywhere, base colors `albedo`.
    pub fn plain(row: &MaterialRow, albedo: Vec3x4) -> Surf4 {
        Surf4 {
            albedo,
            metallic: F4::splat(row.metallic()),
            roughness: F4::splat(row.roughness()),
            occlusion: F4::splat(1.0),
            glow: Vec3x4::splat(row.glow()),
            normal: None,
        }
    }
}

/// What one light's highlight needs of a pixel (`lights::shine`).
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub f0: Vec3,
    /// `α` (perceptual roughness squared) and `α²`.
    pub a: f32,
    pub a2: f32,
    /// `n·v`, kept at least `MIN_NOV`.
    pub nov: f32,
}

/// `Vec3::cross` for four vectors, the same operations.
#[inline(always)]
fn cross4(a: Vec3x4, b: Vec3x4) -> Vec3x4 {
    Vec3x4 { x: a.y * b.z - a.z * b.y, y: a.z * b.x - a.x * b.z, z: a.x * b.y - a.y * b.x }
}

/// The sky's specular light an occlusion of `ao` lets through at `n·v` and
/// perceptual roughness `r` (Lagarde's fit, as Filament): exactly 1 without
/// occlusion, so unmapped surfaces never take its `pow`.
pub fn specular_occlusion(nov: f32, ao: f32, r: f32) -> f32 {
    if ao >= 1.0 {
        return 1.0;
    }
    ((nov + ao).powf((-16.0 * r - 1.0).exp2()) - 1.0 + ao).clamp(0.0, 1.0)
}

/// Lights four pixels of one object at once: their world positions,
/// interpolated (not normalized) normals and surface in, linear HDR colors out.
pub fn shade4(ctx: &ShadeContext, row: &MaterialRow, world: Vec3x4, normal: Vec3x4, s: &Surf4) -> Vec3x4 {
    let env = ctx.env;
    let (zero, one) = (F4::splat(0.0), F4::splat(1.0));
    let geo = normal.normalize();
    let n = s.normal.unwrap_or(geo);
    let to_eye = Vec3x4::splat(ctx.eye) - world;
    let to_eye = match ctx.parallel {
        None => to_eye,
        Some(f) => Vec3x4::splat(f) * to_eye.dot(Vec3x4::splat(f)),
    };
    let dist = to_eye.length().max(F4::splat(1e-6));
    let v = to_eye * (one / dist);
    let nov = n.dot(v).max(F4::splat(MIN_NOV));

    let sun_dir = Vec3x4::splat(env.sun_dir);
    let nol = n.dot(sun_dir).max(zero);
    // Lanes facing away get no sun; the shadow map is only read if some lane faces it.
    let facing = nol.gt(zero);
    let sun = match ctx.shadow {
        Some(map) if nol.to_array().iter().any(|&l| l > 0.0) => facing.select(map.sample4(world, geo), zero),
        _ => facing.select(one, zero),
    };
    // The screen's own shadows: occlusion of the sky's light (the smaller of it and the map's), contact on the sun.
    let (occlusion, sun) = match ctx.screen {
        Some(screen) => {
            let (ao, contact) = screen.at4(world);
            (s.occlusion.min(ao), sun * contact)
        }
        None => (s.occlusion, sun),
    };

    let r = clamp_roughness(s.roughness);
    let a = r * r;
    let a2 = a * a;
    let m = s.metallic;
    let diffuse_color = s.albedo * (one - m);
    let refl = F4::splat(row.reflectance());
    let f0 =
        Vec3x4 { x: brdf::f0(s.albedo.x, m, refl), y: brdf::f0(s.albedo.y, m, refl), z: brdf::f0(s.albedo.z, m, refl) };
    let dfg = brdf::dfg().lookup4(nov, r);
    let comp = Vec3x4 {
        x: energy_compensation(f0.x, dfg),
        y: energy_compensation(f0.y, dfg),
        z: energy_compensation(f0.z, dfg),
    };

    // The sun.
    let h = (sun_dir + v).normalize();
    let noh = n.dot(h).max(zero);
    let voh = v.dot(h).max(zero);
    let nxh = cross4(n, h);
    let spec = d_ggx_pi(noh, nxh.dot(nxh), a) * v_smith(nov, nol, a2);
    let fresnel = f0 + (Vec3x4::splat(Vec3::ONE) - f0) * schlick_weight(voh);
    let sun_light = Vec3x4::splat(env.sun_color) * (nol * sun);
    let sky_fill = ctx.sky.irradiance4(n) * Vec3x4::splat(env.ambient);
    let fill = around4(ctx, sky_fill, world, geo, n, v) * occlusion;
    let mut color = diffuse_color * (fill + sun_light) + fresnel * comp * (sun_light * spec);

    if let Some((grid, spots)) = ctx.lights {
        // Each pixel its own cluster's lights, one at a time (as `shade`).
        let each: [(Vec3, Vec3); 4] = std::array::from_fn(|k| {
            let spec = Spec { f0: f0.lane(k), a: a.to_array()[k], a2: a2.to_array()[k], nov: nov.to_array()[k] };
            grid.shade(world.lane(k), n.lane(k), v.lane(k), &spec, spots)
        });
        let (light, shine) = (Vec3x4::new(each.map(|e| e.0)), Vec3x4::new(each.map(|e| e.1)));
        color = color + diffuse_color * light + shine * comp;
    }

    // The sky's reflection, faded where the bent normal reflects below the surface.
    let (sky_spec, mirrored) = ambient::specular_sky4(env, ctx.sky, n, v, a);
    let horizon = (one + mirrored.dot(geo)).min(one);
    let (nv, ao, rr) = (nov.to_array(), occlusion.to_array(), r.to_array());
    let occluded = F4::new(std::array::from_fn(|k| specular_occlusion(nv[k], ao[k], rr[k])));
    let env_f = f0 * dfg.0 + Vec3x4::splat(Vec3::ONE) * dfg.1;
    let reflected = sky_spec * Vec3x4::splat(env.sky_reflect) * env_f * comp;
    color = color + reflected * (occluded * (horizon * horizon)) + s.glow;

    let color = super::aerial::apply4(ctx.sky, color, -v, dist);
    if ctx.fog.is_some() || env.fog.falloff != 0.0 {
        // The fog's height or its light volume (`fog`), one pixel at a time.
        let haze = sky::haze4(env, ctx.sky, -v);
        let d = dist.to_array();
        return Vec3x4::new(std::array::from_fn(|k| {
            let (w, e) = (world.lane(k), world.lane(k) + to_eye.lane(k));
            super::fog::fogged(env, ctx.fog, (color.lane(k), haze.lane(k)), e, w, d[k])
        }));
    }
    let fog = one - (-dist * F4::splat(env.fog_density)).map(f32::exp);
    color.lerp(sky::haze4(env, ctx.sky, -v), fog)
}

/// [`shade4`] for one pixel of a plain or checkered `mat`, written plainly
/// (the sky's two lookups taken from their four-lane forms, which their own
/// tests hold to the one-direction ones).
#[cfg(test)]
pub fn shade(ctx: &ShadeContext, mat: &Material, frag: &Fragment) -> Vec3 {
    let env = ctx.env;
    let row = MaterialRow::of(mat);
    let geo = frag.normal.normalize();
    let n = geo;
    let to_eye = ctx.eye_offset(frag.world);
    let dist = to_eye.length().max(1e-6);
    let v = to_eye * (1.0 / dist);
    let nov = n.dot(v).max(MIN_NOV);

    let nol = n.dot(env.sun_dir).max(0.0);
    let sun = if nol > 0.0 { ctx.shadow.map_or(1.0, |s| s.sample(frag.world, geo)) } else { 0.0 };

    let r = clamp_roughness(row.roughness());
    let (a, m) = (r * r, row.metallic());
    let a2 = a * a;
    let albedo = mat.albedo_at(frag.world);
    let diffuse_color = albedo * (1.0 - m);
    let refl = row.reflectance();
    let f0 = Vec3::new(brdf::f0(albedo.x, m, refl), brdf::f0(albedo.y, m, refl), brdf::f0(albedo.z, m, refl));
    let dfg = brdf::dfg().lookup(nov, r);
    let comp =
        Vec3::new(energy_compensation(f0.x, dfg), energy_compensation(f0.y, dfg), energy_compensation(f0.z, dfg));

    let h = (env.sun_dir + v).normalize();
    let noh = n.dot(h).max(0.0);
    let voh = v.dot(h).max(0.0);
    let nxh = n.cross(h);
    let spec = d_ggx_pi(noh, nxh.dot(nxh), a) * v_smith(nov, nol, a2);
    let fresnel = f0 + (Vec3::ONE - f0) * schlick_weight(voh);
    let sun_light = env.sun_color * (nol * sun);
    let sky_fill = ctx.sky.irradiance(n) * env.ambient;
    let fill = match ctx.bounce.and_then(|b| b.sample(frag.world, geo, n, v)) {
        Some((e, keep)) => sky_fill.lerp(e, keep),
        None => sky_fill,
    } * 1.0;
    let mut color = diffuse_color * (fill + sun_light) + fresnel * comp * (sun_light * spec);

    if let Some((grid, spots)) = ctx.lights {
        let (light, shine) = grid.shade(frag.world, n, v, &Spec { f0, a, a2, nov }, spots);
        color = color + diffuse_color * light + shine * comp;
    }

    let one = |x: Vec3| Vec3x4::splat(x);
    let (sky_spec, mirrored) = ambient::specular_sky4(env, ctx.sky, one(n), one(v), F4::splat(a));
    let (sky_spec, mirrored) = (sky_spec.lane(0), mirrored.lane(0));
    let horizon = (1.0 + mirrored.dot(geo)).min(1.0);
    let occluded = specular_occlusion(nov, 1.0, r);
    let env_f = f0 * dfg.0 + Vec3::ONE * dfg.1;
    let reflected = sky_spec * env.sky_reflect * env_f * comp;
    color = color + reflected * (occluded * (horizon * horizon)) + row.glow();

    let color = match &ctx.sky.physical {
        Some(p) => super::aerial::apply(p, color, -v, dist),
        None => color,
    };
    let haze = sky::haze4(env, ctx.sky, one(-v)).lane(0);
    super::fog::fogged(env, ctx.fog, (color, haze), frag.world + to_eye, frag.world, dist)
}

#[cfg(test)]
#[path = "shading_tests.rs"]
mod tests;
