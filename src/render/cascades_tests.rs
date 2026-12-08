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
fn each_zone_takes_its_share_of_the_resolution_its_smallest_caster_and_its_refresh() {
    let plain = zones(&Camera::new(Vec3::ZERO));
    assert!(plain.cascades.iter().all(|c| c.size == 2048 && c.min_caster == 0.0 && c.refresh == 1));
    let env = Environment {
        shadow_zone_scale: [1.0, 0.5, 0.3, 0.125],
        shadow_min_caster: [0.0, 2.0, 0.0, 4.0],
        shadow_zone_refresh: [1, 1, 1, 3],
        ..Environment::default()
    };
    let z = Zones::plan(&env, &Camera::new(Vec3::ZERO), 16.0 / 9.0);
    assert_eq!((z.cascades.map(|c| c.size), z.size), ([2048, 1024, 614, 256], 2048));
    let c = z.cascades[1];
    assert!((c.min_caster - 2.0 * c.texel).abs() < 1e-6 && c.texel > plain.cascades[1].texel * 1.9);
    // Straight ahead in zone 1: a caster narrower than two of its texels casts nothing there.
    let p = Vec3::new(0.0, 0.0, -(z.cascades[0].end + c.blend_from) * 0.5);
    assert!(z.casts(1, p, c.texel * 1.01) && !z.casts(1, p, c.texel * 0.99));
    assert!(plain.casts(1, p, c.texel * 0.01), "without the setting it casts");
    // A zone that keeps its map for later steps culls only against its map.
    assert_eq!(z.slices[3], crate::render::casters::EVERYWHERE);
    assert_ne!(z.slices[2], crate::render::casters::EVERYWHERE);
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
