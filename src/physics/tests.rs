//! The world on its own, against still boxes: falling, stacking, bouncing,
//! friction, sleep and waking, the player's capped push, hits, and a pinned
//! hash of a fixed run (an exact replay).

use super::*;
use crate::collision::Obb;

const DT: f32 = 1.0 / 60.0;
/// Still solids get slots from here (bodies use small ones).
const FIRST_SOLID: u32 = 1000;

/// Still boxes as solids.
struct Solids(Vec<Obb>);

impl Statics for Solids {
    fn near(&self, area: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        let meets = |o: &Obb| crate::collision::boxes_meet(&Shape::Box(*o).bounds(), area);
        out.extend((0..self.0.len() as u32).filter(|&i| meets(&self.0[i as usize])).map(|i| FIRST_SOLID + i));
    }
    fn shape(&self, slot: u32) -> Option<Shape> {
        self.0.get((slot - FIRST_SOLID) as usize).map(|o| Shape::Box(*o))
    }
    fn surface(&self, _: u32) -> (f32, f32) {
        (DEFAULT_FRICTION, DEFAULT_BOUNCE)
    }
    fn velocity(&self, _: u32, _: Vec3) -> Vec3 {
        Vec3::ZERO
    }
    fn moving(&self, _: &mut Vec<Aabb>) {}
}

fn obb(center: Vec3, half: Vec3, turn: Quat) -> Obb {
    Obb { center, axes: turn.axes(), half }
}

/// A floor 40 m across whose top is at y = 0.
fn floor() -> Obb {
    obb(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0), Quat::IDENTITY)
}

fn cube(center: Vec3, half: f32) -> Desc {
    Desc {
        form: Form::Box(Vec3::splat(half)),
        center,
        turn: Quat::IDENTITY,
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
        part: Part { body: true, ..Part::default() },
        filter: Filter::DEFAULT,
    }
}

fn ball(center: Vec3, radius: f32, bounce: f32) -> Desc {
    Desc { form: Form::Ball(radius), part: Part { body: true, bounce, ..Part::default() }, ..cube(center, 0.5) }
}

fn run(world: &mut World, solids: &Solids, steps: usize) {
    for _ in 0..steps {
        world.step(DT, solids, None);
    }
}

#[test]
fn a_falling_body_follows_the_closed_form() {
    let mut world = World::new();
    world.add(0, &cube(Vec3::new(0.0, 100.0, 0.0), 0.5));
    run(&mut world, &Solids(vec![]), 60);
    let s = world.state(0).unwrap();
    // Four small steps a step, each speeding up then moving: y0 - g h^2 n(n+1)/2.
    let (g, h, n) = (9.81f32, DT / 4.0, 240.0f32);
    let exact = 100.0 - g * h * h * n * (n + 1.0) / 2.0;
    assert!((s.center.y - exact).abs() < 2e-3, "{} vs {exact}", s.center.y);
    // Within half a small step's speed of the continuous fall, 100 - g t^2 / 2.
    assert!((s.center.y - (100.0 - g / 2.0)).abs() <= g * h / 2.0 + 2e-3, "{}", s.center.y);
    assert!((s.velocity.y + g).abs() < 1e-3, "{:?}", s.velocity);
}

/// A tower of `n` cubes 0.5 m a side standing on the floor.
fn tower(n: u32) -> World {
    let mut world = World::new();
    for i in 0..n {
        world.add(i, &cube(Vec3::new(0.0, 0.25 + 0.5 * i as f32, 0.0), 0.25));
    }
    world
}

#[test]
fn a_ten_box_stack_stands_still_for_ten_seconds() {
    let solids = Solids(vec![floor()]);
    let mut world = tower(10);
    run(&mut world, &solids, 60);
    let settled: Vec<Vec3> = world.states().map(|s| s.center).collect();
    let mut worst = 0.0f32;
    for _ in 0..540 {
        world.step(DT, &solids, None);
        for (s, at) in world.states().zip(&settled) {
            worst = worst.max((s.center - *at).length());
        }
    }
    let top = world.state(9).unwrap();
    // Settling into the contacts' slop, then not a hair more.
    assert!((top.center.y - 4.75).abs() < 0.03, "the top sank or rose: {:?}", top.center);
    assert!(worst < 1e-3, "drifted {worst} m after settling");
    assert!(world.states().all(|s| !s.awake), "a still stack falls asleep");
}

