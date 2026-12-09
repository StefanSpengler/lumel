//! The shadow map: what it covers, its lookups against plain versions bit
//! for bit, the widened filter's weights, rebuilding and thread counts.

use super::*;
use crate::mesh::Mesh;
use crate::scene::{Material, Object, Scene};

/// A 2x2x2 box floating above a floor, with the sun almost straight up.
fn box_over_floor() -> (Scene, Vec<Mat4>) {
    let mut scene = Scene::default();
    scene.env.sun_dir = Vec3::new(0.0, 1.0, 0.1).normalize();
    let cube = scene.add_mesh(Mesh::cube(2.0));
    let floor = scene.add_mesh(Mesh::grid(10.0, 4));
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 2.0, 0.0).spinning(0.0, 1.0, 0.0));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
    let models = scene.objects.iter().map(|o| o.model_matrix(0.3)).collect();
    (scene, models)
}

/// Half the width the test maps cover, and how deep they reach along the sun.
const RADIUS: f32 = 18.0;
const RANGE: f32 = 72.0;
/// The normal offset and depth bias the tests look up with.
const OFFSETS: (f32, f32) = (0.05, 0.03 / RANGE);

/// The sun's view of `scene` over a `RADIUS` box around the origin.
fn build(map: &mut ShadowMap, scene: &Scene, models: &[Mat4], threads: usize) {
    let view = Mat4::look_at(scene.env.sun_dir * (RANGE * 0.5), Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0));
    let light_vp = Mat4::orthographic(-RADIUS, RADIUS, -RADIUS, RADIUS, 0.0, RANGE) * view;
    let add = |g: &mut TriangleList| g.add_scene(scene, models, |o| o.shadow_cells() > 0);
    map.draw(light_vp, threads, add, |i| (scene.objects[i].shadow_cells(), None));
}

#[test]
fn ground_under_a_box_is_shadowed_and_open_ground_is_lit() {
    let (scene, models) = box_over_floor();
    let mut map = ShadowMap::new(256);
    build(&mut map, &scene, &models, 2);
    for lookup in
        [|m: &ShadowMap, p| m.sample(p, Vec3::UP, OFFSETS), |m: &ShadowMap, p| m.sample_wide(p, Vec3::UP, OFFSETS, 2.5)]
    {
        assert!(lookup(&map, Vec3::ZERO) < 0.1, "under the box");
        assert!(lookup(&map, Vec3::new(6.0, 0.0, 6.0)) > 0.9, "open ground");
        assert!(lookup(&map, Vec3::new(0.0, 3.0, 0.0)) > 0.9, "top of the box itself");
    }
}

/// The plain lookup: every tap clamped, `f32::floor`, branches.
fn reference_sample(map: &ShadowMap, world: Vec3, normal: Vec3) -> f32 {
    let p = map.light_vp.transform(Vec4::point(world + normal * OFFSETS.0));
    let size = map.size as f32;
    let (u, v, depth) = ((p.x + 1.0) * 0.5 * size, (1.0 - p.y) * 0.5 * size, p.z * 0.5 + 0.5);
    if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || depth > 1.0 {
        return 1.0;
    }
    let (fx, fy) = (u - 0.5, v - 0.5);
    let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
    let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
    let (x0, y0, last) = (fx.floor() as isize - 1, fy.floor() as isize - 1, map.size as isize - 1);
    let mut lit = 0.0;
    for (j, weight_y) in wy.iter().enumerate() {
        let y = (y0 + j as isize).clamp(0, last) as usize;
        for (i, weight_x) in wx.iter().enumerate() {
            let x = (x0 + i as isize).clamp(0, last) as usize;
            if depth - OFFSETS.1 <= map.depth[y * map.size + x] {
                lit += weight_x * weight_y;
            }
        }
    }
    lit / 9.0
}

#[test]
fn lookups_match_the_plain_version_bit_for_bit() {
    let (scene, models) = box_over_floor();
    let mut map = ShadowMap::new(64);
    build(&mut map, &scene, &models, 3);
    // A grid over the whole map and past its border, at several heights.
    let r = RADIUS * 1.1;
    let mut checked = 0;
    for i in 0..=80 {
        for j in 0..=80 {
            for y in [0.0, 1.0, 2.9] {
                let p = Vec3::new(-r + 2.0 * r * i as f32 / 80.0, y, -r + 2.0 * r * j as f32 / 80.0);
                let n = Vec3::new(0.3, 0.9, 0.1).normalize();
                let want = reference_sample(&map, p, n);
                assert_eq!(map.sample(p, n, OFFSETS).to_bits(), want.to_bits(), "at {p:?}");
                // The four-lane lookup, with this point in each lane in turn.
                let k = checked % 4;
                let mut points = [Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::new(-30.0, 0.0, 0.0), p];
                points.swap(k, 3);
                let four = map.sample4(Vec3x4::new(points), Vec3x4::splat(n), OFFSETS).to_array();
                assert_eq!(four[k].to_bits(), want.to_bits(), "four lanes at {p:?}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 81 * 81 * 3);
}

#[test]
fn the_widened_filter_weighs_one_in_all_and_narrows_into_the_box() {
    for widen in [0.001, 0.5, 1.0, 2.37, 3.0] {
        for k in 0..50 {
            let at = 10.0 + k as f32 * 0.0217;
            let half = (BOX + widen) * 0.5;
            let (w, n) = wide_weights(at, floor(at - half), floor(at + half), widen);
            let sum: f32 = w[..n].iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "{widen} at {at}: {sum}");
            assert!(w[..n].iter().all(|&x| x >= -1e-7), "{w:?}");
        }
    }
    // Barely widened, it reads what the 3x3 box reads.
    let (scene, models) = box_over_floor();
    let mut map = ShadowMap::new(128);
    build(&mut map, &scene, &models, 2);
    for i in 0..200 {
        let p = Vec3::new(-3.0 + i as f32 * 0.031, 0.0, 0.4 - i as f32 * 0.007);
        let (a, b) = (map.sample(p, Vec3::UP, OFFSETS), map.sample_wide(p, Vec3::UP, OFFSETS, 1e-3));
        assert!((a - b).abs() < 2e-3, "{a} vs {b} at {p:?}");
    }
}

#[test]
fn rebuilding_leaves_nothing_of_the_last_build_behind() {
    let (scene, models) = box_over_floor();
    let mut fresh = ShadowMap::new(128);
    build(&mut fresh, &scene, &models, 3);
    // Earlier builds with the box elsewhere and other thread counts.
    let mut reused = ShadowMap::new(128);
    for (shift, threads) in [(-4.0, 1), (3.0, 7), (0.5, 2)] {
        let moved: Vec<Mat4> = models.iter().map(|m| Mat4::translation(Vec3::new(shift, 0.0, shift)) * *m).collect();
        build(&mut reused, &scene, &moved, threads);
    }
    build(&mut reused, &scene, &models, 5);
    assert!(fresh.depth.iter().zip(&reused.depth).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn same_map_for_any_thread_count() {
    let (scene, models) = box_over_floor();
    let (mut one, mut many) = (ShadowMap::new(128), ShadowMap::new(128));
    build(&mut one, &scene, &models, 1);
    build(&mut many, &scene, &models, 5);
    assert_eq!(one.depth, many.depth);
}
