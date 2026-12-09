//! The walk map and routes on small worlds of boxes: cells keep clear of
//! walls, steps and floors above each other, routes go round walls and
//! through gaps, never cross a wall, end near an unreachable goal without
//! searching everything, avoid and pay for tagged floors, stop at the cap,
//! follow a rebuilt area, and give the same answer every time.

use super::*;
use crate::collision::{Obb, Shape};
use crate::math::Aabb;

/// Boxes lined up with the axes, by slot; `costs` say what a slot's floor costs.
struct Boxes {
    shapes: Vec<(u32, Shape)>,
    costs: Vec<(u32, Option<u8>)>,
}

fn block(min: Vec3, max: Vec3) -> Shape {
    let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    Shape::Box(Obb { center: (min + max) * 0.5, axes, half: (max - min) * 0.5 })
}

impl Boxes {
    /// A floor 20 m square with its top at y = 0, slot 0.
    fn floor() -> Boxes {
        Boxes { shapes: vec![(0, block(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 0.0, 10.0)))], costs: vec![] }
    }

    fn with(mut self, min: Vec3, max: Vec3) -> Boxes {
        self.shapes.push((self.shapes.len() as u32, block(min, max)));
        self
    }

    fn map(&self) -> WalkMap {
        let area = Aabb::new(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 5.0, 10.0));
        WalkMap::build(Settings::default(), area, self).unwrap()
    }
}

impl Source for Boxes {
    fn near(&self, area: &Aabb, out: &mut Vec<(u32, Shape)>) {
        out.clear();
        out.extend(self.shapes.iter().filter(|(_, s)| crate::collision::boxes_meet(&s.bounds(), area)).copied());
    }
    fn cost(&self, slot: u32) -> Option<u8> {
        self.costs.iter().find(|c| c.0 == slot).map_or(Some(1), |c| c.1)
    }
}

const NONE: &dyn Fn(u32) -> bool = &|_| false;

/// A wall across x = 0 from z = -10 to `gap_from`, and from `gap_to` to 10, 3 m tall.
fn wall_with_gap(gap_from: f32, gap_to: f32) -> Boxes {
    Boxes::floor()
        .with(Vec3::new(-0.2, 0.0, -10.0), Vec3::new(0.2, 3.0, gap_from))
        .with(Vec3::new(-0.2, 0.0, gap_to), Vec3::new(0.2, 3.0, 10.0))
}

/// Whether the straight line from `a` to `b` stays over cells all the way (every 5 cm).
fn on_cells(map: &WalkMap, a: Vec3, b: Vec3) -> bool {
    let steps = ((b - a).length() / 0.05).ceil().max(1.0) as usize;
    (0..=steps).all(|i| {
        let p = a + (b - a) * (i as f32 / steps as f32);
        map.column_of(p).is_some_and(|c| !map.column(c).is_empty())
    })
}

#[test]
fn cells_keep_the_radius_from_walls_and_cover_open_floor() {
    let map = wall_with_gap(-1.0, 1.0).map();
    assert_eq!(map.columns(), (80, 80));
    let here = |x: f32, z: f32| map.closest(Vec3::new(x, 0.0, z)).map(|n| map.point(n));
    let open = map.column_of(Vec3::new(5.0, 0.0, 5.0)).unwrap();
    assert_eq!(map.column(open).len(), 1, "one floor in the open");
    let by_wall = map.column_of(Vec3::new(0.4, 0.0, 5.0)).unwrap();
    assert!(map.column(by_wall).is_empty(), "0.2 m from the wall face is inside the radius");
    let clear = map.column_of(Vec3::new(0.7, 0.0, 5.0)).unwrap();
    assert_eq!(map.column(clear).len(), 1, "0.5 m from the face is clear");
    assert!(here(0.0, 0.0).is_some_and(|p| p.y == 0.0), "the gap is walkable");
    let mut map = map;
    let (floor, top) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(0.0, 3.0, 5.0));
    assert!(map.closest(top).is_some_and(|n| map.cell(n).y == 3.0), "a body can balance on the wall's top");
    assert!(!map.reachable(floor, top), "but no walk leads up there");
}

#[test]
fn routes_go_through_the_gap_and_never_cross_the_wall() {
    let mut map = wall_with_gap(2.0, 4.0).map();
    let (from, to) = (Vec3::new(-6.0, 0.0, -6.0), Vec3::new(6.0, 0.0, -6.0));
    let route = map.route(from, to, NONE);
    assert!(route.reached, "{route:?}");
    assert!(route.points.len() >= 3 && route.points.len() <= 5, "straightened: {:?}", route.points);
    assert!(route.points.iter().any(|p| p.z > 2.0 && p.z < 4.0 && p.x.abs() < 1.0), "{:?}", route.points);
    for pair in route.points.windows(2) {
        assert!(on_cells(&map, pair[0], pair[1]), "{pair:?} leaves the cells");
    }
    assert!((route.points[0] - from).length() < 0.2 && (route.points.last().unwrap().x - to.x).abs() < 0.2);
}