#[test]
fn a_ball_bounces_by_its_bounce_and_a_dead_one_stays_down() {
    let solids = Solids(vec![floor()]);
    for (bounce, low, high) in [(0.5, 0.35, 0.65), (0.0, 0.0, 0.02)] {
        let mut world = World::new();
        world.add(0, &ball(Vec3::new(0.0, 2.25, 0.0), 0.25, bounce));
        let mut landed = false;
        let mut top = 0.0f32;
        for _ in 0..240 {
            world.step(DT, &solids, None);
            let s = world.state(0).unwrap();
            landed |= s.velocity.y > 0.0 || s.center.y < 0.3;
            if landed {
                top = top.max(s.center.y - 0.25);
            }
        }
        // From 2 m: back up to bounce^2 x 2 m.
        assert!(top >= low && top <= high, "bounce {bounce}: rose to {top}");
    }
}

/// A cube on a ramp turned 20 degrees; where it is after 2 seconds.
fn on_ramp(friction: f32) -> Vec3 {
    let angle = 20f32.to_radians();
    let turn = Quat::from_euler(Vec3::new(0.0, 0.0, angle));
    let ramp = obb(Vec3::ZERO, Vec3::new(5.0, 0.5, 2.0), turn);
    let up = turn.rotate(Vec3::UP);
    let mut world = World::new();
    let mut d = cube(up * 0.75, 0.25);
    (d.turn, d.part.friction) = (turn, friction);
    world.add(0, &d);
    run(&mut world, &Solids(vec![ramp]), 120);
    world.state(0).unwrap().center - up * 0.75
}

#[test]
fn friction_holds_a_box_on_a_ramp_and_ice_lets_it_slide() {
    // tan 20 degrees is 0.36: sqrt(0.6 x 0.6) holds, sqrt(0.6 x 0.05) doesn't.
    let held = on_ramp(0.6);
    assert!(held.length() < 0.01, "slid {held:?}");
    let slid = on_ramp(0.05);
    assert!(slid.x < -1.0, "on ice it slides down: {slid:?}");
}

#[test]
fn a_still_box_sleeps_and_a_falling_one_wakes_it() {
    let solids = Solids(vec![floor()]);
    let mut world = World::new();
    world.add(0, &cube(Vec3::new(0.0, 0.25, 0.0), 0.25));
    run(&mut world, &solids, 60);
    assert!(!world.state(0).unwrap().awake, "asleep after a second of rest");
    let before = world.state_hash();
    run(&mut world, &solids, 10);
    assert_eq!(world.state_hash(), before, "asleep, nothing changes");
    world.add(1, &cube(Vec3::new(0.1, 1.5, 0.0), 0.25));
    let mut woke = false;
    for _ in 0..60 {
        world.step(DT, &solids, None);
        woke |= world.state(0).unwrap().awake;
    }
    assert!(woke, "the falling box woke the sleeping one");
    run(&mut world, &solids, 120);
    assert!(world.states().all(|s| !s.awake), "both asleep again");
    let top = world.state(1).unwrap().center;
    assert!((top.y - 0.75).abs() < 0.02, "landed on top: {top:?}");
}

