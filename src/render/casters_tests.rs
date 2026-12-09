//! Culling casters per zone changes no lookup the camera can make: many
//! cameras (perspective, orthographic, rolled, narrow), suns from low to
//! overhead, tall pillars and floating boxes; every lookup at points all
//! through each view, culled against drawing every caster that reaches the
//! map. Without the padding the same check fails.

use super::*;
use crate::math::Mat4;
use crate::mesh::Mesh;
use crate::render::cascades::Zones;
use crate::render::sun_shadows::SunShadows;
use crate::scene::{Material, Object};

/// Tall pillars on a wide grid, boxes floating among them (some spinning),
/// on a floor that casts nothing.
fn world() -> Scene {
    let mut scene = Scene::default();
    scene.env.shadow_resolution = 256;
    let (cube, floor) = (scene.add_mesh(Mesh::cube(1.0)), scene.add_mesh(Mesh::grid(400.0, 4)));
    let white = Material::matte(Vec3::ONE);
    for k in 0..900 {
        let (x, z) = ((k % 30) as f32 * 11.0 - 160.0, (k / 30) as f32 * 11.0 - 160.0);
        let height = 4.0 + (k * 7 % 13) as f32 * 3.0;
        scene.add(Object::new(cube, white.clone()).at(x, height * 0.5, z).scaled(1.2, height, 1.2));
        let lift = 3.0 + (k * 5 % 11) as f32 * 2.0;
        let mut o = Object::new(cube, white.clone()).at(x + 4.0, lift, z + 5.5).scaled(2.5, 0.6, 1.5);
        if k % 4 == 0 {
            o = o.spinning(0.0, 1.3, 0.4);
        }
        if k % 9 == 0 {
            o.shadow_opacity = 0.5;
        }
        scene.add(o);
    }
    scene.add(Object::new(floor, white).no_shadow());
    scene
}

fn cameras() -> Vec<Camera> {
    let mut top = Camera::new(Vec3::new(10.0, 60.0, 10.0)).looking_at(Vec3::ZERO);
    (top.projection, top.ortho_size) = (crate::camera::Projection::Orthographic, 80.0);
    let mut rolled = Camera::new(Vec3::new(5.0, 10.0, 5.0)).looking_at(Vec3::new(-50.0, 0.0, -50.0));
    rolled.roll = 0.7;
    let mut narrow = Camera::new(Vec3::new(0.0, 3.0, 60.0)).looking_at(Vec3::new(0.0, 0.0, -100.0));
    narrow.fov_y = 0.3;
    vec![
        Camera::new(Vec3::new(0.0, 2.0, 0.0)),
        Camera::new(Vec3::new(20.0, 40.0, 30.0)).looking_at(Vec3::ZERO),
        Camera::new(Vec3::new(-30.0, 5.0, 10.0)).looking_at(Vec3::new(40.0, 25.0, -60.0)),
        top,
        rolled,
        narrow,
    ]
}

/// A point anywhere in `camera`'s view out to `distance`, a third of them on its edges.
fn point_in_view(camera: &Camera, aspect: f32, distance: f32, rand: &mut impl FnMut() -> f32) -> Vec3 {
    let edge = |r: f32, k: f32| {
        if k < 0.15 {
            -1.0
        } else if k < 0.3 {
            1.0
        } else {
            r * 2.0 - 1.0
        }
    };
    let (nx, ny) = (edge(rand(), rand()), edge(rand(), rand()));
    let depth = camera.near + (distance - camera.near) * rand();
    let (w, h) = match camera.projection {
        crate::camera::Projection::Perspective => {
            let t = (camera.fov_y * 0.5).tan();
            (t * aspect * depth, t * depth)
        }
        crate::camera::Projection::Orthographic => (camera.ortho_size * 0.5 * aspect, camera.ortho_size * 0.5),
    };
    camera.position + camera.forward() * depth + camera.right() * (w * nx) + camera.up() * (h * ny)
}

