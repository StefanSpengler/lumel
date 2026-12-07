//! Tests for the walking body's step: one per behaviour, platforms, squeezes, replays.

use super::*;
use crate::mesh::Mesh;
use crate::scene::{Material, Scene, Slide};

const DT: f32 = 1.0 / 60.0;
const GRAVITY: f32 = -20.0;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A box, `size` metres, its centre at `at`.
fn block(scene: &Scene, at: Vec3, size: Vec3) -> Object {
    let mesh = scene.objects.first().map_or_else(|| unreachable!(), |o| o.mesh);
    Object::new(mesh, Material::matte(Vec3::ONE)).at(at.x, at.y, at.z).scaled(size.x, size.y, size.z)
}

/// A world of boxes, every one solid, slot = place in the list.
struct World {
    objects: Vec<Object>,
    local: Aabb,
    solids: Solids,
}

impl World {
    fn new(objects: Vec<Object>) -> World {
        let local = Mesh::cube(1.0).bounds().unwrap();
        let reaches = objects.iter().enumerate().map(|(i, o)| (i as u32, reach(o, local))).collect();
        World { objects, local, solids: Solids::new(reaches) }
    }

    fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
        self.objects.get(slot as usize).map(|o| Shape::of(o, self.local, CollideAs::Box, time))
    }

    /// Step `i` (from time i*DT to (i+1)*DT), wanting to move at `velocity`.
    fn step(&self, body: &mut Body, velocity: Vec3, i: usize) -> Stepped {
        let (was, now) = (i as f32 * DT, (i + 1) as f32 * DT);
        let carried =
            body.standing_on.map_or(Carry::default(), |s| carry(&self.objects[s as usize], body.feet(), was, now));
        body.step(velocity, DT, carried, &self.solids, &|slot| self.shape(slot, now), &Settings::DEFAULT)
    }

    /// `steps` steps walking at `walk` (across) with gravity, from step `first`.
    fn walk(&self, body: &mut Body, walk: Vec3, first: usize, steps: usize) -> Vec<Stepped> {
        (first..first + steps).map(|i| self.step(body, v(walk.x, body.velocity.y + GRAVITY * DT, walk.z), i)).collect()
    }
}

/// The scene whose first object holds the box mesh the tests use.
fn scene() -> Scene {
    let mut s = Scene::default();
    let cube = s.add_mesh(Mesh::cube(1.0));
    s.add(Object::new(cube, Material::matte(Vec3::ONE)));
    s
}

/// A floor 40 m square with its top at y = 0.
fn floor(s: &Scene) -> Object {
    block(s, v(0.0, -0.5, 0.0), v(40.0, 1.0, 40.0))
}

