//! Lighting for one visible pixel. Pure function of its inputs:
//! sky and ground fill light, sun light (with shadow), the sun's highlight,
//! a sky reflection that grows at grazing angles, then distance fog.
//! Returns linear HDR color; `post::encode` makes it displayable.

use super::raster::Fragment;
use super::shadow::ShadowMap;
use super::sky;
use crate::math::Vec3;
use crate::scene::{Environment, Material};

/// Everything shading needs besides the material and the pixel itself.
#[derive(Clone, Copy)]
pub struct ShadeContext<'a> {
    pub env: &'a Environment,
    /// Camera position.
    pub eye: Vec3,
    /// `None` when shadows are off.
    pub shadow: Option<&'a ShadowMap>,
}

pub fn shade(ctx: &ShadeContext, mat: &Material, frag: &Fragment) -> Vec3 {
    let env = ctx.env;
    let n = frag.normal.normalize();
    let to_eye = ctx.eye - frag.world;
    let dist = to_eye.length().max(1e-6);
    let v = to_eye * (1.0 / dist);

    // Sun: diffuse light, blocked by shadows.
    let n_dot_l = n.dot(env.sun_dir).max(0.0);
    let sun = if n_dot_l > 0.0 { ctx.shadow.map_or(1.0, |s| s.sample(frag.world, n)) } else { 0.0 };

    // Fill light: sky color from above, bounced ground color from below.
    let fill = env.ground_bounce.lerp(env.sky_ambient(), n.y * 0.5 + 0.5) * env.ambient;
    let diffuse = mat.albedo_at(frag.world) * (fill + env.sun_color * (n_dot_l * sun));

    // Sun highlight (Blinn-Phong).
    let half = (env.sun_dir + v).normalize();
    let highlight = env.sun_color * (n.dot(half).max(0.0).powf(mat.shininess) * mat.specular * sun);

    // Sky reflection, stronger at grazing angles (Schlick's Fresnel).
    let mut color = diffuse + highlight;
    if mat.reflectivity > 0.0 {
        let grazing = (1.0 - n.dot(v).max(0.0)).powi(5);
        let fresnel = mat.reflectivity + (1.0 - mat.reflectivity) * grazing;
        color = color * (1.0 - fresnel) + sky::sky_color(env, (-v).reflect(n)) * fresnel;
    }

    // Distance fog fades into the sky behind the surface.
    let fog = 1.0 - (-dist * env.fog_density).exp();
    color.lerp(sky::haze_color(env, -v), fog)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brightness(c: Vec3) -> f32 {
        c.x + c.y + c.z
    }

    fn frag_at_origin() -> Fragment {
        Fragment { world: Vec3::ZERO, normal: Vec3::UP }
    }

    #[test]
    fn surface_facing_the_sun_is_brighter_than_one_facing_away() {
        let env = Environment { fog_density: 0.0, ..Default::default() };
        let ctx = ShadeContext { env: &env, eye: Vec3::new(0.0, 5.0, 5.0), shadow: None };
        let mat = Material::matte(Vec3::splat(0.5));
        let lit = shade(&ctx, &mat, &Fragment { world: Vec3::ZERO, normal: env.sun_dir });
        let dark = shade(&ctx, &mat, &Fragment { world: Vec3::ZERO, normal: -env.sun_dir });
        assert!(brightness(lit) > 3.0 * brightness(dark), "{lit:?} vs {dark:?}");
        assert!(brightness(dark) > 0.0, "fill light keeps shadows from going black");
    }

    #[test]
    fn fog_turns_far_surfaces_into_sky() {
        let env = Environment { fog_density: 1.0, ..Default::default() };
        let ctx = ShadeContext { env: &env, eye: Vec3::new(0.0, 0.0, 100.0), shadow: None };
        let c = shade(&ctx, &Material::matte(Vec3::ZERO), &frag_at_origin());
        let sky = sky::haze_color(&env, Vec3::new(0.0, 0.0, -1.0));
        assert!((c - sky).length() < 1e-3, "{c:?} vs {sky:?}");
    }

    #[test]
    fn mirror_shows_the_sky() {
        let env = Environment { fog_density: 0.0, ..Default::default() };
        let ctx = ShadeContext { env: &env, eye: Vec3::new(0.0, 1.0, 0.0), shadow: None };
        let mirror = Material::matte(Vec3::ZERO).reflective(1.0);
        let c = shade(&ctx, &mirror, &frag_at_origin());
        let straight_up = sky::sky_color(&env, Vec3::UP);
        assert!((c - straight_up).length() < 1e-3, "{c:?} vs {straight_up:?}");
    }
}
