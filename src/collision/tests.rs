use super::*;
use crate::math::Mat4;
use crate::mesh::Mesh;
use crate::scene::{Material, Scene};

const R: f32 = 0.35;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A box lined up with the world, centred at `c`, `h` half size.
fn cube(c: Vec3, h: Vec3) -> Shape {
    Shape::Box(Obb { center: c, axes: [v(1.0, 0.0, 0.0), Vec3::UP, v(0.0, 0.0, 1.0)], half: h })
}

/// A box turned `angle` about the vertical.
fn turned(c: Vec3, h: Vec3, angle: f32) -> Shape {
    let (s, co) = angle.sin_cos();
    Shape::Box(Obb { center: c, axes: [v(co, 0.0, -s), Vec3::UP, v(s, 0.0, co)], half: h })
}

/// A vertical capsule through `x, z`, its segment from `y0` to `y1`.
fn upright(x: f32, y0: f32, y1: f32, z: f32) -> Capsule {
    Capsule { a: v(x, y0, z), b: v(x, y1, z), radius: R }
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

/// A fixed-seed number stream from 0 to 1 (no randomness: the same every run).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
    fn vec(&mut self, reach: f32) -> Vec3 {
        v(self.range(-reach, reach), self.range(-reach, reach), self.range(-reach, reach))
    }
}

// ---- overlap ----

#[test]
fn touching_a_face_is_not_overlapping() {
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    let side = upright(0.5 + R, -0.2, 0.2, 0.0);
    assert!(close(separation(&side, &b).gap, 0.0, 1e-6));
    assert!(!overlaps(&side, &b));
    assert!(overlaps(&upright(0.5 + R - 0.01, -0.2, 0.2, 0.0), &b));
    assert!(!overlaps(&upright(0.5 + R + 0.01, -0.2, 0.2, 0.0), &b));
    assert_eq!(separation(&side, &b).normal, v(1.0, 0.0, 0.0));
}

#[test]
fn edges_and_corners_are_round() {
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    // Beside a vertical edge, on the diagonal: the gap is to the edge, not the faces' planes.
    let d = R / 2f32.sqrt();
    let near_edge = upright(0.5 + d, -0.2, 0.2, 0.5 + d);
    assert!(close(separation(&near_edge, &b).gap, 0.0, 1e-5));
    // Inside both faces' planes but outside the rounded edge: not overlapping.
    assert!(!overlaps(&upright(0.5 + R * 0.8, -0.2, 0.2, 0.5 + R * 0.8), &b));
    assert!(overlaps(&upright(0.5 + R * 0.6, -0.2, 0.2, 0.5 + R * 0.6), &b));
    // An end ball off a corner, along the diagonal.
    let c = (R + 0.002) / 3f32.sqrt();
    let corner = Capsule { a: v(0.5 + c, 0.5 + c, 0.5 + c), b: v(0.5 + c, 2.0, 0.5 + c), radius: R };
    assert!(close(separation(&corner, &b).gap, 0.002, 1e-5));
    assert!(!overlaps(&corner, &b));
    let c = (R - 0.002) / 3f32.sqrt();
    assert!(overlaps(&Capsule { a: v(0.5 + c, 0.5 + c, 0.5 + c), b: v(0.5 + c, 2.0, 0.5 + c), radius: R }, &b));
}

#[test]
fn a_lying_capsule_across_an_edge() {
    // A horizontal capsule along z, above the box's top edge at x = 0.5.
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    let d = R / 2f32.sqrt();
    let lying = Capsule { a: v(0.5 + d, 0.5 + d, -3.0), b: v(0.5 + d, 0.5 + d, 3.0), radius: R };
    assert!(close(separation(&lying, &b).gap, 0.0, 1e-5));
    let n = separation(&lying, &b).normal;
    assert!(close(n.x, n.y, 1e-5) && n.x > 0.0);
}

#[test]
fn turned_boxes_reach_further_at_the_corners() {
    let b = turned(Vec3::ZERO, Vec3::splat(0.5), std::f32::consts::FRAC_PI_4);
    let corner = 0.5 * 2f32.sqrt();
    assert!(overlaps(&upright(corner + R - 0.01, -0.2, 0.2, 0.0), &b));
    assert!(!overlaps(&upright(corner + R + 0.01, -0.2, 0.2, 0.0), &b));
}