fn body_at(feet: Vec3) -> Body {
    Body::new(Capsule::standing(feet + v(0.0, CONTACT_EPS, 0.0), BODY_RADIUS, BODY_HEIGHT))
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn inside_any(world: &World, body: &Body, time: f32) -> bool {
    (0..world.objects.len() as u32).any(|s| overlaps(&body.capsule, &world.shape(s, time).unwrap()))
}

#[test]
fn a_fall_lands_on_the_floor_and_stops() {
    let s = scene();
    let world = World::new(vec![floor(&s)]);
    let mut body = body_at(v(0.0, 3.0, 0.0));
    world.walk(&mut body, Vec3::ZERO, 0, 120);
    assert_eq!((body.standing_on, body.velocity), (Some(0), Vec3::ZERO));
    assert!(close(body.feet().y, CONTACT_EPS, 1e-4), "{}", body.feet().y);
    // Standing on, it stays put.
    let before = body.capsule;
    world.walk(&mut body, Vec3::ZERO, 120, 300);
    assert_eq!(body.capsule, before);
}

#[test]
fn walking_into_a_wall_slides_along_it() {
    let s = scene();
    let world = World::new(vec![floor(&s), block(&s, v(3.0, 1.5, 0.0), v(1.0, 3.0, 30.0))]);
    let mut body = body_at(Vec3::ZERO);
    let touched: Vec<u32> =
        world.walk(&mut body, v(4.0, 0.0, 4.0), 0, 60).into_iter().flat_map(|s| s.touched).collect();
    assert!(touched.contains(&1));
    // Stopped at the wall across, carried on along it.
    assert!(close(body.capsule.a.x, 2.5 - BODY_RADIUS - CONTACT_EPS, 1e-3), "{:?}", body.capsule.a);
    assert!(close(body.capsule.a.z, 4.0, 1e-2), "{:?}", body.capsule.a);
    assert!(body.on_ground() && !inside_any(&world, &body, 1.0));
}

#[test]
fn a_corner_of_two_walls_stops_it() {
    let s = scene();
    let walls =
        vec![floor(&s), block(&s, v(3.0, 1.5, 0.0), v(1.0, 3.0, 30.0)), block(&s, v(0.0, 1.5, 3.0), v(30.0, 3.0, 1.0))];
    let world = World::new(walls);
    let mut body = body_at(Vec3::ZERO);
    world.walk(&mut body, v(4.0, 0.0, 3.0), 0, 90);
    let edge = 2.5 - BODY_RADIUS - CONTACT_EPS;
    assert!(close(body.capsule.a.x, edge, 1e-3) && close(body.capsule.a.z, edge, 1e-3), "{:?}", body.capsule.a);
    assert!(!inside_any(&world, &body, 1.5));
    // A narrow wedge (two walls 40 degrees apart): walking into it ends still, not jittering.
    let wall =
        |turn: f32| block(&s, v(4.0 * turn.cos(), 1.5, -4.0 * turn.sin()), v(8.0, 3.0, 0.4)).rotated(0.0, turn, 0.0);
    let world = World::new(vec![floor(&s), wall(0.35), wall(-0.35)]);
    let mut body = body_at(v(8.0, 0.0, 0.0));
    world.walk(&mut body, v(-4.0, 0.0, 0.3), 0, 120);
    let rest = body.capsule;
    world.walk(&mut body, v(-4.0, 0.0, 0.3), 120, 30);
    assert!((body.capsule.a - rest.a).length() < 1e-4, "{:?} -> {:?}", rest.a, body.capsule.a);
    assert!(!inside_any(&world, &body, 3.0));
    // Pressed into both walls, nothing is left of the run: it runs along their crease (upright).
    assert!(v(body.velocity.x, 0.0, body.velocity.z).length() < 1e-3, "{:?}", body.velocity);
}

/// A slope: a box turned `degrees` about z, its top surface through the origin.
fn slope(s: &Scene, degrees: f32) -> Object {
    let a = degrees.to_radians();
    // The box's top face centre is at its centre + 0.5 up its turned y axis.
    let up = v(-a.sin(), a.cos(), 0.0);
    let centre = up * -0.5;
    block(s, centre, v(30.0, 1.0, 30.0)).rotated(0.0, 0.0, a)
}

#[test]
fn standing_on_a_walkable_slope_does_not_creep() {
    let s = scene();
    let world = World::new(vec![slope(&s, 30.0)]);
    let mut body = body_at(v(0.0, 1.0, 0.0));
    world.walk(&mut body, Vec3::ZERO, 0, 60);
    assert!(body.on_ground());
    let settled = body.capsule.a;
    world.walk(&mut body, Vec3::ZERO, 60, 600);
    assert!((body.capsule.a - settled).length() < 1e-4, "{settled:?} -> {:?}", body.capsule.a);
}

#[test]
fn walks_up_a_walkable_slope_but_not_a_steep_one() {
    let s = scene();
    let gentle = World::new(vec![slope(&s, 30.0)]);
    let mut body = body_at(v(0.0, 1.0, 0.0));
    gentle.walk(&mut body, Vec3::ZERO, 0, 60);
    let y = body.capsule.a.y;
    // The slope rises towards +x.
    gentle.walk(&mut body, v(3.0, 0.0, 0.0), 60, 60);
    assert!(body.capsule.a.y > y + 1.0 && body.on_ground(), "{y} -> {:?}", body.capsule.a);
    // A floor, and a 60 degree slope rising from x = 0.
    let steep = World::new(vec![floor(&s), slope(&s, 60.0)]);
    let mut body = body_at(v(-3.0, 0.0, 0.0));
    let start = body.capsule.a;
    steep.walk(&mut body, v(3.0, 0.0, 0.0), 0, 120);
    assert!(body.capsule.a.x < 0.0 && body.on_ground(), "{:?}", body.capsule.a);
    assert!(body.capsule.a.y <= start.y + 0.05, "climbed a 60 degree slope: {start:?} -> {:?}", body.capsule.a);
}

/// The walk feel's ground: steps of 0.3 m, slopes up to 45 degrees.
const FEEL: Settings = Settings { step_height: 0.3, walkable: std::f32::consts::FRAC_1_SQRT_2, probe: 0.05 };

/// Walks along -x at `speed` for `steps` steps as the walk maths does (no
/// fall speed while on the ground); returns on_ground after each step.
fn walk_downhill(world: &World, body: &mut Body, speed: f32, steps: usize) -> Vec<bool> {
    (0..steps)
        .map(|i| {
            let fall = if body.on_ground() { 0.0 } else { body.velocity.y + GRAVITY * DT };
            let velocity = v(-speed, fall, 0.0);
            let t = i as f32 * DT;
            body.step(velocity, DT, Carry::default(), &world.solids, &|slot| world.shape(slot, t), &FEEL);
            body.on_ground()
        })
        .collect()
}

#[test]
fn walking_and_running_down_slopes_and_steps_stays_on_the_ground() {
    let s = scene();
    for degrees in [20.0, 35.0, 44.0] {
        let world = World::new(vec![slope(&s, degrees)]);
        for speed in [5.0, 9.0] {
            let mut body = body_at(v(0.0, 0.5, 0.0));
            world.walk(&mut body, Vec3::ZERO, 0, 60);
            let start = body.feet();
            let on = walk_downhill(&world, &mut body, speed, 40);
            assert!(on.iter().all(|&o| o), "{degrees} degrees at {speed} m/s: in the air at {:?}", on);
            assert!(body.feet().y < start.y - 1.0, "went down the slope: {start:?} -> {:?}", body.feet());
        }
    }
    // A 0.3 m step down: a top at y = 0 for x > 0, at -0.3 for x < 0.
    let step = |drop: f32| {
        World::new(vec![
            block(&s, v(10.0, -0.5, 0.0), v(20.0, 1.0, 20.0)),
            block(&s, v(-10.0, -0.5 - drop, 0.0), v(20.0, 1.0, 20.0)),
        ])
    };
    for speed in [5.0, 9.0] {
        let world = step(0.3);
        let mut body = body_at(v(1.0, 0.0, 0.0));
        world.walk(&mut body, Vec3::ZERO, 0, 10);
        assert!(walk_downhill(&world, &mut body, speed, 30).iter().all(|&o| o), "0.3 m step at {speed} m/s");
        assert_eq!(body.standing_on, Some(1));
        // 0.5 m down is a fall.
        let world = step(0.5);
        let mut body = body_at(v(1.0, 0.0, 0.0));
        world.walk(&mut body, Vec3::ZERO, 0, 10);
        assert!(walk_downhill(&world, &mut body, speed, 30).iter().any(|&o| !o), "0.5 m drop at {speed} m/s");
    }
}

#[test]
fn walking_straight_into_a_turned_wall_slides_along_it() {
    let s = scene();
    // A wall at 37 degrees to the walk (its sliding move rounds a hair into it).
    let wall = block(&s, v(0.0, 1.0, 0.0), v(5.0, 2.0, 0.4)).rotated(0.0, -36.87f32.to_radians(), 0.0);
    let world = World::new(vec![floor(&s), wall]);
    let mut body = body_at(v(-0.5, 0.0, -3.0));
    world.walk(&mut body, v(0.0, 0.0, 5.0), 0, 40);
    let stuck = body.capsule.a;
    world.walk(&mut body, v(0.0, 0.0, 5.0), 40, 20);
    // Along the wall's direction (0.8, 0, 0.6), at 5 m/s into it: 2.4 m/s along x.
    assert!(body.capsule.a.x > stuck.x + 0.6, "slides: {stuck:?} -> {:?}", body.capsule.a);
    assert!(!inside_any(&world, &body, 1.0) && body.on_ground());
}

#[test]
fn climbs_a_low_step_but_not_a_high_one() {
    let s = scene();
    for (height, climbs) in [(0.3, true), (0.5, false)] {
        let world = World::new(vec![floor(&s), block(&s, v(3.0, height * 0.5, 0.0), v(2.0, height, 4.0))]);
        let mut body = body_at(Vec3::ZERO);
        world.walk(&mut body, v(4.0, 0.0, 0.0), 0, 45);
        let on_top = body.capsule.a.x > 2.5 && close(body.feet().y, height + CONTACT_EPS, 1e-3);
        assert_eq!(on_top, climbs, "step {height}: {:?}", body.capsule.a);
        assert!(body.on_ground() && !inside_any(&world, &body, 1.0));
    }
}

#[test]
fn walking_down_small_steps_keeps_to_the_ground() {
    let s = scene();
    // Five 0.04 m steps down towards +x.
    let mut objects = vec![floor(&s)];
    for k in 0..5 {
        let top = 0.2 - 0.04 * k as f32;
        objects.push(block(&s, v(k as f32 + 0.5, top * 0.5, 0.0), v(1.0, top, 4.0)));
    }
    let world = World::new(objects);
    let mut body = body_at(v(0.0, 0.2, 0.0));
    for i in 0..90 {
        world.walk(&mut body, v(3.0, 0.0, 0.0), i, 1);
        assert!(body.on_ground(), "in the air at step {i}: {:?}", body.capsule.a);
    }
    assert!(body.capsule.a.x > 4.0);
}

/// A platform 4 x 0.5 x 4 sliding from `from` to `to` over `seconds`, back and forth.
fn platform(s: &Scene, from: Vec3, to: Vec3, seconds: f32) -> Object {
    let mut p = block(s, from, v(4.0, 0.5, 4.0));
    p.slide = Some(Box::new(Slide { to, seconds, repeat: true, done: 0.0, since: Some(0.0), turn: None }));
    p
}

#[test]
fn riding_a_moving_platform_for_600_steps_does_not_drift() {
    let s = scene();
    let world = World::new(vec![platform(&s, v(0.0, 1.0, 0.0), v(6.0, 3.0, -4.0), 2.5)]);
    let mut body = body_at(v(0.5, 1.25, 0.3));
    world.walk(&mut body, Vec3::ZERO, 0, 1);
    let offset = |body: &Body, step: usize| body.feet() - world.objects[0].position_at(step as f32 * DT);
    let start = offset(&body, 1);
    world.walk(&mut body, Vec3::ZERO, 1, 600);
    let drift = offset(&body, 601) - start;
    assert_eq!(body.standing_on, Some(0));
    assert!(drift.length() < 1e-4, "drifted {drift:?}");
}

#[test]
fn a_fast_rising_platform_lifts_the_body() {
    let s = scene();
    // 20 m/s up: a third of a metre a step.
    let world = World::new(vec![floor(&s), platform(&s, v(0.0, 0.25, 0.0), v(0.0, 20.25, 0.0), 1.0)]);
    let mut body = body_at(v(0.0, 0.5, 0.0));
    for i in 0..50 {
        world.walk(&mut body, Vec3::ZERO, i, 1);
        let now = (i + 1) as f32 * DT;
        assert!(!overlaps(&body.capsule, &world.shape(1, now).unwrap()), "inside the platform at step {i}");
        let top = world.objects[1].position_at(now).y + 0.25;
        assert!(close(body.feet().y, top + CONTACT_EPS, 2e-3), "step {i}: feet {} top {top}", body.feet().y);
    }
    assert_eq!(body.standing_on, Some(1));
}

#[test]
fn a_spinning_platform_turns_the_body_with_it() {
    let s = scene();
    let world = World::new(vec![block(&s, v(0.0, -0.25, 0.0), v(6.0, 0.5, 6.0)).spinning(0.0, 1.0, 0.0)]);
    let mut body = body_at(v(2.0, 0.0, 0.0));
    let mut yaw = 0.0;
    for i in 0..300 {
        yaw += world.walk(&mut body, Vec3::ZERO, i, 1)[0].yaw;
        let feet = body.feet();
        assert!(close(v(feet.x, 0.0, feet.z).length(), 2.0, 1e-3), "step {i}: {feet:?}");
    }
    // Turned with the platform: angle = spin x time (5 s, less the first step it landed in).
    let angle = (-body.feet().z).atan2(body.feet().x);
    assert!(close(yaw, 299.0 * DT, 1e-4), "{yaw}");
    assert!(
        close(angle.rem_euclid(std::f32::consts::TAU), (299.0 * DT).rem_euclid(std::f32::consts::TAU), 2e-3),
        "{angle}"
    );
}

#[test]
fn stepping_off_a_moving_platform_keeps_its_speed() {
    let s = scene();
    // Moving +x at 4 m/s.
    let world = World::new(vec![platform(&s, v(0.0, -0.25, 0.0), v(40.0, -0.25, 0.0), 10.0)]);
    let mut body = body_at(Vec3::ZERO);
    world.walk(&mut body, Vec3::ZERO, 0, 10);
    assert_eq!(body.standing_on, Some(0));
    // Jump.
    world.step(&mut body, v(0.0, 5.0, 0.0), 10);
    assert!(body.standing_on.is_none());
    assert!(close(body.velocity.x, 4.0, 1e-2), "{:?}", body.velocity);
}

#[test]
fn squeezed_against_a_wall_it_goes_back_to_safety() {
    let s = scene();
    // A pusher sliding +x towards a wall at x = 3, faster than walking out of the way.
    let mut pusher = block(&s, v(-2.0, 1.5, 0.0), v(1.0, 3.0, 6.0));
    let to = v(2.0, 1.5, 0.0);
    pusher.slide = Some(Box::new(Slide { to, seconds: 1.0, repeat: false, done: 0.0, since: Some(0.0), turn: None }));
    let world = World::new(vec![floor(&s), block(&s, v(3.0, 1.5, 0.0), v(1.0, 3.0, 6.0)), pusher]);
    let mut body = body_at(v(1.5, 0.0, 0.0));
    let mut squeezed = 0;
    for i in 0..90 {
        let safe = body.safe;
        let stepped = &world.walk(&mut body, Vec3::ZERO, i, 1)[0];
        if stepped.squeezed {
            squeezed += 1;
            assert_eq!(body.safe, safe, "a squeeze doesn't move the safe place");
        }
        assert!(!overlaps(&body.capsule, &world.shape(1, 0.0).unwrap()), "into the wall at step {i}");
    }
    assert!(squeezed > 0, "never squeezed");
}

#[test]
fn falling_out_of_the_world_is_reported() {
    let s = scene();
    let world = World::new(vec![floor(&s)]);
    let mut body = body_at(v(30.0, 0.0, 0.0));
    let fell = world.walk(&mut body, Vec3::ZERO, 0, 200).iter().position(|s| s.fell);
    assert!(matches!(fell, Some(i) if i > 60), "{fell:?}");
}

#[test]
fn the_same_1200_steps_give_the_same_body_twice() {
    let s = scene();
    let mut objects =
        vec![floor(&s), platform(&s, v(5.0, 0.5, 5.0), v(-5.0, 2.0, 5.0), 3.0), slope(&s, 25.0).at(0.0, -0.5, -8.0)];
    for k in 0..30 {
        let (x, z) = ((k % 6) as f32 * 3.0 - 8.0, (k / 6) as f32 * 3.0 - 6.0);
        objects.push(
            block(&s, v(x, 0.25 + (k % 3) as f32 * 0.15, z), v(1.0, 0.5 + (k % 3) as f32 * 0.3, 1.0))
                .rotated(0.0, k as f32, 0.0),
        );
    }
    let world = World::new(objects);
    let run = || {
        let mut body = body_at(v(0.0, 1.0, 0.0));
        let mut trace = Vec::new();
        for i in 0..1200 {
            let t = i as f32 * 0.013;
            let walk = v(t.sin() * 5.0, 0.0, (t * 0.7).cos() * 5.0);
            let jump = if i % 97 == 0 && body.on_ground() { 7.0 } else { body.velocity.y + GRAVITY * DT };
            let stepped = world.step(&mut body, v(walk.x, jump, walk.z), i);
            trace.push((body, stepped));
        }
        trace
    };
    let (a, b) = (run(), run());
    assert!(a == b, "two runs differ");
    let bits = |t: &[(Body, Stepped)]| {
        t.iter().map(|(b, _)| (b.capsule.a.x.to_bits(), b.capsule.a.y.to_bits())).collect::<Vec<_>>()
    };
    assert_eq!(bits(&a), bits(&b));
    assert!(
        a.iter().any(|(b, _)| b.standing_on == Some(1))
            || a.iter().filter(|(_, s)| !s.touched.is_empty()).count() > 100
    );
}
