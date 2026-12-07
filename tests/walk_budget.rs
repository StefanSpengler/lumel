//! The walking body's step must fit its budget: 20 microseconds a step on
//! the stress world with every object solid (spinners included), a body
//! running through it. The budget was set from the measured sweep time
//! (0.19 microseconds a sweep with the box tree, about 8 sweeps a step).
//! The test proves it can fail: the same walk testing every object instead
//! of asking the tree (a planted slowdown) must break the budget.
//! Release builds only: a debug build is many times slower.

use lumel::collision::{carry, reach, Body, Capsule, Carry, CollideAs, Settings, Shape, Solids};
use lumel::demo::{build_stress, STRESS_OBJECTS};
use lumel::math::{Aabb, Vec3};
use lumel::scene::Object;
use std::time::Instant;

const BUDGET_US: f64 = 20.0;
const DT: f32 = 1.0 / 60.0;

struct Stress {
    objects: Vec<Object>,
    local: Vec<Aabb>,
    kind: Vec<CollideAs>,
}

impl Stress {
    fn new() -> Stress {
        let scene = build_stress(STRESS_OBJECTS);
        let local = scene.objects.iter().map(|o| scene.mesh(o.mesh).bounds().unwrap()).collect();
        // The stress world's meshes, in the order it adds them: cube, ball, ring, floor.
        let kind = scene
            .objects
            .iter()
            .map(|o| match o.mesh.index() {
                1 => CollideAs::Sphere,
                3 => CollideAs::Rect,
                _ => CollideAs::Box,
            })
            .collect();
        Stress { objects: scene.objects, local, kind }
    }

    fn solids(&self) -> Solids {
        Solids::new(
            self.objects.iter().zip(&self.local).enumerate().map(|(i, (o, l))| (i as u32, reach(o, *l))).collect(),
        )
    }

    /// Microseconds a step, on average over `steps` steps of a run across the world.
    fn walk(&self, solids: &Solids, steps: usize) -> f64 {
        let mut body = Body::new(Capsule::standing(Vec3::new(-150.0, 0.001, -120.0), 0.35, 1.8));
        let started = Instant::now();
        for i in 0..steps {
            let (was, now) = (i as f32 * DT, (i + 1) as f32 * DT);
            let shape = |slot: u32| {
                let s = slot as usize;
                Some(Shape::of(&self.objects[s], self.local[s], self.kind[s], now))
            };
            let carried =
                body.standing_on.map_or(Carry::default(), |s| carry(&self.objects[s as usize], body.feet(), was, now));
            let t = i as f32 * 0.01;
            let velocity = Vec3::new(5.0 + t.sin(), body.velocity.y - 20.0 * DT, 4.0 + (t * 0.7).cos());
            body.step(velocity, DT, carried, solids, &shape, &Settings::DEFAULT);
        }
        started.elapsed().as_secs_f64() * 1e6 / steps as f64
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
fn a_walk_step_fits_its_budget_on_the_stress_world() {
    if cfg!(debug_assertions) {
        eprintln!("skipped: the step budget is for release builds");
        return;
    }
    let world = Stress::new();
    let solids = world.solids();
    let tree = median((0..5).map(|_| world.walk(&solids, 2000)).collect());
    let slow = world.walk(&world.solids().testing_every_one(), 20);
    println!("step: {tree:.2} us with the tree, {slow:.0} us testing every object, budget {BUDGET_US} us");
    assert!(slow > BUDGET_US, "the planted slowdown ({slow:.1} us) fits the budget: the test can't fail");
    assert!(tree <= BUDGET_US, "a walk step takes {tree:.2} us, over the {BUDGET_US} us budget");
}