#[test]
fn spheres_and_flat_rectangles() {
    let ball = Shape::Sphere { center: Vec3::ZERO, radius: 1.0 };
    assert!(!overlaps(&upright(1.0 + R, -0.5, 0.5, 0.0), &ball));
    assert!(overlaps(&upright(1.0 + R - 0.01, -0.5, 0.5, 0.0), &ball));
    assert!(close(separation(&upright(2.0, -0.5, 0.5, 0.0), &ball).gap, 1.0 - R, 1e-6));
    // A 10 m floor at y = 0: standing on it touches, sinking in overlaps, past its edge falls.
    let floor = Shape::Rect(Obb {
        center: Vec3::ZERO,
        axes: [v(1.0, 0.0, 0.0), Vec3::UP, v(0.0, 0.0, 1.0)],
        half: v(5.0, 0.0, 5.0),
    });
    let standing = Capsule::standing(Vec3::ZERO, R, 1.8);
    assert!(close(separation(&standing, &floor).gap, 0.0, 1e-6) && !overlaps(&standing, &floor));
    assert!(overlaps(&Capsule::standing(v(0.0, -0.01, 0.0), R, 1.8), &floor));
    assert!(!overlaps(&Capsule::standing(v(5.0 + R + 0.01, -0.01, 0.0), R, 1.8), &floor));
}

#[test]
fn a_standing_capsule_is_the_body() {
    let c = Capsule::standing(v(1.0, 2.0, 3.0), 0.35, 1.8);
    assert_eq!(c.a, v(1.0, 2.35, 3.0));
    assert!(close(c.b.y, 2.0 + 1.8 - 0.35, 1e-6));
    let b = c.bounds();
    assert!(close(b.min.y, 2.0, 1e-6) && close(b.max.y, 3.8, 1e-6));
}

// ---- shapes from objects ----

#[test]
fn shapes_from_objects() {
    let mut scene = Scene::default();
    let box_mesh = scene.add_mesh(Mesh::cube(1.0));
    let ball_mesh = scene.add_mesh(Mesh::uv_sphere(1.0, 10, 20));
    let grid_mesh = scene.add_mesh(Mesh::grid(8.0, 4));
    let white = Material::matte(Vec3::ONE);
    let crate_ = crate::scene::Object::new(box_mesh, white.clone())
        .at(1.0, 2.0, 3.0)
        .scaled(2.0, 4.0, 6.0)
        .rotated(0.0, 0.5, 0.0);
    let Shape::Box(o) = Shape::of(&crate_, scene.mesh(box_mesh).bounds().unwrap(), CollideAs::Box, 0.0) else {
        panic!()
    };
    assert!(close((o.center - v(1.0, 2.0, 3.0)).length(), 0.0, 1e-6));
    assert!(close((o.half - v(1.0, 2.0, 3.0)).length(), 0.0, 1e-6));
    assert!(close(o.axes[0].x, 0.5f32.cos(), 1e-6) && close(o.axes[1].y, 1.0, 1e-6));
    // Its world box matches the drawn object's box.
    let drawn = scene.mesh(box_mesh).bounds().unwrap().transformed(&crate_.model_matrix(0.0));
    let shape_box = Shape::Box(o).bounds();
    assert!(close((drawn.min - shape_box.min).length(), 0.0, 1e-5));
    assert!(close((drawn.max - shape_box.max).length(), 0.0, 1e-5));
    let ball = crate::scene::Object::new(ball_mesh, white.clone()).at(0.0, 1.0, 0.0).scaled(0.5, 0.5, 0.5);
    let shape = Shape::of(&ball, scene.mesh(ball_mesh).bounds().unwrap(), CollideAs::Sphere, 0.0);
    let Shape::Sphere { center, radius } = shape else { panic!() };
    assert!(close(radius, 0.5, 1e-6) && close((center - Vec3::UP).length(), 0.0, 1e-6));
    let floor = crate::scene::Object::new(grid_mesh, white.clone());
    let Shape::Rect(o) = Shape::of(&floor, scene.mesh(grid_mesh).bounds().unwrap(), CollideAs::Rect, 0.0) else {
        panic!()
    };
    assert!(o.half.y == 0.0 && close(o.half.x, 8.0, 1e-6));
    // A spinner's shape follows the clock.
    let spinner = crate::scene::Object::new(box_mesh, white).spinning(0.0, 1.0, 0.0);
    let Shape::Box(o) = Shape::of(&spinner, scene.mesh(box_mesh).bounds().unwrap(), CollideAs::Box, 0.5) else {
        panic!()
    };
    assert!(close(o.axes[0].x, 0.5f32.cos(), 1e-6));
}

