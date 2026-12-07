//! How long a physics step takes with many bodies: 500 and 2000 boxes
//! dropped as a block onto a floor, falling into a pile, 5 seconds (300
//! steps). Prints ms a step (the mean over the run, and the slowest step),
//! median of 5 runs. Ignored (a timing, not a check):
//! `cargo test --release --test physics_speed -- --ignored --nocapture`.

use lumel::collision::{boxes_meet, Obb, Shape};
use lumel::math::{Aabb, Vec3};
use lumel::physics::{Desc, Form, Part, Quat, Statics, World};
use std::time::Instant;

struct Floor(Obb);

impl Statics for Floor {
    fn near(&self, area: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        if boxes_meet(&Shape::Box(self.0).bounds(), area) {
            out.push(1_000_000);
        }
    }
    fn shape(&self, _: u32) -> Option<Shape> {
        Some(Shape::Box(self.0))
    }
    fn surface(&self, _: u32) -> (f32, f32) {
        (0.6, 0.0)
    }
    fn velocity(&self, _: u32, _: Vec3) -> Vec3 {
        Vec3::ZERO
    }
    fn moving(&self, _: &mut Vec<Aabb>) {}
}

/// (mean ms a step, slowest step ms) for `n` boxes.
fn run(n: u32) -> (f64, f64) {
    let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    let floor = Floor(Obb { center: Vec3::new(0.0, -0.5, 0.0), axes, half: Vec3::new(50.0, 0.5, 50.0) });
    let mut world = World::new();
    let side = 10;
    for i in 0..n {
        let (x, z, y) = (i % side, (i / side) % side, i / (side * side));
        let center = Vec3::new(x as f32 * 0.6 - 3.0, 1.0 + y as f32 * 0.6, z as f32 * 0.6 - 3.0);
        let turn = Quat::from_euler(Vec3::new(0.0, 0.1 * (i % 7) as f32, 0.05 * (i % 5) as f32));
        let part = Part { body: true, ..Part::default() };
        let d = Desc { form: Form::Box(Vec3::splat(0.25)), center, turn, velocity: Vec3::ZERO, spin: Vec3::ZERO, part };
        world.add(i, &d);
    }
    let (mut total, mut worst) = (0.0f64, 0.0f64);
    for _ in 0..300 {
        let t = Instant::now();
        world.step(1.0 / 60.0, &floor, None);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        total += ms;
        worst = worst.max(ms);
    }
    (total / 300.0, worst)
}

#[test]
#[ignore]
fn physics_step_times() {
    for n in [500, 2000] {
        let mut runs: Vec<(f64, f64)> = (0..5).map(|_| run(n)).collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let means: Vec<String> = runs.iter().map(|r| format!("{:.2}", r.0)).collect();
        println!(
            "{n} boxes: median {:.2} ms a step (runs {}), slowest step {:.2} ms",
            runs[2].0,
            means.join(" "),
            runs[2].1
        );
    }
}
