//! Point lights and spotlights on a surface: where each light is this frame
//! ([`place`]) and what one light adds to one pixel ([`shine`]). Both
//! renderers use these numbers: the card gets the [`Lamp`]s as worked out
//! here and runs the same maths (`shine` in `shaders.hlsl`).
//!
//! The light at distance `d` is `brightness * window / max(d², 0.0001)`
//! with `window = saturate(1 - (d/range)^4)^2`: inverse square near the
//! light, fading smoothly to exactly 0 at `range` (glTF, Filament). A spot
//! multiplies that by `saturate(cos * scale + offset)^2`, a squared ramp
//! from its outer cone (0) to its inner cone (1). Only add, multiply,
//! divide and a square root in the loop, so the two renderers agree.
//! Diffuse light is `color * light * n·l` and the highlight is the
//! surface model's (`brdf`), as the sun's. A light with a size
//! (`light-shape`, `light-size`) goes to `area` instead; size 0 never does.

use super::area::Area;
use super::brdf::{d_ggx_pi, schlick_weight, v_smith};
use super::shading::Spec;
use super::spot_shadows::SpotShadows;
use crate::math::{Vec3, Vec4};
use crate::scene::{LightKind, Scene};

/// One light where it is this frame, ready to shade with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub at: Vec3,
    pub range: f32,
    /// The unit direction a spot shines (a point light's is unused).
    pub dir: Vec3,
    /// The cone ramp `saturate(cos * scale + offset)^2`; a point light has 0 and 1.
    pub scale: f32,
    /// Color times brightness.
    pub color: Vec3,
    pub offset: f32,
    /// `1 / range²`.
    pub inv_range2: f32,
    /// Its tile in the spot shadow maps, if it casts shadows (`spot_shadows`).
    pub shadow: Option<u8>,
    /// Its place in `Scene::lights`.
    pub index: u32,
    /// How strongly it lights the fog (`Light::volumetric`).
    pub volume: f32,
    /// Its size and shape, if it has a size (`area`); the fog still sees a point.
    pub area: Option<Area>,
}

/// Every light of `scene` that can light anything, where it is at `time`,
/// in scene order, into `lamps`. A light with no range, brightness or
/// color is left out.
pub fn place(scene: &Scene, time: f32, lamps: &mut Vec<Lamp>) {
    lamps.clear();
    for (index, l) in scene.lights.iter().enumerate() {
        let visible = l.range > 0.0 && l.brightness > 0.0 && l.range.is_finite() && l.brightness.is_finite();
        if !visible || l.color == Vec3::ZERO {
            continue;
        }
        let (at, aim) = match l.on.and_then(|i| scene.objects.get(i as usize)) {
            Some(o) => {
                let aim = o.turn_matrix(time).transform(Vec4::new(l.aim.x, l.aim.y, l.aim.z, 0.0)).xyz();
                (o.model_matrix(time).transform_point(l.at), aim)
            }
            None => (l.at, l.aim),
        };
        let dir = if aim.length() > 1e-6 { aim.normalize() } else { Vec3::new(0.0, -1.0, 0.0) };
        let (scale, offset) = match l.kind {
            LightKind::Point => (0.0, 1.0),
            LightKind::Spot => cone(l.cone),
        };
        lamps.push(Lamp {
            at,
            range: l.range,
            dir,
            scale,
            color: l.color * l.brightness,
            offset,
            inv_range2: 1.0 / (l.range * l.range),
            shadow: None,
            index: index as u32,
            volume: l.volumetric,
            area: Area::of(l, dir),
        });
    }
}

/// [`place`] into a new list.
#[cfg(test)]
pub fn placed(scene: &Scene, time: f32) -> Vec<Lamp> {
    let mut lamps = Vec::new();
    place(scene, time, &mut lamps);
    lamps
}

/// A spot's ramp from its cone in degrees (inner, outer): outer kept to 0
/// to 90, inner to 0 to outer.
pub fn cone([inner, outer]: [f32; 2]) -> (f32, f32) {
    let outer = outer.clamp(0.0, 90.0);
    let inner = inner.clamp(0.0, outer);
    let cos = |d: f32| (d as f64).to_radians().cos() as f32;
    let scale = 1.0 / (cos(inner) - cos(outer)).max(1e-4);
    (scale, -cos(outer) * scale)
}

/// How much of a light's brightness reaches `d2` (the distance squared)
/// away: the windowed inverse square. 0 at and past the range.
pub fn falloff(d2: f32, inv_range2: f32) -> f32 {
    falloff_window(d2, inv_range2) / d2.max(1e-4)
}

/// The window alone: 1 at the light, fading to exactly 0 at the range.
pub fn falloff_window(d2: f32, inv_range2: f32) -> f32 {
    let x = d2 * inv_range2;
    let w = (1.0 - x * x).clamp(0.0, 1.0);
    w * w
}

/// How much of a spot reaches a direction `cos` (the cosine from its aim).
pub fn spot(cos: f32, scale: f32, offset: f32) -> f32 {
    let a = (cos * scale + offset).clamp(0.0, 1.0);
    a * a
}