/// Over every camera and sun: (lookups that differ, texels that differ)
/// between maps drawn with `keeps` and maps drawn with every caster that reaches them.
fn compare(keeps: impl Fn(&Zones, usize, Vec3, f32) -> bool + Copy) -> (usize, usize) {
    let mut scene = world();
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.3)).collect();
    let mut seed = 11u32;
    let mut rand = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    let (mut lookups, mut texels, aspect) = (0, 0, 16.0 / 9.0);
    // Height above the horizon and turn, in degrees: from a low evening sun to straight overhead.
    for (up, turn) in [(4.0f32, 30.0f32), (12.0, 200.0), (35.0, 120.0), (60.0, 300.0), (85.0, 10.0), (90.0, 0.0)] {
        let (up, turn) = (up.to_radians(), turn.to_radians());
        scene.env.sun_dir = Vec3::new(up.cos() * turn.cos(), up.sin(), up.cos() * turn.sin()).normalize();
        for camera in cameras() {
            let (mut culled, mut full) = (SunShadows::default(), SunShadows::default());
            culled.draw(&scene, &models, (&camera, aspect), 0.3, 4, keeps);
            full.draw(&scene, &models, (&camera, aspect), 0.3, 4, Zones::touches);
            let distance = culled.zones().distance;
            for _ in 0..3000 {
                let p = point_in_view(&camera, aspect, distance, &mut rand);
                let n = Vec3::new(rand() - 0.5, rand() - 0.3, rand() - 0.5).normalize();
                lookups += (culled.sample(p, n).to_bits() != full.sample(p, n).to_bits()) as usize;
            }
            let (a, b) = (culled.map_bits(), full.map_bits());
            texels += a.iter().flatten().zip(b.iter().flatten()).filter(|(x, y)| x != y).count();
        }
    }
    (lookups, texels)
}

#[test]
fn culling_changes_no_lookup_the_camera_can_make() {
    let (lookups, texels) = compare(Zones::casts);
    assert_eq!(lookups, 0, "lookups changed by culling");
    assert!(texels > 10_000, "culling left out casters whose texels no lookup reads: {texels} texels");
}

#[test]
fn without_the_padding_culling_would_change_lookups() {
    // The same culling with the filter, normal offset and rounding room taken out.
    let bare = |z: &Zones, i: usize, c: Vec3, r: f32| {
        z.touches(i, c, r) && Slice { pad: 0.0, ..z.slices[i] }.reaches(z.sun, c, r)
    };
    let (lookups, _) = compare(bare);
    assert!(lookups > 0, "the check above could not tell missing padding");
}

#[test]
fn a_caster_is_kept_only_while_its_shadow_can_fall_in_view() {
    // The camera at the origin looks down -z; the sun is straight overhead.
    let env = crate::scene::Environment { sun_dir: Vec3::UP, ..Default::default() };
    let zones = Zones::plan(&env, &Camera::new(Vec3::ZERO), 1.0);
    let last = zones.count - 1;
    let keeps = |at: Vec3| (0..zones.count).any(|i| zones.casts(i, at, 1.0));
    assert!(keeps(Vec3::new(0.0, 30.0, -20.0)), "high above the view: its shadow falls in it");
    assert!(!keeps(Vec3::new(0.0, 30.0, 40.0)), "behind the camera");
    assert!(!keeps(Vec3::new(400.0, 0.0, -20.0)), "far off to the side");
    assert!(zones.casts(last, Vec3::new(0.0, 0.0, -140.0), 1.0) && !zones.casts(0, Vec3::new(0.0, 0.0, -140.0), 1.0));
}

#[test]
fn the_sphere_holds_the_object_however_it_turns() {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(2.0));
    scene.add(
        Object::new(cube, Material::matte(Vec3::ONE)).at(1.0, 2.0, 3.0).scaled(1.0, 3.0, -2.0).spinning(1.0, 2.0, 0.5),
    );
    scene.add(Object::new(cube, Material::matte(Vec3::ONE)).no_shadow());
    let (center, radius) = sphere(&scene, 0, 0.7).expect("it casts");
    assert_eq!(center, Vec3::new(1.0, 2.0, 3.0));
    assert!((radius - 3.0f32.sqrt() * 3.0).abs() < 1e-5, "{radius}");
    for corner in &scene.mesh(cube).vertices {
        let p = scene.objects[0].model_matrix(0.7).transform_point(corner.pos);
        assert!((p - center).length() <= radius * 1.0001);
    }
    assert_eq!(sphere(&scene, 1, 0.0), None, "casts no shadow");
}