#[test]
fn the_player_pushes_up_to_its_cap_and_a_heavy_box_holds() {
    let solids = Solids(vec![floor()]);
    for (mass, moves) in [(20.0, true), (2000.0, false)] {
        let mut world = World::new();
        // A metre-wide crate: pushed below its middle, so it slides rather than tips.
        let mut d = cube(Vec3::new(0.0, 0.5, 0.0), 0.5);
        d.part.mass = Some(mass);
        world.add(0, &d);
        run(&mut world, &solids, 30);
        // The player's capsule touching the box's -x side, wanting to walk +x at 4 m/s.
        let mut feet = Vec3::new(-0.5 - 0.35 - 0.001, 0.0, 0.0);
        for _ in 0..60 {
            let capsule = Capsule::standing(feet, 0.35, 1.8);
            world.step(
                DT,
                &solids,
                Some(Pusher { capsule, velocity: Vec3::new(4.0, 0.0, 0.0), filter: Filter::DEFAULT }),
            );
            // The player follows the box (it is blocked by it in its own step).
            feet.x = world.state(0).unwrap().center.x - 0.5 - 0.35 - 0.001;
        }
        let x = world.state(0).unwrap().center.x;
        if moves {
            // 800 N against 0.6 x 20 kg x g = 118 N of friction: it goes about walking speed.
            assert!(x > 2.0, "a 20 kg box is pushed along: {x}");
        } else {
            // 800 N is less than 0.6 x 2000 kg x g: it stays (soft contacts let it creep a hair).
            assert!(x.abs() < 0.002, "a 2000 kg box holds: {x}");
        }
    }
}

#[test]
fn hits_name_each_new_touch_once_by_pair() {
    let solids = Solids(vec![floor()]);
    let mut world = World::new();
    world.add(3, &cube(Vec3::new(0.0, 0.5, 0.0), 0.25));
    world.add(4, &cube(Vec3::new(0.0, 1.5, 0.0), 0.25));
    let mut hits = Vec::new();
    for _ in 0..120 {
        world.step(DT, &solids, None);
        hits.extend(world.hits().iter().copied());
    }
    let pairs: Vec<(u32, u32)> = hits.iter().map(|h| (h.a, h.b)).collect();
    assert_eq!(pairs, [(3, FIRST_SOLID), (3, 4)], "{hits:?}");
    let on_floor = hits[0];
    assert!((on_floor.normal + Vec3::UP).length() < 1e-4, "from the box down to the floor: {on_floor:?}");
    assert!(on_floor.impulse > 0.0 && on_floor.point.y.abs() < 0.01, "{on_floor:?}");
}

#[test]
fn many_pairs_make_the_same_contacts_on_one_thread_or_many() {
    // 600 turned boxes and balls in a heap, half a second after the drop.
    let solids = Solids(vec![floor()]);
    let mut world = World::new();
    for i in 0..600u32 {
        let at =
            Vec3::new((i % 10) as f32 * 0.45 - 2.0, 0.4 + (i / 100) as f32 * 0.45, (i / 10 % 10) as f32 * 0.45 - 2.0);
        let mut d = if i % 5 == 4 { ball(at, 0.2, 0.3) } else { cube(at, 0.2) };
        d.turn = Quat::from_euler(Vec3::new(0.1 * i as f32, 0.37 * i as f32, 0.0));
        world.add(i, &d);
    }
    run(&mut world, &solids, 30);
    let boxes: Vec<(crate::math::Aabb, bool)> = world.bodies.iter().map(|b| (b.bounds(), true)).collect();
    let mut pairs = Vec::new();
    super::broad::pairs(&boxes, &mut Default::default(), &mut pairs);
    assert!(pairs.len() > 2000, "{} pairs", pairs.len());
    let found = |threads: usize| {
        let mut out = Vec::new();
        super::step::pair_contacts(&world.bodies, &pairs, &world.contacts, DT, threads, &mut out);
        format!("{out:?}")
    };
    let one = found(1);
    assert_eq!(found(3), one);
    assert_eq!(found(16), one);
}

#[test]
fn islands_on_many_cores_end_in_the_same_bits_as_one_thread() {
    // Nine piles apart (islands), some of which topple into each other, and loners falling.
    let world = |threads: usize| {
        let solids = Solids(vec![floor()]);
        let mut world = World::new();
        world.threads = threads;
        let mut slot = 0;
        for pile in 0..9u32 {
            let (px, pz) = ((pile % 3) as f32 * 1.6 - 1.6, (pile / 3) as f32 * 1.6 - 1.6);
            for k in 0..12u32 {
                let at = Vec3::new(px + (k % 2) as f32 * 0.1, 0.4 + k as f32 * 0.45, pz + (k % 3) as f32 * 0.05);
                let mut d = if (pile + k) % 5 == 4 { ball(at, 0.2, 0.3) } else { cube(at, 0.2) };
                d.turn = Quat::from_euler(Vec3::new(0.13 * k as f32, 0.29 * (pile + k) as f32, 0.0));
                world.add(slot, &d);
                slot += 1;
            }
        }
        for k in 0..20u32 {
            world.add(slot + k, &cube(Vec3::new(k as f32 * 0.7 - 7.0, 3.0 + k as f32, 6.0), 0.15));
        }
        let mut hashes = Vec::new();
        for _ in 0..240 {
            world.step(DT, &solids, None);
            hashes.push(world.state_hash());
        }
        hashes
    };
    let one = world(1);
    assert_eq!(world(4), one);
    assert_eq!(world(16), one);
}

