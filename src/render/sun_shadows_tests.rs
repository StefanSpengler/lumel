//! The sun's shadows: every zone casts out to the distance, the same bits
//! for any thread count, shadows stay put as the camera moves, four-lane
//! lookups match one at a time.

use super::*;
use crate::mesh::Mesh;
use crate::scene::{Material, Object};

/// Boxes from 2 m to 140 m in front of a camera, on a floor that casts nothing.
pub(super) fn row_of_boxes() -> (Scene, Vec<Mat4>, Camera) {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(2.0));
    let floor = scene.add_mesh(Mesh::grid(200.0, 8));
    for d in [2.0, 8.0, 20.0, 45.0, 80.0, 140.0] {
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 1.0, -d));
    }
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
    let models = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
    (scene, models, Camera::new(Vec3::new(0.0, 3.0, 4.0)))
}

#[test]
fn every_box_out_to_the_distance_casts_a_shadow_and_none_past_it() {
    let (mut scene, models, camera) = row_of_boxes();
    scene.env.sun_dir = Vec3::new(0.0, 1.0, 0.2).normalize();
    let mut sun = SunShadows::default();
    assert_eq!(sun.sample(Vec3::ZERO, Vec3::UP), 1.0, "nothing drawn yet: lit");
    sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 3);
    // The shadow falls just beyond each box (the sun is a little behind the camera).
    for d in [2.0, 8.0, 20.0, 45.0, 80.0] {
        let under = sun.sample(Vec3::new(0.0, 0.0, -d - 0.5), Vec3::UP);
        assert!(under < 0.15, "{d} m: {under}");
        assert!(sun.sample(Vec3::new(6.0, 0.0, -d), Vec3::UP) > 0.99, "{d} m: beside it is lit");
    }
    // 140 m is past where shadows start fading (135 m): a weaker shadow.
    let far = sun.sample(Vec3::new(0.0, 0.0, -140.5), Vec3::UP);
    assert!(far > 0.15 && far < 0.9, "{far}");
    scene.env.shadow_distance = 60.0;
    sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 3);
    assert_eq!(sun.sample(Vec3::new(0.0, 0.0, -80.5), Vec3::UP), 1.0, "past the distance");
}

#[test]
fn several_cameras_keep_no_layers_one_camera_does() {
    // Each camera's zones lie elsewhere: a shared layer would be drawn whole every pane.
    let (scene, models, camera) = row_of_boxes();
    let other = Camera::new(Vec3::new(90.0, 3.0, 4.0));
    let mut sun = SunShadows::default();
    for _ in 0..12 {
        for c in [&camera, &other] {
            sun.forget();
            sun.build(&scene, &models, (c, 16.0 / 9.0), 0.0, 2);
        }
    }
    assert!(sun.layers.iter().all(Option::is_none), "several cameras: no layers");
    for _ in 0..12 {
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
    }
    assert!(sun.layers.iter().any(Option::is_some), "one camera: layers");
}

#[test]
fn a_layer_is_made_only_once_casters_hold_still() {
    // A single frame (a shot, a picture test) has nothing still: no layer to fill and copy.
    let (scene, models, camera) = row_of_boxes();
    let mut sun = SunShadows::default();
    for _ in 0..super::super::still::STILL_AFTER {
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
        assert!(sun.layers.iter().all(Option::is_none), "nothing still yet: no layers");
    }
    sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
    assert!(sun.layers.iter().any(Option::is_some), "the boxes hold still: layers");
}

