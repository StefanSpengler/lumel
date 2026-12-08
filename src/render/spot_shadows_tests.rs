use super::*;
use crate::math::Mat4;
use crate::mesh::Mesh;
use crate::render::lights::placed;
use crate::scene::{Light, Material, Object};

/// A spot 4 m over a floor, aimed down, with a 1 m box 2 m under it.
fn spot_over_box() -> Scene {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let floor = scene.add_mesh(Mesh::grid(20.0, 4));
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 2.0, 0.0));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)).at(0.0, 0.0, 0.0));
    let mut spot = Light::spot(Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, -1.0, 0.0));
    (spot.range, spot.cone, spot.shadows) = (8.0, [30.0, 40.0], true);
    scene.lights.push(spot);
    scene
}

fn models(scene: &Scene, time: f32) -> Vec<Mat4> {
    scene.objects.iter().map(|o| o.model_matrix(time)).collect()
}

/// The tiles of `scene` at time 0, and its lamps.
fn shadows_of(scene: &Scene, threads: usize) -> (SpotShadows, Vec<Lamp>) {
    let mut spots = SpotShadows::default();
    let mut lamps = placed(scene, 0.0);
    spots.update(scene, 0.0, &models(scene, 0.0), &mut lamps, threads);
    (spots, lamps)
}

/// How much of `lamp` reaches the floor point `p` (normal up).
fn floor_lit(spots: &SpotShadows, lamp: &Lamp, p: Vec3) -> f32 {
    let to = lamp.at - p;
    spots.lit(lamp.shadow.expect("a tile"), p, Vec3::UP, to.normalize(), to.length())
}

#[test]
fn a_box_under_a_spot_shadows_the_floor_beneath_it_only() {
    let scene = spot_over_box();
    let (spots, lamps) = shadows_of(&scene, 2);
    assert_eq!((lamps[0].shadow, spots.redrawn), (Some(0), 1));
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::ZERO), 0.0, "right under the box");
    // The box's top is 1.5 m under the spot, the floor 4 m: its shadow reaches 0.5 * 4 / 1.5 m out.
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::new(1.25, 0.0, 0.3)), 0.0, "inside the shadow's edge");
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::new(1.45, 0.0, 0.3)), 1.0, "beside the shadow");
    let edge = floor_lit(&spots, &lamps[0], Vec3::new(4.0 / 3.0, 0.0, 0.0));
    assert!(edge > 0.0 && edge < 1.0, "a soft edge where the shadow ends: {edge}");
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::new(2.5, 0.0, 0.0)), 1.0, "open floor");
    // The box's own top faces the spot and is lit (no acne).
    let top = Vec3::new(0.2, 2.5, 0.1);
    let to = lamps[0].at - top;
    assert_eq!(spots.lit(0, top, Vec3::UP, to.normalize(), to.length()), 1.0);
}

#[test]
fn a_tile_is_drawn_again_only_when_what_it_shows_changes() {
    let mut scene = spot_over_box();
    let far = scene.add_mesh(Mesh::cube(1.0));
    scene.add(Object::new(far, Material::matte(Vec3::ONE)).at(30.0, 1.0, 0.0));
    let mut spots = SpotShadows::default();
    let frame = |scene: &Scene, spots: &mut SpotShadows| {
        let mut lamps = placed(scene, 0.0);
        spots.update(scene, 0.0, &models(scene, 0.0), &mut lamps, 3);
        spots.redrawn
    };
    assert_eq!(frame(&scene, &mut spots), 1, "first frame");
    assert_eq!(frame(&scene, &mut spots), 0, "nothing moved");
    scene.objects[2].position.x = 25.0;
    assert_eq!(frame(&scene, &mut spots), 0, "an object out of the spot's range moved");
    scene.objects[0].position.x = 0.3;
    assert_eq!(frame(&scene, &mut spots), 1, "the box under it moved");
    assert!(floor_lit(&spots, &placed_shadowed(&scene), Vec3::new(0.0, 0.0, 0.0)) < 0.5);
    scene.lights[0].aim = Vec3::new(0.3, -1.0, 0.0);
    assert_eq!(frame(&scene, &mut spots), 1, "the spot turned");
    scene.objects[0].casts_shadow = false;
    assert_eq!(frame(&scene, &mut spots), 1, "the box stopped casting shadows");
    assert_eq!(floor_lit(&spots, &placed_shadowed(&scene), Vec3::new(0.3, 0.0, 0.0)), 1.0, "and its shadow is gone");
}

fn placed_shadowed(scene: &Scene) -> Lamp {
    let mut lamps = placed(scene, 0.0);
    plan(scene, 0.0, &mut lamps, &mut Vec::new());
    lamps[0]
}

#[test]
fn the_first_eight_shadowed_spots_get_tiles() {
    let mut scene = spot_over_box();
    let spot = scene.lights[0].clone();
    scene.lights.insert(0, Light { shadows: true, ..Light::point(Vec3::ONE) });
    for i in 0..9 {
        scene.lights.push(Light { at: Vec3::new(i as f32, 4.0, 0.0), ..spot.clone() });
    }
    scene.lights.push(Light { shadows: false, ..spot });
    let mut lamps = placed(&scene, 0.0);
    let mut tiles = Vec::new();
    plan(&scene, 0.0, &mut lamps, &mut tiles);
    let given: Vec<_> = lamps.iter().map(|l| l.shadow).collect();
    let want: Vec<_> = [None].into_iter().chain((0..9).map(Some)).chain([None, None]).collect();
    // A point light casts no shadows; the tenth shadowed spot and the one without shadows get none.
    assert_eq!(given, want.into_iter().map(|t| t.filter(|&t| t < 8)).collect::<Vec<_>>());
    assert_eq!(tiles.len(), 8);
}

#[test]
fn a_spot_inside_its_own_object_is_not_shadowed_by_it() {
    let mut scene = spot_over_box();
    let ball = scene.add_mesh(Mesh::uv_sphere(0.3, 8, 12));
    scene.add(Object::new(ball, Material::matte(Vec3::ONE)).at(0.0, 4.0, 0.0));
    scene.lights[0].on = Some(2);
    scene.lights[0].at = Vec3::ZERO; // at the ball's centre, in its frame
    let (spots, lamps) = shadows_of(&scene, 1);
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::new(2.5, 0.0, 0.0)), 1.0, "the ball doesn't black it out");
    assert_eq!(floor_lit(&spots, &lamps[0], Vec3::ZERO), 0.0, "the box still casts its shadow");
}

#[test]
fn same_tiles_for_any_thread_count() {
    let scene = spot_over_box();
    let (one, _) = shadows_of(&scene, 1);
    let (many, _) = shadows_of(&scene, 6);
    let bits = |s: &SpotShadows| s.maps[0].depth_bits();
    assert_eq!(bits(&one), bits(&many));
}