#[test]
fn an_open_floor_is_one_straight_line() {
    let mut map = Boxes::floor().map();
    let route = map.route(Vec3::new(-8.0, 0.0, -8.0), Vec3::new(7.0, 0.0, 3.0), NONE);
    assert_eq!(route.points.len(), 2, "{:?}", route.points);
    assert!(route.reached);
}

#[test]
fn an_unreachable_goal_ends_at_the_nearest_reachable_cell_without_searching_everything() {
    // A closed room around (5, 5): walls 3 m tall, 0.4 thick.
    let room = Boxes::floor()
        .with(Vec3::new(3.0, 0.0, 3.0), Vec3::new(7.0, 3.0, 3.4))
        .with(Vec3::new(3.0, 0.0, 6.6), Vec3::new(7.0, 3.0, 7.0))
        .with(Vec3::new(3.0, 0.0, 3.0), Vec3::new(3.4, 3.0, 7.0))
        .with(Vec3::new(6.6, 0.0, 3.0), Vec3::new(7.0, 3.0, 7.0));
    let mut map = room.map();
    let (from, inside) = (Vec3::new(-8.0, 0.0, 5.0), Vec3::new(5.0, 0.0, 5.0));
    assert!(!map.reachable(from, inside) && map.reachable(from, Vec3::new(8.0, 0.0, -8.0)));
    let route = map.route(from, inside, NONE);
    assert!(!route.reached);
    let end = *route.points.last().unwrap();
    // Just outside a wall, as near the goal as the radius lets it (west and south tie).
    assert!(((end - inside).length() - 2.375).abs() < 0.2, "just outside a wall: {end:?}");
    assert!(route.looked < 300, "a straight search to the wall, not the whole floor: {}", route.looked);
}

#[test]
fn low_steps_connect_and_high_ones_go_round() {
    let low = Boxes::floor().with(Vec3::new(-1.0, 0.0, -10.0), Vec3::new(1.0, 0.25, 10.0));
    let mut map = low.map();
    let (from, to) = (Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0));
    let route = map.route(from, to, NONE);
    assert!(route.reached && route.points.iter().all(|p| p.z.abs() < 0.5), "straight over: {:?}", route.points);
    let high = Boxes::floor().with(Vec3::new(-1.0, 0.0, -10.0), Vec3::new(1.0, 0.5, 6.0));
    let mut map = high.map();
    let route = map.route(from, to, NONE);
    assert!(route.reached && route.points.iter().any(|p| p.z > 6.0), "round the end: {:?}", route.points);
}

#[test]
fn floors_above_each_other_are_separate_cells() {
    let shelf = Boxes::floor().with(Vec3::new(-3.0, 2.8, -3.0), Vec3::new(3.0, 3.0, 3.0));
    let map = shelf.map();
    let col = map.column_of(Vec3::new(1.0, 0.0, 1.0)).unwrap();
    let ys: Vec<f32> = map.column(col).map(|n| map.cell(n).y).collect();
    assert_eq!(ys, [0.0, 3.0], "room under a shelf 2.8 m up, and its top");
    let low = Boxes::floor().with(Vec3::new(-3.0, 1.0, -3.0), Vec3::new(3.0, 1.2, 3.0));
    let map = low.map();
    let col = map.column_of(Vec3::new(1.0, 0.0, 1.0)).unwrap();
    assert_eq!(map.column(col).map(|n| map.cell(n).y).collect::<Vec<_>>(), [1.2], "1 m under it is too low");
    assert_eq!(map.closest(Vec3::new(1.0, 0.9, 1.0)).map(|n| map.cell(n).y), Some(1.2));
}

#[test]
fn avoided_floors_are_never_stepped_on_and_dear_ones_are_gone_round() {
    let strip = || Boxes::floor().with(Vec3::new(-1.0, -0.5, -10.0), Vec3::new(1.0, 0.0, 6.0));
    let (from, to) = (Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0));
    let mut lava = strip();
    lava.costs.push((1, None));
    let route = lava.map().route(from, to, NONE);
    assert!(route.reached && route.points.iter().any(|p| p.z > 6.0), "round the lava: {:?}", route.points);
    let mut mud = strip();
    mud.costs.push((1, Some(10)));
    let route = mud.map().route(from, to, NONE);
    assert!(route.points.iter().any(|p| p.z > 6.0), "round 2 m of mud costing 10: {:?}", route.points);
    let mut cheap = strip();
    cheap.costs.push((1, Some(2)));
    let route = cheap.map().route(from, to, NONE);
    assert_eq!(route.points.len(), 2, "through mud costing 2: {:?}", route.points);
    let route = strip().map().route(from, to, &|owner| owner == 1);
    assert!(route.points.iter().any(|p| p.z > 6.0), "a question's own avoid: {:?}", route.points);
}