#[test]
fn low_detail_balls_collide_as_the_sphere_their_corners_lie_on() {
    // A ball's corners lie on a sphere of radius 1 around its origin; few of
    // them make a box narrower than that (3 rings, 4 segments) or off centre (2 rings, 3 segments).
    let mut scene = Scene::default();
    for (rings, segments) in [(3, 4), (2, 3), (32, 64)] {
        let mesh = scene.add_mesh(Mesh::uv_sphere(1.0, rings, segments));
        let ball = crate::scene::Object::new(mesh, Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0).scaled(0.5, 0.5, 0.5);
        let shape = Shape::of(&ball, scene.mesh(mesh).bounds().unwrap(), CollideAs::Sphere, 0.0);
        let Shape::Sphere { center, radius } = shape else { panic!() };
        assert_eq!((center, radius), (v(1.0, 2.0, 3.0), 0.5), "{rings} rings, {segments} segments");
    }
}

// ---- sweep ----

#[test]
fn falling_onto_a_floor_stops_just_above_it() {
    let floor = cube(v(0.0, -0.5, 0.0), v(5.0, 0.5, 5.0));
    let body = Capsule::standing(v(0.0, 2.0, 0.0), R, 1.8);
    let hit = sweep(&body, v(0.0, -5.0, 0.0), &floor).unwrap();
    assert!(close(hit.time, (2.0 - CONTACT_EPS) / 5.0, 1e-6), "{}", hit.time);
    assert!(close((hit.normal - Vec3::UP).length(), 0.0, 1e-5));
    let landed = body.moved(v(0.0, -5.0, 0.0) * hit.time);
    assert!(close(separation(&landed, &floor).gap, CONTACT_EPS, 1e-5));
    // Too short to reach, or moving away: no hit.
    assert_eq!(sweep(&body, v(0.0, -1.9, 0.0), &floor), None);
    assert_eq!(sweep(&body, v(0.0, 5.0, 0.0), &floor), None);
}

#[test]
fn zero_length_moves_never_hit() {
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    assert_eq!(sweep(&upright(3.0, 0.0, 1.0, 0.0), Vec3::ZERO, &b), None);
    // Not even when touching or inside.
    assert_eq!(sweep(&upright(0.5 + R, 0.0, 1.0, 0.0), Vec3::ZERO, &b), None);
    assert_eq!(sweep(&upright(0.0, 0.0, 1.0, 0.0), Vec3::ZERO, &b), None);
}

#[test]
fn walking_into_a_wall_and_along_it() {
    let wall = cube(v(2.0, 1.0, 0.0), v(0.5, 1.0, 5.0));
    let body = Capsule::standing(Vec3::ZERO, R, 1.8);
    let hit = sweep(&body, v(3.0, 0.0, 0.0), &wall).unwrap();
    assert!(close(hit.time, (1.5 - R - CONTACT_EPS) / 3.0, 1e-6), "{}", hit.time);
    assert!(close((hit.normal - v(-1.0, 0.0, 0.0)).length(), 0.0, 1e-5));
    // Standing against it: walking along slides (no hit), into it stops at once.
    let against = body.moved(v(3.0 * hit.time, 0.0, 0.0));
    assert_eq!(sweep(&against, v(0.0, 0.0, 2.0), &wall), None);
    assert_eq!(sweep(&against, v(-1.0, 0.0, 0.0), &wall), None);
    let push = sweep(&against, v(1.0, 0.0, 1.0), &wall).unwrap();
    assert_eq!(push.time, 0.0);
}