/// What `lamp` adds at `world` (unit normal `n`, unit `v` towards the eye):
/// the light for the diffuse part (multiplied by the surface's diffuse
/// color) and the highlight (before energy compensation, which the caller
/// applies). `None` when it adds nothing (out of range, facing away,
/// outside the cone or in its shadow), so the caller adds nothing.
pub fn shine(lamp: &Lamp, world: Vec3, n: Vec3, v: Vec3, spec: &Spec, spots: &SpotShadows) -> Option<(Vec3, Vec3)> {
    if let Some(area) = &lamp.area {
        return super::area::shine((lamp, area), world, (n, v), spec, spots);
    }
    let to = lamp.at - world;
    let d2 = to.dot(to);
    if d2 * lamp.inv_range2 >= 1.0 {
        return None;
    }
    let d = d2.sqrt();
    let l = to * (1.0 / d.max(1e-6));
    let n_dot_l = n.dot(l);
    if n_dot_l <= 0.0 {
        return None;
    }
    let k = falloff(d2, lamp.inv_range2) * spot(-l.dot(lamp.dir), lamp.scale, lamp.offset);
    if k <= 0.0 {
        return None;
    }
    let k = match lamp.shadow {
        Some(tile) => k * spots.lit(tile, world, n, l, d),
        None => k,
    };
    if k <= 0.0 {
        return None;
    }
    // The surface model (`brdf`), as the sun's in `shading::shade4`.
    let lit = lamp.color * (k * n_dot_l);
    let h = (l + v).normalize();
    let noh = n.dot(h).max(0.0);
    let voh = v.dot(h).max(0.0);
    let nxh = n.cross(h);
    let s = d_ggx_pi(noh, nxh.dot(nxh), spec.a) * v_smith(spec.nov, n_dot_l, spec.a2);
    let fresnel = spec.f0 + (Vec3::ONE - spec.f0) * schlick_weight(voh);
    Some((lit, fresnel * (lit * s)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Light, Material, Object};

    #[test]
    fn falloff_is_inverse_square_near_and_zero_at_the_range() {
        let inv = 1.0 / 100.0; // range 10
        let at_1m = falloff(1.0, inv);
        assert!((at_1m - (1.0 - 1e-4f32).powi(2)).abs() < 1e-6, "1 m: the brightness itself (barely windowed)");
        let at_2m = falloff(4.0, inv);
        assert!((at_2m - 0.25 * (1.0 - 0.0016f32).powi(2)).abs() < 1e-6, "{at_2m}");
        assert_eq!(falloff(100.0, inv), 0.0, "at the range");
        assert_eq!(falloff(150.0, inv), 0.0, "past it");
        assert!(falloff(99.0, inv) > 0.0 && falloff(99.0, inv) < 1e-5, "fades to nothing, no hard edge");
        assert_eq!(falloff(0.0, inv), 1e4, "at the light itself: capped by the 1 cm minimum");
    }

    #[test]
    fn the_cone_ramps_from_the_outer_edge_to_the_inner_one() {
        let (scale, offset) = cone([30.0, 45.0]);
        let at = |deg: f32| spot((deg as f64).to_radians().cos() as f32, scale, offset);
        assert_eq!(at(0.0), 1.0);
        assert!((at(30.0) - 1.0).abs() < 1e-4, "full inside the inner cone");
        assert_eq!(at(46.0), 0.0, "nothing outside the outer one");
        let half = at(37.5);
        assert!(half > 0.2 && half < 0.3, "squared ramp: about a quarter halfway, {half}");
        // Inner past outer is kept at outer: a hard edge, not a flipped ramp.
        let (s, o) = cone([60.0, 40.0]);
        assert_eq!(spot(0.8, s, o), 1.0);
    }

    #[test]
    fn a_light_on_an_object_moves_and_turns_with_it() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0).spinning(0.0, 1.0, 0.0));
        let mut on = Light::spot(Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        on.on = Some(0);
        scene.lights =
            vec![on, Light::point(Vec3::new(9.0, 9.0, 9.0)), Light { range: 0.0, ..Light::point(Vec3::ZERO) }];
        let lamps = placed(&scene, std::f32::consts::FRAC_PI_2);
        assert_eq!(lamps.len(), 2, "no range: left out");
        assert!((lamps[0].at - Vec3::new(1.0, 2.0, 2.5)).length() < 1e-5, "{:?}", lamps[0].at);
        assert!((lamps[0].dir - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5, "{:?}", lamps[0].dir);
        assert_eq!((lamps[1].at, lamps[1].index, lamps[1].scale, lamps[1].offset), (Vec3::splat(9.0), 1, 0.0, 1.0));
    }

    #[test]
    fn a_light_lights_what_faces_it_within_its_range() {
        let mut scene = Scene::default();
        scene.lights.push(Light::point(Vec3::new(0.0, 2.0, 0.0)));
        let lamp = placed(&scene, 0.0)[0];
        let mat = Spec { f0: Vec3::splat(0.04), a: 0.25, a2: 0.0625, nov: 1.0 };
        let v = Vec3::UP;
        let none = SpotShadows::default();
        let (d, _) = shine(&lamp, Vec3::ZERO, Vec3::UP, v, &mat, &none).unwrap();
        // Brightness 10 at 2 m: 10 / 4, times the window (1 - 0.04^2)^2.
        assert!((d.x - 2.5 * (1.0 - 0.0016f32).powi(2)).abs() < 1e-5, "{d:?}");
        assert!(shine(&lamp, Vec3::ZERO, -Vec3::UP, v, &mat, &none).is_none(), "facing away");
        assert!(shine(&lamp, Vec3::new(20.0, 0.0, 0.0), Vec3::UP, v, &mat, &none).is_none(), "out of range");
    }
}