#[test]
fn a_search_stops_at_its_cap_with_the_way_to_its_best_cell() {
    let mut map = Boxes::floor().map();
    let (a, b) = (map.closest(Vec3::new(-8.0, 0.0, 0.0)).unwrap(), map.closest(Vec3::new(8.0, 0.0, 0.0)).unwrap());
    let (path, reached, looked) = map.search_within(a, b, NONE, 20);
    assert!(!reached && looked == 20 && path[0] == a, "{looked}");
    assert!(map.point(*path.last().unwrap()).x > -8.0 + 4.0 * 0.25, "it got nearer the goal");
}

#[test]
fn a_rebuild_redoes_only_the_area_and_routes_follow_it() {
    let mut world = Boxes::floor();
    let mut map = world.map();
    let (from, to) = (Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(map.route(from, to, NONE).points.len(), 2);
    world = world.with(Vec3::new(-0.5, 0.0, -4.0), Vec3::new(0.5, 2.0, 4.0));
    let area = world.shapes[1].1.bounds();
    let columns = map.rebuild(&area, &world);
    assert!(columns < 600, "about (1 + 1.2) x (8 + 1.2) metres of columns: {columns}");
    assert_eq!(map.cell_count(), world.map().cell_count(), "the same as building it all again");
    let route = map.route(from, to, NONE);
    assert!(route.reached && route.points.iter().any(|p| p.z.abs() > 4.0), "{:?}", route.points);
}

/// Whether `a` and `b` split the cells into the same regions (numbers aside).
fn same_regions(a: &mut WalkMap, b: &mut WalkMap) -> bool {
    let nodes: Vec<u32> = a.cells().map(|(n, _, _)| n).collect();
    let (mut ab, mut ba) = (std::collections::HashMap::new(), std::collections::HashMap::new());
    nodes.iter().all(|&n| {
        let (ra, rb) = (a.region(n), b.region(n));
        *ab.entry(ra).or_insert(rb) == rb && *ba.entry(rb).or_insert(ra) == ra
    })
}

#[test]
fn regions_split_and_join_where_a_rebuild_touched_as_a_fresh_build_has_them() {
    let open = wall_with_gap(-1.0, 1.0);
    let mut map = open.map();
    let (west, east) = (Vec3::new(-5.0, 0.0, 7.0), Vec3::new(5.0, 0.0, -7.0));
    assert!(map.reachable(west, east));
    // Close the gap: the floor splits into two regions.
    let closed = wall_with_gap(-1.0, 1.0).with(Vec3::new(-0.2, 0.0, -1.5), Vec3::new(0.2, 3.0, 1.5));
    map.rebuild(&closed.shapes[3].1.bounds(), &closed);
    assert!(!map.reachable(west, east), "closed");
    assert!(same_regions(&mut map, &mut closed.map()), "as built afresh");
    let route = map.route(west, east, NONE);
    assert!(!route.reached && route.looked < 300, "the nearest reachable cell, found at once: {}", route.looked);
    // Open it again.
    map.rebuild(&closed.shapes[3].1.bounds(), &open);
    assert!(map.reachable(west, east), "open again");
    assert!(same_regions(&mut map, &mut open.map()), "as built afresh");
}

#[test]
fn a_goal_cut_off_only_by_the_questions_avoid_is_searched_within_a_lower_cap() {
    // A 70 m floor (78k cells) with a strip across it that the question avoids.
    let world = Boxes {
        shapes: vec![
            (0, block(Vec3::new(-35.0, -1.0, -35.0), Vec3::new(35.0, 0.0, 35.0))),
            (1, block(Vec3::new(-1.0, -0.5, -35.0), Vec3::new(1.0, 0.01, 35.0))),
        ],
        costs: vec![],
    };
    let area = Aabb::new(Vec3::new(-35.0, -1.0, -35.0), Vec3::new(35.0, 5.0, 35.0));
    let mut map = WalkMap::build(Settings::default(), area, &world).unwrap();
    let strip: &dyn Fn(u32) -> bool = &|slot| slot == 1;
    let (from, to) = (Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0));
    let route = map.route(from, to, strip);
    assert!(!route.reached && route.looked <= MAX_NODES / 4, "{} cells", route.looked);
    assert!(route.points.iter().all(|p| p.x < -1.0), "never on the strip");
    assert!(map.route(from, to, NONE).reached, "without the avoid it crosses");
}

