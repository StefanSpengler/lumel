use super::*;
use crate::math::Mat4;
use crate::mesh::Mesh;
use crate::render::lights::placed;
use crate::scene::{Light, LightShape, Material, Object, Scene};

/// A spot 4 m over a floor with a 2 m wide plate `gap` metres over the floor,
/// the light a disk of radius `size` (0: a plain spot).
fn scene(gap: f32, size: f32) -> Scene {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let floor = scene.add_mesh(Mesh::grid(20.0, 4));
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, gap, 0.0).scaled(2.0, 0.05, 2.0));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)));
    let mut spot = Light::spot(Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, -1.0, 0.0));
    (spot.range, spot.cone, spot.shadows) = (8.0, [30.0, 40.0], true);
    (spot.shape, spot.size) = (LightShape::Disk, [size, 0.0]);
    scene.lights.push(spot);
    scene
}

/// The shadow's edge along the floor from x = 0 outwards: the width of the
/// stretch where the light is neither nearly 0 nor nearly all there.
fn penumbra(gap: f32, size: f32) -> f32 {
    let scene = scene(gap, size);
    let mut spots = SpotShadows::default();
    let mut lamps = placed(&scene, 0.0);
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
    spots.update(&scene, 0.0, &models, &mut lamps, 2);
    let tile = lamps[0].shadow.unwrap();
    let share = |x: f32| {
        let p = Vec3::new(x, 0.0, 0.3);
        let to = lamps[0].at - p;
        // The mean over a few neighbours, so the fixed noise of one point doesn't count.
        let sum: f32 = (0..9)
            .map(|k| {
                let q = p + Vec3::new(0.0, 0.0, k as f32 * 0.013);
                let to = lamps[0].at - q;
                spots.lit_soft(tile, q, Vec3::UP, to.normalize(), to.length(), size)
            })
            .sum();
        let _ = to;
        sum / 9.0
    };
    let (mut first, mut last) = (None, None);
    let mut x = 0.0;
    while x < 6.0 {
        let s = share(x);
        if s > 0.1 && first.is_none() {
            first = Some(x);
        }
        if s > 0.9 && last.is_none() {
            last = Some(x);
        }
        x += 0.01;
    }
    last.unwrap_or(6.0) - first.unwrap_or(0.0)
}

#[test]
fn the_penumbra_widens_with_the_light_and_with_the_gap_to_the_floor() {
    let (small_near, small_far) = (penumbra(0.3, 0.1), penumbra(2.0, 0.1));
    let (big_near, big_far) = (penumbra(0.3, 0.6), penumbra(2.0, 0.6));
    eprintln!("penumbra widths: {small_near} {small_far} {big_near} {big_far}");
    assert!(big_near > 2.0 * small_near, "a bigger light, a softer edge: {big_near} vs {small_near}");
    assert!(big_far > 2.0 * small_far, "{big_far} vs {small_far}");
    assert!(small_far > 2.0 * small_near, "the higher plate, the softer shadow: {small_far} vs {small_near}");
    assert!(big_far > 2.0 * big_near, "{big_far} vs {big_near}");
    assert!(small_near < 0.25, "a plate nearly touching the floor keeps a sharp edge: {small_near}");
}

#[test]
fn the_noise_is_the_same_every_time_and_the_open_floor_is_fully_lit() {
    let s = scene(1.0, 0.4);
    let mut spots = SpotShadows::default();
    let mut lamps = placed(&s, 0.0);
    let models: Vec<Mat4> = s.objects.iter().map(|o| o.model_matrix(0.0)).collect();
    spots.update(&s, 0.0, &models, &mut lamps, 2);
    let p = Vec3::new(4.0 / 3.0, 0.0, 0.2); // under the plate's edge, seen from the spot
    let to = lamps[0].at - p;
    let a = spots.lit_soft(0, p, Vec3::UP, to.normalize(), to.length(), 0.4);
    let b = spots.lit_soft(0, p, Vec3::UP, to.normalize(), to.length(), 0.4);
    assert_eq!(a, b);
    assert!(a > 0.0 && a < 1.0, "inside the penumbra: {a}");
    let open = Vec3::new(4.0, 0.0, 0.0);
    let to = lamps[0].at - open;
    assert_eq!(spots.lit_soft(0, open, Vec3::UP, to.normalize(), to.length(), 0.4), 1.0);
    assert_eq!(hash(3, -4, 9), hash(3, -4, 9));
    assert!((0.0..1.0).contains(&hash(3, -4, 9)));
}

/// A pole thinner than the light's reach, under a wide rect light: its shadow is a faint smear. The blocker
/// search finds only a tap or two of it, and one at the pole's foot (a caster close to the floor, far off in the
/// map) once made the filter collapse and the point near black: a dotted line of specks.
#[test]
fn a_thin_poles_shadow_has_no_specks() {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let floor = scene.add_mesh(Mesh::grid(20.0, 4));
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(-1.3, 1.1, -0.6).scaled(0.18, 2.2, 0.18));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)));
    let mut spot = Light::spot(Vec3::new(0.0, 3.8, -0.4), Vec3::new(0.0, -1.0, 0.0));
    (spot.range, spot.cone, spot.shadows) = (14.0, [55.0, 70.0], true);
    (spot.shape, spot.size) = (LightShape::Rect, [3.2, 1.4]);
    scene.lights.push(spot);
    let mut spots = SpotShadows::default();
    let mut lamps = placed(&scene, 0.0);
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
    spots.update(&scene, 0.0, &models, &mut lamps, 2);
    let tile = lamps[0].shadow.unwrap();
    let soft = 1.15;
    // Along the shadow, from 0.6 m past the pole's foot: 14,000 points 7 mm apart.
    let mut worst = (1.0, 0.0, 0.0);
    let (mut jump, mut z) = (0.0f32, -0.95);
    while z < -0.55 {
        let (mut x, mut last) = (-3.2, None);
        while x < -1.9 {
            let q = Vec3::new(x, 0.0, z);
            let to = lamps[0].at - q;
            let s = spots.lit_soft(tile, q, Vec3::UP, to.normalize(), to.length(), soft);
            if s < worst.0 {
                worst = (s, x, z);
            }
            // Neighbouring points differ only by the fixed noise, never by a step.
            jump = jump.max(last.map_or(0.0, |l: f32| (s - l).abs()));
            last = Some(s);
            x += 0.007;
        }
        z += 0.007;
    }
    assert!(worst.0 > 0.6, "a speck: {worst:?}");
    assert!(jump < 0.15, "grain: neighbouring points differ by {jump}");
}
