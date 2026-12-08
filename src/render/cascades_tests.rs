//! The sun's zones: splits, every slice inside its map, whole-texel moves
//! and fixed sizes, picking with bands and the fade, softness in metres.

use super::*;

fn zones(camera: &Camera) -> Zones {
    Zones::plan(&Environment::default(), camera, 16.0 / 9.0)
}

#[test]
fn splits_run_from_near_to_the_distance_between_even_and_logarithmic() {
    let even = splits(1.0, 100.0, 4, 0.0);
    assert_eq!(even, [1.0, 25.75, 50.5, 75.25, 100.0]);
    let log = splits(1.0, 100.0, 2, 1.0);
    assert!((log[1] - 10.0).abs() < 1e-4 && log[2] == 100.0, "{log:?}");
    let half = splits(1.0, 100.0, 2, 0.5);
    assert!((half[1] - (50.5 + 10.0) * 0.5).abs() < 1e-4, "{half:?}");
}

#[test]
fn each_zone_holds_its_whole_slice_and_the_band_before_it() {
    let mut top_down = Camera::new(Vec3::new(-40.0, 30.0, 7.0)).looking_at(Vec3::ZERO);
    top_down.projection = Projection::Orthographic;
    for camera in [Camera::new(Vec3::new(3.0, 2.0, 1.0)), top_down] {
        let aspect = 16.0 / 9.0;
        let z = Zones::plan(&Environment::default(), &camera, aspect);
        let rays = camera.ray_basis(aspect);
        let mut from = camera.near.max(0.01);
        for (i, c) in z.cascades[..z.count].iter().enumerate() {
            for depth in [from, c.end] {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
                    let p = match camera.projection {
                        Projection::Perspective => camera.position + rays.dir(sx, sy) * depth,
                        Projection::Orthographic => {
                            let (h, w) = (camera.ortho_size * 0.5, camera.ortho_size * 0.5 * aspect);
                            camera.position
                                + camera.forward() * depth
                                + camera.right() * (w * sx)
                                + camera.up() * (h * sy)
                        }
                    };
                    let clip = c.light_vp.transform_point(p);
                    assert!(clip.x.abs() < 1.0 && clip.y.abs() < 1.0 && clip.z.abs() < 1.0, "zone {i}: {clip:?}");
                }
            }
            from = c.blend_from;
        }
    }
}

#[test]
fn moving_the_camera_moves_each_map_by_whole_blocks_and_turning_keeps_its_size() {
    let base = zones(&Camera::new(Vec3::new(0.0, 2.0, 0.0)));
    for step in 1..40 {
        let mut camera = Camera::new(Vec3::new(step as f32 * 0.173, 2.0, step as f32 * -0.091));
        camera.rotate(step as f32 * 0.05, step as f32 * 0.01);
        let z = zones(&camera);
        for (a, b) in base.cascades.iter().zip(&z.cascades) {
            assert_eq!(a.radius, b.radius, "the size depends only on the lens");
            for k in 0..2 {
                let blocks = (b.center[k] - a.center[k]) / (a.texel * BOX);
                assert!((blocks - blocks.round()).abs() < 1e-3, "moved {blocks} 3x3 blocks");
            }
        }
    }
}

#[test]
fn picking_blends_into_the_next_zone_and_fades_at_the_distance() {
    let z = zones(&Camera::new(Vec3::ZERO));
    assert_eq!(z.count, 4);
    let c0 = z.cascades[0];
    assert_eq!(z.pick(1.0), Some((0, 0.0)));
    assert_eq!(z.pick(c0.blend_from), Some((0, 0.0)));
    let (i, t) = z.pick((c0.blend_from + c0.end) * 0.5).unwrap();
    assert!(i == 0 && (t - 0.5).abs() < 1e-3, "{t}");
    assert_eq!(z.pick(c0.end), Some((1, 0.0)));
    assert_eq!(z.pick(149.0).map(|p| p.0), Some(3));
    assert_eq!(z.pick(150.0), None);
    assert_eq!(z.pick(f32::NAN), None);
    assert_eq!(z.faded(0.2, 100.0), 0.2);
    assert!((z.faded(0.0, 142.5) - 0.5).abs() < 1e-4, "half way through the last 15 m");
}

#[test]
fn softness_stays_in_metres_until_a_zone_reaches_its_limits() {
    let env = Environment { shadow_softness: 0.2, ..Environment::default() };
    let z = Zones::plan(&env, &Camera::new(Vec3::ZERO), 16.0 / 9.0);
    for c in &z.cascades {
        let width = (BOX + c.widen) * c.texel;
        assert!(c.widen == MAX_WIDEN || c.widen == 0.0 || (width - 0.2).abs() < 1e-4, "{c:?}");
        assert!((c.normal_offset - NORMAL_OFFSET * width).abs() < 1e-6);
    }
    assert!(z.cascades[0].widen > 0.0 && z.cascades[3].widen == 0.0);
}