#[test]
fn the_same_question_gives_the_same_answer() {
    let mut map = wall_with_gap(-3.0, 3.0).map();
    let ask = |m: &mut WalkMap| {
        (0..40)
            .map(|i| {
                let a = Vec3::new(-9.0 + (i % 7) as f32 * 0.5, 0.0, -9.0 + i as f32 * 0.45);
                let b = Vec3::new(9.0 - (i % 5) as f32, 0.0, 9.0 - i as f32 * 0.4);
                m.route(a, b, NONE).points
            })
            .collect::<Vec<_>>()
    };
    let first = ask(&mut map);
    assert_eq!(first, ask(&mut map));
    assert_eq!(first, ask(&mut wall_with_gap(-3.0, 3.0).map()));
}

#[test]
fn bad_settings_and_huge_maps_say_why() {
    let area = Aabb::new(Vec3::ZERO, Vec3::splat(10.0));
    let bad = Settings { cell: 0.0, ..Settings::default() };
    assert!(WalkMap::build(bad, area, &Boxes::floor()).unwrap_err().contains("above 0"));
    let huge = Aabb::new(Vec3::ZERO, Vec3::splat(5000.0));
    assert!(WalkMap::build(Settings::default(), huge, &Boxes::floor()).unwrap_err().contains("bigger cell"));
}

/// Straightening by walking every line, as it was before the quick look at flat columns.
fn straightened_by_walking(map: &WalkMap, path: &[u32], avoid: &dyn Fn(u32) -> bool) -> Vec<Vec3> {
    let Some((&first, rest)) = path.split_first() else { return Vec::new() };
    let mut points = vec![map.point(first)];
    let (mut anchor, mut most) = (first, map.cell(first).cost);
    for (i, &n) in rest.iter().enumerate() {
        let Some(&next) = rest.get(i + 1) else { break };
        let dearest = most.max(map.cell(n).cost).max(map.cell(next).cost);
        if map.sees(anchor, next, dearest, avoid) {
            most = dearest;
            continue;
        }
        points.push(map.point(n));
        (anchor, most) = (n, map.cell(n).cost.max(map.cell(next).cost));
    }
    if let Some(&last) = rest.last() {
        points.push(map.point(last));
    }
    points
}

#[test]
fn straightening_with_flat_columns_known_gives_the_same_points_as_walking_every_line() {
    // Walls with gaps, a step up and a ramp of steps (other heights), a
    // table with floor under and on it, a dear floor and an avoided one.
    let mut boxes = wall_with_gap(-1.0, 1.0)
        .with(Vec3::new(3.0, 0.0, -6.0), Vec3::new(6.0, 0.2, -3.0))
        .with(Vec3::new(-8.0, 0.0, 2.0), Vec3::new(-6.0, 0.1, 8.0))
        .with(Vec3::new(-6.0, 0.0, 2.0), Vec3::new(-4.0, 0.2, 8.0))
        .with(Vec3::new(4.0, 2.4, 3.0), Vec3::new(8.0, 2.6, 7.0))
        .with(Vec3::new(-9.0, 0.0, -9.0), Vec3::new(-5.0, 0.05, -5.0))
        .with(Vec3::new(1.0, 0.0, 6.0), Vec3::new(3.0, 0.05, 9.0))
        .with(Vec3::new(-4.0, 0.0, -2.0), Vec3::new(-2.6, 3.0, -0.6));
    boxes.costs = vec![(6, Some(4))];
    let map = boxes.map();
    let avoids: [&dyn Fn(u32) -> bool; 2] = [NONE, &|slot| slot == 7];
    let mut seed = 3u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 19.0 - 9.5
    };
    let (mut room, mut quick, mut asked) = (Vec::new(), 0, 0);
    let mut map = map;
    for k in 0..400 {
        let (from, to) = (Vec3::new(next(), 0.0, next()), Vec3::new(next(), 0.3, next()));
        let avoid = avoids[k % 2];
        let (Some(a), Some(b)) = (map.closest(from), map.closest(to)) else { continue };
        let (path, _, _) = map.search(a, b, avoid);
        asked += 1;
        assert_eq!(
            map.straighten(&path, avoid, &mut room),
            straightened_by_walking(&map, &path, avoid),
            "{from:?} to {to:?}"
        );
        quick += usize::from(room.iter().any(|&m| m >= 2));
    }
    assert!(asked > 300 && quick > 200, "{asked} asked, {quick} looked at flat columns");
}