#[test]
fn grazing_an_edge() {
    // Passing a vertical edge at x = 0.5, z = 0.5 with the side 0.01 m clear, then 0.01 m into it.
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    let miss = upright(-3.0, -0.2, 0.2, 0.5 + R + 0.01);
    assert_eq!(sweep(&miss, v(6.0, 0.0, 0.0), &b), None);
    let clip = upright(-3.0, -0.2, 0.2, 0.5 + R - 0.01);
    let hit = sweep(&clip, v(6.0, 0.0, 0.0), &b).unwrap();
    // It meets the rounded edge (x - 0.5)^2 + (z - 0.5)^2 = (R + eps)^2 short of the face.
    let dz = R - 0.01;
    let dx = ((R + CONTACT_EPS).powi(2) - dz * dz).sqrt();
    assert!(close(-3.0 + 6.0 * hit.time, -0.5 - dx, 1e-4), "{}", -3.0 + 6.0 * hit.time);
    // Skimming past exactly at the contact distance is not a hit either.
    let skim = upright(-3.0, -0.2, 0.2, 0.5 + R + CONTACT_EPS * 2.0);
    assert_eq!(sweep(&skim, v(6.0, 0.0, 0.0), &b), None);
}

#[test]
fn already_overlapping_hits_at_once_pointing_out() {
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    let inside = upright(0.6, 0.0, 0.1, 0.0);
    let hit = sweep(&inside, v(1.0, 0.0, 0.0), &b).unwrap();
    assert_eq!(hit.time, 0.0);
    assert!(hit.normal.x > 0.99);
}

#[test]
fn ties_go_to_the_lowest_index() {
    let b = cube(v(2.0, 0.0, 0.0), Vec3::splat(0.5));
    let shapes = [cube(v(0.0, 9.0, 0.0), Vec3::splat(0.5)), b, b, cube(v(1.9, 0.0, 0.0), Vec3::splat(0.5))];
    let body = upright(-1.0, 0.0, 0.5, 0.0);
    let hit = sweep_all(&body, v(4.0, 0.0, 0.0), &shapes).unwrap();
    assert_eq!(hit.index, 3);
    let hit = sweep_all(&body, v(4.0, 0.0, 0.0), &shapes[..3]).unwrap();
    assert_eq!(hit.index, 1);
    assert_eq!(sweep_all(&body, v(0.0, 0.0, 1.0), &shapes), None);
}

/// Every sweep against random shapes: nothing overlaps before the hit
/// (checked at 400 points along the move), the capsule sits the contact
/// distance away at the hit, and a move with no hit never overlaps.
#[test]
fn sweeps_match_stepping_along_the_move() {
    let mut rng = Lcg(7);
    let mut hits = 0;
    for case in 0..3000 {
        let shape = match case % 4 {
            0 => cube(rng.vec(1.0), v(rng.range(0.1, 2.0), rng.range(0.1, 2.0), rng.range(0.1, 2.0))),
            1 => turned(
                rng.vec(1.0),
                v(rng.range(0.1, 2.0), rng.range(0.1, 2.0), rng.range(0.1, 2.0)),
                rng.range(0.0, 6.3),
            ),
            2 => Shape::Sphere { center: rng.vec(1.0), radius: rng.range(0.1, 2.0) },
            _ => Shape::Rect(Obb {
                center: rng.vec(1.0),
                axes: [v(1.0, 0.0, 0.0), Vec3::UP, v(0.0, 0.0, 1.0)],
                half: v(rng.range(0.1, 3.0), 0.0, rng.range(0.1, 3.0)),
            }),
        };
        let a = rng.vec(5.0);
        let body = Capsule { a, b: a + rng.vec(1.0), radius: rng.range(0.1, 0.6) };
        if separation(&body, &shape).gap <= CONTACT_EPS {
            continue;
        }
        // Mostly towards the shape, so most moves hit; the rest pass by or stop short.
        let towards = shape.bounds().center() - body.a;
        let motion = towards * rng.range(0.3, 1.6) + rng.vec(1.5);
        if let Some(hit) = stepped_sweep(&body, motion, &shape, case) {
            hits += 1;
            assert!(close(hit.normal.length(), 1.0, 1e-4));
            // Resting there, it moves again: it must stop or stay clear, never pass in.
            let rest = body.moved(motion * hit.time);
            stepped_sweep(&rest, rng.vec(1.5), &shape, case);
        }
    }
    assert!(hits > 300, "only {hits} hits: the cases don't test much");
}