/// Twenty boxes and balls dropped turned onto each other, 300 steps.
fn pile() -> World {
    let solids = Solids(vec![floor()]);
    let mut world = World::new();
    for i in 0..20u32 {
        let at = Vec3::new((i % 3) as f32 * 0.3 - 0.3, 0.5 + i as f32 * 0.6, (i % 2) as f32 * 0.2);
        let mut d = if i % 4 == 3 { ball(at, 0.2, 0.3) } else { cube(at, 0.2) };
        d.turn = Quat::from_euler(Vec3::new(0.1 * i as f32, 0.37 * i as f32, 0.0));
        world.add(i, &d);
    }
    run(&mut world, &solids, 300);
    world
}

#[test]
fn a_fixed_run_ends_in_the_same_bits_every_time() {
    let (a, b) = (pile(), pile());
    assert_eq!(a.state_hash(), b.state_hash());
    // Pinned: a change to the maths changes this (update it if meant).
    assert_eq!(a.state_hash(), 1402365818069343141, "the pinned hash of the pile run");
}

#[test]
fn sparse_appends_replacements_and_batch_wakes_keep_slot_order() {
    let mut w = World::new();
    for slot in [2, 50, 4000, 10, 50] {
        w.add(slot, &cube(Vec3::ZERO, 0.25));
    }
    assert_eq!(w.states().map(|b| b.slot).collect::<Vec<_>>(), [2, 10, 50, 4000]);
    for b in &mut w.bodies {
        b.awake = false;
        b.group = if b.slot == 50 { 2 } else { b.slot };
    }
    w.wake_groups(&[2, 4000, 2]);
    assert_eq!(w.states().filter(|b| b.awake).map(|b| b.slot).collect::<Vec<_>>(), [2, 50, 4000]);
    assert!(w.state(11).is_none());
    assert_eq!(w.state(50).unwrap().slot, 50);
}

#[test]
fn batch_removal_matches_individual_removal() {
    let mut batch = tower(10);
    let mut one = tower(10);
    let gone = [1, 3, 7];
    for slot in gone {
        one.forget(slot);
    }
    assert!(batch.forget_many(&gone.into_iter().collect()));
    assert_eq!(batch.state_hash(), one.state_hash());
    for i in 0..11 {
        assert_eq!(batch.state(i), one.state(i));
    }
}

#[test]
fn many_moving_solids_wake_only_nearby_sleepers() {
    struct Movers;
    impl Statics for Movers {
        fn near(&self, _: &Aabb, out: &mut Vec<u32>) {
            out.clear();
        }
        fn shape(&self, _: u32) -> Option<Shape> {
            None
        }
        fn surface(&self, _: u32) -> (f32, f32) {
            (0.0, 0.0)
        }
        fn velocity(&self, _: u32, _: Vec3) -> Vec3 {
            Vec3::ZERO
        }
        fn moving(&self, out: &mut Vec<Aabb>) {
            for i in 0..16 {
                let p = Vec3::new(i as f32 * 4.0, 0.0, 0.0);
                out.push(Aabb::new(p - Vec3::splat(0.5), p + Vec3::splat(0.5)));
            }
        }
    }
    let mut w = World::new();
    for i in 0..64 {
        w.add(i, &cube(Vec3::new(i as f32 * 2.0, 0.0, 0.0), 0.25));
        let b = &mut w.bodies[i as usize];
        b.awake = false;
        b.group = i;
    }
    w.step(DT, &Movers, None);
    for s in w.states() {
        assert_eq!(s.awake, s.slot < 32 && s.slot % 2 == 0);
    }
}
