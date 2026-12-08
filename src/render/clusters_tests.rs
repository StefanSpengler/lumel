//! The cluster grid: every light reaches only the clusters it lists in, at
//! borders and edges, behind the camera, with a huge range, past the caps.

use super::*;
use crate::render::lights::{falloff, placed};
use crate::scene::{Light, Scene};

fn camera() -> Camera {
    Camera::new(Vec3::new(0.0, 3.0, 10.0)).looking_at(Vec3::new(0.0, 1.0, 0.0))
}

fn lit(lights: Vec<Light>) -> Scene {
    let mut scene = Scene::default();
    scene.lights = lights;
    scene
}

fn grid_of(lights: Vec<Light>, camera: &Camera) -> LightGrid {
    let mut grid = LightGrid::default();
    grid.build(&placed(&lit(lights), 0.0), camera, 16.0 / 9.0);
    grid
}

/// Random points (seeded) inside the camera's view, out to `depth` metres.
fn points_in_view(camera: &Camera, count: usize, depth: f32) -> Vec<Vec3> {
    let mut seed = 11u32;
    let mut rand = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    (0..count)
        .map(|_| {
            let (x, y, d) = (rand() * 2.0 - 1.0, rand() * 2.0 - 1.0, camera.near + rand() * depth);
            let (from, dir) = camera.ray(16.0 / 9.0, x, y);
            from + dir * (d / dir.dot(camera.forward()))
        })
        .collect()
}

/// Every point a light reaches finds it in its cluster's list.
fn every_reached_point_finds_its_lights(grid: &LightGrid, points: &[Vec3]) -> usize {
    let mut reached = 0;
    for &p in points {
        for (i, lamp) in grid.lamps.iter().enumerate() {
            let d = lamp.at - p;
            if falloff(d.dot(d), lamp.inv_range2) > 0.0 {
                reached += 1;
                assert!(grid.lights_at(p).contains(&(i as u32)), "light {i} reaches {p:?} but its cluster lacks it");
            }
        }
    }
    reached
}

#[test]
fn a_light_straddling_clusters_is_in_every_one_it_reaches() {
    let camera = camera();
    let lights = (0..12)
        .map(|i| {
            let at = Vec3::new(i as f32 * 1.7 - 9.0, (i % 3) as f32, -(i as f32) * 2.5);
            Light { range: 1.0 + i as f32 * 0.7, ..Light::point(at) }
        })
        .collect();
    let grid = grid_of(lights, &camera);
    assert_eq!(grid.lamps.len(), 12);
    let reached = every_reached_point_finds_its_lights(&grid, &points_in_view(&camera, 20_000, 40.0));
    assert!(reached > 500, "the test points reach lights often enough: {reached}");
    // And lists stay short: a small light far to the left is not in the right half's clusters.
    let small = grid_of(vec![Light { range: 0.5, ..Light::point(Vec3::new(-6.0, 1.0, 0.0)) }], &camera);
    let listed = small.cells.iter().filter(|c| c[1] > 0).count();
    assert!(listed > 0 && listed < CELLS / 50, "{listed} clusters");
    assert!(small.lights_at(Vec3::new(6.0, 1.0, 0.0)).is_empty());
}

#[test]
fn lights_behind_the_camera_are_left_out_and_one_around_it_covers_the_screen() {
    let camera = camera();
    let behind = Light { range: 3.0, ..Light::point(Vec3::new(0.0, 3.0, 20.0)) };
    let around = Light { range: 4.0, ..Light::point(Vec3::new(0.0, 3.0, 11.0)) };
    let grid = grid_of(vec![behind, around], &camera);
    assert_eq!(grid.lamps.iter().map(|l| l.index).collect::<Vec<_>>(), [1], "behind: not in the view");
    // Around the camera: every tile of the near slices lists it.
    for y in 0..TILES_Y {
        for x in 0..TILES_X {
            assert_eq!(grid.cells[y * TILES_X + x][1], 1, "tile {x},{y}");
        }
    }
    every_reached_point_finds_its_lights(&grid, &points_in_view(&camera, 5_000, 6.0));
}

#[test]
fn a_huge_light_is_in_every_cluster_and_the_caps_keep_the_first_lights() {
    let camera = camera();
    let huge = |i: usize| Light { range: 50_000.0, ..Light::point(Vec3::new(i as f32 * 0.01, 1.0, 0.0)) };
    let grid = grid_of(vec![huge(0)], &camera);
    assert!(grid.cells.iter().all(|c| c[1] == 1), "every cluster");
    // 300 lights reaching everywhere: the view keeps the first 256, each cluster the first 64.
    let grid = grid_of((0..300).map(huge).collect(), &camera);
    assert_eq!((grid.lamps.len(), grid.left_out, grid.full), (MAX_VIEW_LIGHTS, 300 - MAX_VIEW_LIGHTS, CELLS));
    assert_eq!(grid.lamps.last().map(|l| l.index), Some(255), "the lowest numbers");
    let first: Vec<u32> = (0..MAX_CLUSTER_LIGHTS as u32).collect();
    assert!((0..CELLS).all(|c| {
        let [start, count] = grid.cells[c];
        grid.items[start as usize..(start + count) as usize] == first[..]
    }));
}

#[test]
fn lists_are_in_scene_order_and_the_same_every_build() {
    let camera = camera();
    let lights: Vec<Light> = (0..60)
        .map(|i| Light { range: 3.0, ..Light::point(Vec3::new((i % 10) as f32 - 5.0, 1.0, -((i / 10) as f32))) })
        .collect();
    let a = grid_of(lights.clone(), &camera);
    assert!((0..CELLS).all(|c| {
        let [start, count] = a.cells[c];
        a.items[start as usize..(start + count) as usize].windows(2).all(|w| w[0] < w[1])
    }));
    let mut b = grid_of(vec![Light::point(Vec3::ZERO); 3], &camera);
    b.build(&placed(&lit(lights), 0.0), &camera, 16.0 / 9.0);
    assert_eq!((a.cells, a.items), (b.cells, b.items), "a reused grid builds the same lists");
}

#[test]
fn an_orthographic_view_finds_its_lights_too() {
    let mut camera = camera();
    camera.projection = crate::camera::Projection::Orthographic;
    let lights = (0..8).map(|i| Light { range: 2.0, ..Light::point(Vec3::new(i as f32 - 4.0, 1.0, 0.0)) }).collect();
    let grid = grid_of(lights, &camera);
    let reached = every_reached_point_finds_its_lights(&grid, &points_in_view(&camera, 20_000, 20.0));
    assert!(reached > 100, "{reached}");
}
