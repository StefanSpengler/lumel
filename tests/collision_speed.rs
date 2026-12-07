//! How long finding and sweeping what is near takes on the stress world with
//! every object solid, for each broadphase and for testing every object.
//! A capsule walks a path through the world one 60 Hz step at a time; each
//! step asks the broadphase for what its move passes and sweeps against
//! those. Rounds take the three in turns so a busy moment hits all alike.
//! Not part of the normal tests (it takes a while):
//!
//! ```text
//! cargo test --release --test collision_speed -- --ignored --nocapture
//! ```

use lumel::collision::{brute_force, sweep_all, Broadphase, Bvh, Capsule, CollideAs, Grid, Shape};
use lumel::demo::{build_stress, STRESS_OBJECTS};
use lumel::math::{Aabb, Vec3};
use std::hint::black_box;
use std::time::Instant;

const ROUNDS: usize = 15;

/// Every object as a solid shape at time 0: crates, pillars and rings as
/// boxes, balls as balls, the floor as a flat rectangle.
fn stress_shapes() -> Vec<Shape> {
    let scene = build_stress(STRESS_OBJECTS);
    scene
        .objects
        .iter()
        .map(|o| {
            let local = scene.mesh(o.mesh).bounds().unwrap();
            // The stress world's meshes, in the order it adds them: cube, ball, ring, floor.
            let as_ = match o.mesh.index() {
                1 => CollideAs::Sphere,
                3 => CollideAs::Rect,
                _ => CollideAs::Box,
            };
            Shape::of(o, local, as_, 0.0)
        })
        .collect()
}

/// One step of the walk: where the body is and how it moves (6 m/s, a 60 Hz step).
fn path() -> Vec<(Capsule, Vec3)> {
    // Standing on the floor, the contact distance above it, and pressed into it a little each step (gravity).
    let (from, to) = (Vec3::new(-190.0, 0.001, -150.0), Vec3::new(190.0, 0.001, 150.0));
    let steps = ((to - from).length() / 0.1) as usize;
    let motion = (to - from) * (1.0 / steps as f32);
    (0..steps)
        .map(|i| {
            let wobble = Vec3::new(0.0, 0.0, (i as f32 * 0.05).sin() * 3.0);
            (Capsule::standing(from + motion * i as f32 + wobble, 0.35, 1.8), motion + Vec3::new(0.0, -0.002, 0.0))
        })
        .collect()
}

/// Nanoseconds a step takes on average over the whole path, and how many hits (so the work isn't skipped).
fn walk(shapes: &[Shape], find: &mut dyn FnMut(&Aabb, &mut Vec<u32>)) -> (f64, usize) {
    let path = path();
    let (mut near, mut picked) = (Vec::new(), Vec::new());
    let mut hits = 0;
    let started = Instant::now();
    for (body, motion) in &path {
        find(&body.swept_bounds(*motion), &mut near);
        picked.clear();
        picked.extend(near.iter().map(|&i| shapes[i as usize]));
        if black_box(sweep_all(body, *motion, &picked)).is_some() {
            hits += 1;
        }
    }
    (started.elapsed().as_nanos() as f64 / path.len() as f64, hits)
}

/// A world unlike the stress world, for comparison: 3,000 boxes of very
/// mixed sizes (long walls, tall towers, crates, a few huge platforms) laid
/// out from a fixed-seed number stream.
fn mixed_shapes() -> Vec<Shape> {
    let mut seed = 5u64;
    let mut next = move |lo: f32, hi: f32| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        lo + (hi - lo) * ((seed >> 40) as f32 / (1u64 << 24) as f32)
    };
    let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    let mut shapes =
        vec![Shape::Rect(lumel::collision::Obb { center: Vec3::ZERO, axes, half: Vec3::new(220.0, 0.0, 220.0) })];
    for i in 0..3000 {
        let center = Vec3::new(next(-200.0, 200.0), next(0.0, 20.0), next(-200.0, 200.0));
        let half = match i % 10 {
            0 => Vec3::new(next(10.0, 40.0), 0.3, next(10.0, 40.0)),
            1 | 2 => Vec3::new(next(5.0, 30.0), next(1.0, 3.0), 0.2),
            3 => Vec3::new(1.0, next(5.0, 20.0), 1.0),
            _ => Vec3::new(next(0.2, 1.0), next(0.2, 1.0), next(0.2, 1.0)),
        };
        shapes.push(Shape::Box(lumel::collision::Obb { center, axes, half }));
    }
    shapes
}

fn median_and_spread(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[0], v[v.len() - 1])
}

#[test]
#[ignore]
fn broadphase_speed_on_the_stress_world() {
    race("stress world", stress_shapes());
}

#[test]
#[ignore]
fn broadphase_speed_on_mixed_sizes() {
    race("mixed sizes", mixed_shapes());
}

fn race(world: &str, shapes: Vec<Shape>) {
    println!("== {world}");
    let boxes: Vec<(u32, Aabb)> = shapes.iter().enumerate().map(|(i, s)| (i as u32, s.bounds())).collect();
    let built = Instant::now();
    let bvh = Bvh::build(boxes.clone());
    let bvh_build = built.elapsed().as_secs_f64() * 1000.0;
    let built = Instant::now();
    let grid = Grid::build(boxes.clone());
    let grid_build = built.elapsed().as_secs_f64() * 1000.0;
    let (mut t_bvh, mut t_grid, mut t_all) = (Vec::new(), Vec::new(), Vec::new());
    let mut hits = Vec::new();
    for _ in 0..ROUNDS {
        let (t, h1) = walk(&shapes, &mut |area, out| bvh.query(area, out));
        t_bvh.push(t);
        let (t, h2) = walk(&shapes, &mut |area, out| grid.query(area, out));
        t_grid.push(t);
        let (t, h3) = walk(&shapes, &mut |area, out| brute_force(&boxes, area, out));
        t_all.push(t);
        hits.push((h1, h2, h3));
    }
    assert!(hits.iter().all(|&(a, b, c)| a == b && b == c && a > 0), "{hits:?}");
    let mut near = Vec::new();
    let found: usize = path().iter().map(|(b, m)| (bvh.query(&b.swept_bounds(*m), &mut near), near.len()).1).sum();
    println!("{} solids, {} sweeps a walk, {} hit something, {ROUNDS} rounds", shapes.len(), path().len(), hits[0].0);
    println!("{:.2} objects near each sweep on average", found as f64 / path().len() as f64);
    println!("build: bvh {bvh_build:.2} ms, grid {grid_build:.2} ms");
    for (name, times) in [("bvh", t_bvh), ("grid", t_grid), ("every object", t_all)] {
        let (median, lo, hi) = median_and_spread(times);
        println!("{name}: median {:.2} us a sweep (spread {:.2} to {:.2})", median / 1000.0, lo / 1000.0, hi / 1000.0);
    }
}