/// [`sweep()`], checked by stepping along the move: nothing overlaps before
/// the hit (400 points), and the hit leaves the contact distance.
fn stepped_sweep(body: &Capsule, motion: Vec3, shape: &Shape, case: usize) -> Option<Hit> {
    let found = sweep(body, motion, shape);
    let end = found.map_or(1.0, |h| h.time);
    for k in 1..=400 {
        let t = end * k as f32 / 400.0;
        let gap = separation(&body.moved(motion * t), shape).gap;
        assert!(gap > 0.0, "case {case}: overlaps at {t} before the hit at {end} (gap {gap}, {found:?})");
    }
    if let Some(hit) = found.filter(|h| h.time > 0.0) {
        let gap = separation(&body.moved(motion * hit.time), shape).gap;
        assert!(close(gap, CONTACT_EPS, 2e-4), "case {case}: gap {gap} at the hit");
    }
    found
}

/// A box turned by `angles` (radians about x, y and z, in the scene's order).
fn rotated(c: Vec3, h: Vec3, angles: Vec3) -> Shape {
    let turn = Mat4::rotation_y(angles.y) * Mat4::rotation_x(angles.x) * Mat4::rotation_z(angles.z);
    let axes = [0, 1, 2].map(|k| v(turn.m[0][k], turn.m[1][k], turn.m[2][k]));
    Shape::Box(Obb { center: c, axes, half: h })
}

#[test]
fn moving_on_from_rest_against_an_edge_stops() {
    // A body resting the contact distance off a box's vertical edge, then pushed past it.
    let b = cube(v(3.7, 0.0, 1.369), v(0.5, 5.0, 0.5));
    let body = Capsule { a: v(4.54548, -0.2, 1.931006), b: v(4.54548, 0.2, 1.931006), radius: 0.35 };
    let push = v(-0.09842728, 0.0, -0.01766553);
    let hit = sweep(&body, push, &b);
    assert!(!overlaps(&body.moved(push * hit.map_or(1.0, |h| h.time)), &b), "went in: {hit:?}");
}

/// Bodies brought to rest against random edges and corners of random
/// (also turned) boxes, then pushed again in random directions: none passes in.
#[test]
fn resting_on_edges_and_corners_then_pushing_never_passes_in() {
    let mut rng = Lcg(3);
    let mut rested = 0;
    for case in 0..4000 {
        let h = v(rng.range(0.2, 2.0), rng.range(0.2, 2.0), rng.range(0.2, 2.0));
        let angles =
            if case % 2 == 0 { Vec3::ZERO } else { v(rng.range(0.0, 6.3), rng.range(0.0, 6.3), rng.range(0.0, 6.3)) };
        let shape = rotated(rng.vec(2.0), h, angles);
        let Shape::Box(o) = shape else { unreachable!() };
        // A corner, or a point on an edge: two or three local coordinates at the box's faces.
        let sign = |rng: &mut Lcg| if rng.next() < 0.5 { -1.0 } else { 1.0 };
        let mut local = [sign(&mut rng) * h.x, sign(&mut rng) * h.y, sign(&mut rng) * h.z];
        if case % 3 != 0 {
            let k = case % 3;
            local[k] = rng.range(-1.0, 1.0) * [h.x, h.y, h.z][k];
        }
        let feature = o.center + o.axes[0] * local[0] + o.axes[1] * local[1] + o.axes[2] * local[2];
        let out = (feature - o.center).normalize() + rng.vec(0.3);
        let radius = rng.range(0.1, 0.6);
        let a = feature + out.normalize() * (radius + 1.0);
        let body = Capsule { a, b: a + rng.vec(0.5), radius };
        if separation(&body, &shape).gap <= CONTACT_EPS {
            continue;
        }
        let Some(hit) = stepped_sweep(&body, (feature - a) * 1.5, &shape, case) else { continue };
        rested += 1;
        let rest = body.moved((feature - a) * 1.5 * hit.time);
        for _ in 0..3 {
            stepped_sweep(&rest, rng.vec(0.2), &shape, case);
        }
    }
    assert!(rested > 2000, "only {rested} came to rest");
}