#[test]
fn maps_are_the_same_bits_for_any_thread_count() {
    let (mut scene, _, camera) = row_of_boxes();
    scene.env.shadow_resolution = 512;
    let ball = scene.add_mesh(Mesh::uv_sphere(0.6, 16, 32));
    for k in 0..120 {
        let (x, y, z) = ((k % 12) as f32 * 1.5 - 9.0, 1.0 + (k % 3) as f32, -(k / 12) as f32 * 6.0 - 2.0);
        let mut o = Object::new(ball, Material::matte(Vec3::ONE)).at(x, y, z).spinning(0.2, 1.0, 0.0);
        o.shadow_opacity = if k % 5 == 0 { 0.5 } else { 1.0 };
        scene.add(o);
    }
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.4)).collect();
    let bits = |threads| {
        let mut sun = SunShadows::default();
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.4, threads);
        sun.map_bits()
    };
    let one = bits(1);
    let drawn = one.iter().flatten().filter(|&&d| d != f32::INFINITY.to_bits()).count();
    assert!(one.len() == 4 && drawn > 10_000, "{drawn} texels drawn");
    for threads in [3, 7, 16] {
        assert!(bits(threads) == one, "{threads} threads");
    }
}

#[test]
fn a_shadow_on_still_ground_stays_put_while_the_camera_moves_and_turns() {
    // Points along the edges of the near boxes' shadows: a map that moved
    // by part of a texel would change how much of each is lit (shimmer),
    // and so would a lighter shadow's 3x3 pattern sliding against the world.
    for opacity in [1.0, 0.5, 1.0 / 3.0] {
        stays_put(opacity);
    }
}

fn stays_put(opacity: f32) {
    let (mut scene, models, _) = row_of_boxes();
    scene.env.sun_dir = Vec3::new(0.3, 1.0, 0.2).normalize();
    scene.objects.iter_mut().for_each(|o| o.shadow_opacity = opacity);
    let points: Vec<Vec3> =
        (0..1000).map(|k| Vec3::new(-1.6 + (k % 40) as f32 * 0.0801, 0.0, -2.3 - (k / 40) as f32 * 0.131)).collect();
    let mut sun = SunShadows::default();
    let mut first: Vec<Option<(usize, f32)>> = vec![None; points.len()];
    let (mut compared, mut edges) = (0, 0);
    for step in 0..60 {
        let s = step as f32;
        let mut camera = Camera::new(Vec3::new(s * 0.0137, 3.0 + s * 0.0071, 4.0 - s * 0.0213));
        camera.rotate(s * 0.0029, -0.3 + s * 0.0011);
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
        let z = sun.zones();
        for (p, seen) in points.iter().zip(&mut first) {
            let depth = z.depth(*p);
            let Some((zone, 0.0)) = z.pick(depth).filter(|_| depth <= z.fade_from) else { continue };
            let lit = sun.sample(*p, Vec3::UP);
            match seen {
                Some((was_zone, was)) if *was_zone == zone => {
                    assert!((lit - *was).abs() < 1e-3, "{opacity}, step {step}: {p:?} went {was} -> {lit}");
                    compared += 1;
                }
                _ => *seen = Some((zone, lit)),
            }
            edges += (lit > 0.05 && lit < 0.95) as usize;
        }
    }
    assert!(compared > 10_000 && edges > 500, "{compared} compared, {edges} on soft edges");
}

#[test]
fn four_lanes_match_one_at_a_time_in_bands_fades_and_wide_zones() {
    let (mut scene, models, camera) = row_of_boxes();
    scene.env.shadow_softness = 0.15; // the near zones widen their filter
    let mut sun = SunShadows::default();
    sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
    let mut seed = 7u32;
    let mut rand = move |lo: f32, hi: f32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (hi - lo) * (seed >> 8) as f32 / (1 << 24) as f32
    };
    let n = Vec3::new(0.1, 0.95, 0.2).normalize();
    for _ in 0..3000 {
        // Four points close together (one quad), anywhere from 0 to 160 m.
        let d = rand(0.0, 160.0);
        let points: [Vec3; 4] = std::array::from_fn(|_| Vec3::new(rand(-3.0, 3.0), 0.0, -d + rand(-0.3, 0.3)));
        let four = sun.sample4(Vec3x4::new(points), Vec3x4::splat(n)).to_array();
        for (k, p) in points.iter().enumerate() {
            assert_eq!(four[k].to_bits(), sun.sample(*p, n).to_bits(), "at {p:?}");
        }
    }
}
