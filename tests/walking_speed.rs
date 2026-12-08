//! How fast walking and routes are, on a 200 x 200 m yard with 600 boxes
//! and walls in it. Not a pass or fail check (the numbers depend on the
//! PC): run it by hand, in release, and read what it prints:
//! `cargo test --release --test walking_speed -- --ignored --nocapture`.
//! Prints the walk map's build time, a blocker's partial rebuild, route
//! times (median and worst of 300, some to goals no walker can reach) and
//! the step cost of 100 walkers against the same yard without them.

use lumel::camera::Camera;
use lumel::control::{Input, Player};
use lumel::game::props::{ObjectValue, Value};
use lumel::game::{advance, Ease, Game};
use lumel::math::Vec3;
use lumel::render::RenderSettings;
use std::time::Instant;

/// A small fixed sequence of numbers in 0..1, the same every run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The yard: a floor, 600 boxes, 20 long walls, a closed pen (unreachable
/// inside) and a door tagged blocker; `extra` goes at the end.
fn yard(walkmap: bool, extra: &str) -> Game {
    let mut text = String::from("lumel scene 1\nstart 0 1.6 0 0 0\n");
    if walkmap {
        text += "walkmap\n";
    }
    text += "object floor\n  shape box\n  at 0 -0.5 0\n  size 200 1 200\n";
    let mut n = Numbers(7);
    for i in 0..600 {
        let (x, z) = (n.next() * 190.0 - 95.0, n.next() * 190.0 - 95.0);
        let (w, d, h) = (0.5 + n.next() * 3.0, 0.5 + n.next() * 3.0, 0.2 + n.next() * 2.5);
        text += &format!("object box {i}\n  shape box\n  at {x} {} {z}\n  size {w} {h} {d}\n", h * 0.5);
    }
    for i in 0..20 {
        let (x, z) = (n.next() * 160.0 - 80.0, n.next() * 160.0 - 80.0);
        let (w, d) = if i % 2 == 0 { (30.0, 0.4) } else { (0.4, 30.0) };
        text += &format!("object wall {i}\n  shape box\n  at {x} 1.5 {z}\n  size {w} 3 {d}\n");
    }
    for (i, (x, z, w, d)) in
        [(90.0, 85.0, 10.0, 0.4), (90.0, 95.0, 10.0, 0.4), (85.0, 90.0, 0.4, 10.0), (95.0, 90.0, 0.4, 10.0)]
            .iter()
            .enumerate()
    {
        text += &format!("object pen {i}\n  shape box\n  at {x} 1.5 {z}\n  size {w} 3 {d}\n");
    }
    text += "object door\n  shape box\n  at 0 1.5 50\n  size 4 3 0.4\n  tag blocker\n";
    text += extra;
    let (scene_file, problems) = lumel::scene_file::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Median and worst, and the spread between the fastest and slowest.
fn report(name: &str, mut times: Vec<f64>) {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = times[times.len() / 2];
    println!(
        "{name}: median {median:.3} ms, best {:.3}, worst {:.3} ({} runs)",
        times[0],
        times[times.len() - 1],
        times.len()
    );
}

fn player() -> Player {
    Player::new(Camera::new(Vec3::new(0.0, 1.6, 0.0)), 0.0, false)
}

#[test]
#[ignore]
fn walking_and_route_speed() {
    // The walk map's build: the yard with the map, less the yard without it.
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for _ in 0..7 {
        let t = Instant::now();
        yard(true, "");
        with.push(ms(t));
        let t = Instant::now();
        yard(false, "");
        without.push(ms(t));
    }
    let cells = yard(true, "").walkmap_info().unwrap().1;
    println!("walk map: {cells} cells");
    report("load with walk map", with);
    report("load without", without);

    // A blocker moved: the step after it, less a step with nothing moved.
    let mut game = yard(true, "");
    let mut p = player();
    let door = game.find("door").unwrap();
    let (mut moved, mut still) = (Vec::new(), Vec::new());
    for i in 0..21 {
        let x = if i % 2 == 0 { 3.0 } else { 0.0 };
        game.set_property(door, ObjectValue::At, Value::numbers(&[x, 1.5, 50.0]), 0.0, Ease::Linear).unwrap();
        let t = Instant::now();
        advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        moved.push(ms(t));
        let t = Instant::now();
        advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        still.push(ms(t));
    }
    report("step with the door moved (rebuild)", moved);
    report("step with nothing moved", still);

    // The first questions after the door moved: regions made again where it was.
    let t = Instant::now();
    game.reachable(Vec3::new(-50.0, 0.0, -50.0), Vec3::new(50.0, 0.0, 50.0)).unwrap();
    println!("first reachable() after the door moved: {:.3} ms", ms(t));
    let t = Instant::now();
    game.route(Vec3::new(-50.0, 0.0, 60.0), Vec3::new(-50.0, 0.0, 61.0), &[]).unwrap();
    println!("first (short) route: {:.3} ms", ms(t));

    // Routes between fixed random points; every fifth into the closed pen.
    let mut n = Numbers(11);
    let (mut times, mut reached, mut looked) = (Vec::new(), 0, 0usize);
    let mut unreachable = Vec::new();
    for i in 0..300 {
        let from = Vec3::new(n.next() * 190.0 - 95.0, 0.0, n.next() * 190.0 - 95.0);
        let to = if i % 5 == 0 {
            Vec3::new(90.0, 0.0, 90.0)
        } else {
            Vec3::new(n.next() * 190.0 - 95.0, 0.0, n.next() * 190.0 - 95.0)
        };
        let t = Instant::now();
        let r = game.route(from, to, &[]).unwrap();
        let took = ms(t);
        if took > 10.0 {
            println!("  slow: route {i} from {from:?} to {to:?}: {took:.1} ms, {} cells", r.looked);
        }
        if i % 5 == 0 {
            unreachable.push(took);
        } else {
            times.push(took);
        }
        reached += r.reached as usize;
        looked = looked.max(r.looked);
    }
    println!("routes: {reached} of 300 reached, at most {looked} cells looked at");
    report("route (reachable goals)", times);
    report("route (goal in the closed pen)", unreachable);

    // 100 walkers walking about, against the same yard with them standing still as boxes.
    let mut walkers = String::new();
    let mut still_boxes = String::new();
    for i in 0..100 {
        let (x, z) = (-20.0 + (i % 10) as f32 * 4.0, -20.0 + (i / 10) as f32 * 4.0);
        walkers += &format!("object npc {i}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} 5 {z}\n  walker\n");
        still_boxes += &format!("object npc {i}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} 5 {z}\n  solid off\n");
    }
    for (name, extra, walk) in [("100 walkers", &walkers, true), ("100 still boxes, no walkers", &still_boxes, false)] {
        let mut game = yard(false, extra);
        let mut p = player();
        if walk {
            for i in 0..100 {
                let id = game.find(&format!("npc {i}")).unwrap();
                let a = i as f64 * 0.7;
                let v = Value::numbers(&[2.0 * a.cos() as f32, 0.0, 2.0 * a.sin() as f32]);
                game.set_property(id, ObjectValue::Walk, v, 0.0, Ease::Linear).unwrap();
            }
        }
        for _ in 0..60 {
            advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        }
        let mut times = Vec::new();
        for _ in 0..300 {
            let t = Instant::now();
            advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
            times.push(ms(t));
        }
        report(&format!("step, {name}"), times);
    }
}