// ---- push-out ----

#[test]
fn sunk_into_a_floor_comes_straight_up() {
    let floor = cube(v(0.0, -0.5, 0.0), v(5.0, 0.5, 5.0));
    let body = Capsule::standing(v(0.0, -0.1, 0.0), R, 1.8);
    let out = push_out(&body, &[floor]).unwrap();
    assert!(close((out - v(0.0, 0.1 + CONTACT_EPS, 0.0)).length(), 0.0, 1e-5), "{out:?}");
    assert!(close(separation(&body.moved(out), &floor).gap, CONTACT_EPS, 1e-5));
}

#[test]
fn nothing_to_push_out_of() {
    let b = cube(Vec3::ZERO, Vec3::splat(0.5));
    assert_eq!(push_out(&upright(3.0, 0.0, 1.0, 0.0), &[b]), Ok(Vec3::ZERO));
    // Touching is not overlapping.
    assert_eq!(push_out(&upright(0.5 + R, 0.0, 1.0, 0.0), &[b]), Ok(Vec3::ZERO));
}

#[test]
fn a_segment_inside_a_box_takes_the_shortest_way() {
    // A tall box; the capsule's segment is inside it, 0.2 m from the +x face.
    let b = cube(Vec3::ZERO, v(1.0, 3.0, 2.0));
    let body = upright(0.8, -0.5, 0.5, 0.0);
    let out = push_out(&body, &[b]).unwrap();
    assert!(close((out - v(0.2 + R + CONTACT_EPS, 0.0, 0.0)).length(), 0.0, 1e-5), "{out:?}");
    assert!(!overlaps(&body.moved(out), &b));
}

#[test]
fn inside_a_ball() {
    let ball = Shape::Sphere { center: Vec3::ZERO, radius: 2.0 };
    let body = upright(0.5, -0.2, 0.2, 0.0);
    let out = push_out(&body, &[ball]).unwrap();
    assert!(close((out - v(2.0 + R + CONTACT_EPS - 0.5, 0.0, 0.0)).length(), 0.0, 1e-5), "{out:?}");
    // Its centre on the segment: out sideways, still clear.
    let centred = upright(0.0, -0.2, 0.2, 0.0);
    let out = push_out(&centred, &[ball]).unwrap();
    assert!(!overlaps(&centred.moved(out), &ball));
}

#[test]
fn out_of_a_corner_between_two_walls() {
    let walls = [cube(v(1.0, 0.0, 0.0), v(0.5, 2.0, 5.0)), cube(v(0.0, 0.0, 1.0), v(5.0, 2.0, 0.5))];
    let body = upright(0.2, -0.5, 0.5, 0.2);
    let out = push_out(&body, &walls).unwrap();
    for w in &walls {
        assert!(!overlaps(&body.moved(out), w));
    }
}

#[test]
fn squeezed_between_two_walls_reports_it() {
    // A 0.5 m gap for a 0.7 m wide body.
    let walls = [cube(v(-0.75, 0.0, 0.0), v(0.5, 5.0, 5.0)), cube(v(0.75, 0.0, 0.0), v(0.5, 5.0, 5.0))];
    assert_eq!(push_out(&upright(0.0, -0.5, 0.5, 0.0), &walls), Err(Squeezed));
    // Exactly wide enough plus room: fine.
    let walls = [cube(v(-0.86, 0.0, 0.0), v(0.5, 5.0, 5.0)), cube(v(0.86, 0.0, 0.0), v(0.5, 5.0, 5.0))];
    assert!(push_out(&upright(0.05, -0.5, 0.5, 0.0), &walls).is_ok());
}

// ---- broadphase ----

/// Every object in the stress world as a solid box (at time 0).
fn stress_boxes(objects: usize) -> Vec<(u32, Aabb)> {
    let scene = crate::demo::build_stress(objects);
    (0..scene.objects.len()).map(|i| (i as u32, scene.object_bounds(i, 0.0).unwrap())).collect()
}

/// Seeded boxes of mixed sizes: small crates, long walls, a few huge floors.
fn mixed_boxes(rng: &mut Lcg, count: usize) -> Vec<(u32, Aabb)> {
    (0..count)
        .map(|i| {
            let c = v(rng.range(-200.0, 200.0), rng.range(-5.0, 30.0), rng.range(-200.0, 200.0));
            let h = match i % 17 {
                0 => v(rng.range(50.0, 300.0), 0.5, rng.range(50.0, 300.0)),
                1..=3 => v(rng.range(5.0, 40.0), rng.range(0.5, 4.0), 0.3),
                _ => v(rng.range(0.1, 1.5), rng.range(0.1, 1.5), rng.range(0.1, 1.5)),
            };
            (i as u32 * 3 + 1, Aabb::new(c - h, c + h))
        })
        .collect()
}

fn agrees_with_brute_force<B: Broadphase>(boxes: &[(u32, Aabb)], areas: &[Aabb]) {
    let tree = B::build(boxes.to_vec());
    let (mut got, mut want) = (Vec::new(), Vec::new());
    let mut found = 0;
    for area in areas {
        tree.query(area, &mut got);
        brute_force(boxes, area, &mut want);
        assert_eq!(got, want, "{area:?}");
        found += want.len();
    }
    // A crowded world must find something, or the test proves little.
    assert!(boxes.len() < 40 || found > 0);
}

/// Capsule boxes along a path through the stress world, and some wild ones.
fn query_areas(rng: &mut Lcg, reach: f32) -> Vec<Aabb> {
    let mut areas = Vec::new();
    let body = Capsule::standing(v(-reach, 0.0, -reach * 0.7), R, 1.8);
    for step in 0..600 {
        let t = step as f32 / 600.0;
        let at = body.moved(v(2.0 * reach * t, 0.0, 1.4 * reach * t + (t * 40.0).sin() * 3.0));
        areas.push(at.swept_bounds(v(0.1, -0.05, 0.08)));
    }
    for _ in 0..300 {
        let c = rng.vec(reach * 1.2);
        let h = v(rng.range(0.0, 20.0), rng.range(0.0, 5.0), rng.range(0.0, 20.0));
        areas.push(Aabb::new(c - h, c + h));
    }
    // Outside everything, and the whole world.
    areas.push(Aabb::new(Vec3::splat(5000.0), Vec3::splat(5001.0)));
    areas.push(Aabb::new(Vec3::splat(-5000.0), Vec3::splat(5000.0)));
    areas
}

#[test]
fn both_broadphases_find_what_brute_force_finds_on_the_stress_world() {
    let boxes = stress_boxes(2000);
    let areas = query_areas(&mut Lcg(11), 90.0);
    agrees_with_brute_force::<Bvh>(&boxes, &areas);
    agrees_with_brute_force::<Grid>(&boxes, &areas);
}

#[test]
fn both_broadphases_find_what_brute_force_finds_on_seeded_layouts() {
    for seed in 0..12 {
        let mut rng = Lcg(seed);
        let count = [0, 1, 2, 5, 40, 300, 1500][seed as usize % 7];
        let boxes = mixed_boxes(&mut rng, count);
        let areas = query_areas(&mut rng, 220.0);
        agrees_with_brute_force::<Bvh>(&boxes, &areas[..areas.len() - 2]);
        agrees_with_brute_force::<Grid>(&boxes, &areas[..areas.len() - 2]);
        // An empty world finds nothing; the rest find something somewhere.
        let (bvh, grid) = (Bvh::build(boxes.clone()), Grid::build(boxes.clone()));
        let mut out = vec![99];
        bvh.query(areas.last().unwrap(), &mut out);
        assert_eq!(out.len(), count);
        grid.query(areas.last().unwrap(), &mut out);
        assert_eq!(out.len(), count);
    }
}

#[test]
fn boxes_that_only_touch_are_found() {
    let boxes = vec![(5, Aabb::new(Vec3::ZERO, Vec3::ONE)), (2, Aabb::new(v(1.0, 0.0, 0.0), v(2.0, 1.0, 1.0)))];
    let area = Aabb::new(v(1.0, 1.0, 1.0), v(3.0, 3.0, 3.0));
    let mut out = Vec::new();
    Bvh::build(boxes.clone()).query(&area, &mut out);
    assert_eq!(out, [2, 5]);
    Grid::build(boxes).query(&area, &mut out);
    assert_eq!(out, [2, 5]);
}
