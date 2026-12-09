//! The lighting's building blocks against what they replace and against the
//! CPU: the sun's shadow mask after the depth prepass gives the picture the
//! in-shader lookup gives; the normals and roughness views (normal maps
//! included) match the CPU; the motion view gives the motion a moving, a
//! spinning and a posed (skinned) object and a moving camera really have,
//! on both renderers. Runs on the graphics card if there is one, else WARP.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::{Mat4, Vec3, Vec4};
use lumel::mesh::Mesh;
use lumel::render::{Pane, RenderSettings, Renderer, View};
use lumel::scene::{Material, Object, Scene};
use std::path::Path;

const W: usize = 320;
const H: usize = 180;

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

fn gpu(view: View) -> GpuRenderer {
    GpuRenderer::headless(W, H, settings(view), GpuOptions::default()).expect("a device opens")
}

/// The materials scene (normal maps, metal and roughness maps) from its start.
fn materials() -> (Scene, Camera) {
    let (file, _) = lumel::scene_file::read("scenes/materials.scene").expect("it reads");
    (file.build(Path::new("scenes")).expect("it builds"), file.start_camera())
}

/// (name, scene, panes): the demo from its camera and orthographic from above
/// in a corner, the stress world, and the materials scene.
fn cases() -> Vec<(&'static str, Scene, Vec<Pane>)> {
    let demo = World::Demo.build(None);
    let mut top = Camera::new(Vec3::new(0.5, 30.0, 1.0)).looking_at(Vec3::ZERO);
    (top.projection, top.ortho_size) = (lumel::camera::Projection::Orthographic, 14.0);
    let corner = lumel::camera::Viewport { x: 0.62, y: 0.05, width: 0.33, height: 0.45 };
    let stress = World::Stress { objects: 1_500 };
    let (scene, camera) = materials();
    vec![
        ("demo", demo.clone(), vec![Pane::full(World::Demo.default_camera())]),
        (
            "two panes",
            demo,
            vec![Pane::full(World::Demo.default_camera()), Pane { camera: top, viewport: corner, hide: 0 }],
        ),
        ("stress", stress.build(None), vec![Pane::full(stress.default_camera())]),
        ("materials", scene, vec![Pane::full(camera)]),
    ]
}

#[test]
fn the_shadow_mask_gives_the_picture_the_shader_lookup_gives() {
    // Without smoothing: a level's change can tip an edge's smoothing, which is not the mask's doing.
    let sharp = |gpu: &mut GpuRenderer| gpu.settings.antialias = false;
    for (name, mut scene, panes) in cases() {
        let mut looked_up = gpu(View::Lit);
        sharp(&mut looked_up);
        looked_up.render_panes(&scene, &panes, 1.0).expect("the frame draws");
        scene.env.depth_prepass = true;
        let mut masked = gpu(View::Lit);
        sharp(&mut masked);
        masked.render_panes(&scene, &panes, 1.0).expect("the frame draws");
        let (a, b) = (looked_up.pixels().unwrap(), masked.pixels().unwrap());
        // The mask keeps the sun's share in 8 bits: a level or two at most, nowhere more.
        let d = compare(&a, &b, W, 2);
        println!("{name}: {} pixels differ by more than 2 levels, mean {:.4}", d.different, d.mean);
        assert_eq!(d.different, 0, "{name}: the mask's picture differs (most {})", d.max);
        assert!(d.mean < 0.05, "{name}: mean {}", d.mean);
    }
}

#[test]
fn the_normals_and_roughness_views_match_the_cpu() {
    for view in [View::Normals, View::Roughness] {
        for (name, scene, panes) in cases() {
            let mut cpu = Renderer::with_settings(W, H, settings(view));
            cpu.render_panes(&scene, &panes, 1.0);
            let mut card = gpu(view);
            card.render_panes(&scene, &panes, 1.0).expect("the frame draws");
            let d = compare(cpu.pixels(), &card.pixels().unwrap(), W, 3);
            let share = d.different as f64 / (W * H) as f64;
            println!("{name} {view:?}: {:.3}% of pixels differ, mean {:.3}", share * 100.0, d.mean);
            assert!(share <= 0.005 && d.mean <= 0.5, "{name} {view:?}: {} pixels differ, mean {}", d.different, d.mean);
        }
    }
}

/// A view of a wall straight ahead, 6 m away, and a cube in front of it.
fn stage() -> (Scene, usize, usize) {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let wall =
        scene.add(Object::new(cube, Material::matte(Vec3::splat(0.6))).at(0.0, 0.0, -6.0).scaled(30.0, 20.0, 0.1));
    let block = scene.add(Object::new(cube, Material::matte(Vec3::new(0.8, 0.3, 0.2))).at(0.0, 0.0, -2.0));
    (scene, wall, block)
}

fn camera_at(x: f32) -> Camera {
    Camera::new(Vec3::new(x, 0.0, 2.0)).looking_at(Vec3::new(x, 0.0, -6.0))
}

/// Where `p` lands on the picture through `camera`, in pixels.
fn on_screen(camera: &Camera, p: Vec3) -> [f32; 2] {
    let vp: Mat4 = camera.projection(W as f32 / H as f32) * camera.view();
    let c = vp.transform(Vec4::point(p));
    [(c.x / c.w + 1.0) * 0.5 * W as f32, (1.0 - c.y / c.w) * 0.5 * H as f32]
}

/// Where pixel (`x`, `y`)'s ray through `camera` meets the plane through
/// `at` facing `normal`.
fn hit(camera: &Camera, (x, y): (usize, usize), at: Vec3, normal: Vec3) -> Vec3 {
    let rays = camera.ray_basis(W as f32 / H as f32);
    let ndc = (2.0 * (x as f32 + 0.5) / W as f32 - 1.0, 1.0 - 2.0 * (y as f32 + 0.5) / H as f32);
    let dir = rays.forward + rays.right * ndc.0 + rays.up * ndc.1;
    let t = (at - camera.position).dot(normal) / dir.dot(normal);
    camera.position + dir * t
}

/// The motion a motion view's pixel shows, in pixels (its color's red and
/// green; 8 pixels span the colors, so a level is 1/32 of a pixel).
fn motion_of(pixel: u32) -> [f32; 2] {
    let channel = |shift: u32| (((pixel >> shift) & 255) as f32 - 128.0) / 255.0;
    [channel(16) * 8.0, channel(8) * 8.0]
}

/// Draws `scene` twice on both renderers (`change` makes the second frame's
/// scene and camera from the first's) and returns the motion at each of
/// `pixels`, CPU then card.
fn motion(
    scene: Scene,
    camera: Camera,
    change: impl Fn(&mut Scene, &mut Camera),
    pixels: &[(usize, usize)],
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let mut cpu = Renderer::with_settings(W, H, settings(View::Motion));
    let mut card = gpu(View::Motion);
    let (mut later, mut moved) = (scene.clone(), camera);
    change(&mut later, &mut moved);
    for (s, c) in [(&scene, &camera), (&later, &moved)] {
        cpu.render(s, c, 0.0);
        card.render(s, c, 0.0).expect("the frame draws");
    }
    let card_pixels = card.pixels().unwrap();
    let read = |p: &[u32]| pixels.iter().map(|&(x, y)| motion_of(p[y * W + x])).collect();
    (read(cpu.pixels()), read(&card_pixels))
}

/// Both renderers show `wanted` at every pixel, within 2/32 of a pixel.
fn check(what: &str, (cpu, card): (Vec<[f32; 2]>, Vec<[f32; 2]>), wanted: &[[f32; 2]]) {
    for (k, w) in wanted.iter().enumerate() {
        for (who, got) in [("cpu", cpu[k]), ("card", card[k])] {
            let off = (got[0] - w[0]).abs().max((got[1] - w[1]).abs());
            println!("{what} {who} pixel {k}: {got:?}, wanted {w:?}");
            assert!(off <= 2.0 / 32.0, "{what} on the {who}: pixel {k} moved {got:?}, wanted {w:?}");
        }
    }
}

const PIXELS: [(usize, usize); 3] = [(160, 90), (150, 85), (170, 96)];

#[test]
fn a_moving_object_moves_by_what_it_moved_on_screen() {
    let (scene, _, block) = stage();
    let camera = camera_at(0.0);
    let step = Vec3::new(0.04, -0.03, 0.0);
    let got = motion(scene, camera, |s, _| s.objects[block].position += step, &PIXELS);
    // The cube's front face (z = -1.5) after the move; it was one step back.
    let wanted: Vec<[f32; 2]> = PIXELS
        .iter()
        .map(|&p| {
            let now = hit(&camera, p, Vec3::new(0.0, 0.0, -1.5), Vec3::new(0.0, 0.0, 1.0));
            let (was, is) = (on_screen(&camera, now - step), on_screen(&camera, now));
            [was[0] - is[0], was[1] - is[1]]
        })
        .collect();
    assert!(wanted[0][0] < -0.5, "a real motion: {:?}", wanted[0]);
    check("moving", got, &wanted);
}

#[test]
fn a_spinning_object_moves_by_its_turn() {
    let (mut scene, _, block) = stage();
    let camera = camera_at(0.0);
    scene.objects[block].rotation = Vec3::new(0.0, 0.3, 0.0);
    let turn = 0.05;
    let got = motion(scene, camera, |s, _| s.objects[block].rotation.y += turn, &PIXELS);
    // The front face turned by 0.35 about the cube's centre; each point on it was turned 0.3.
    let centre = Vec3::new(0.0, 0.0, -2.0);
    let turned = |a: f32, v: Vec3| Vec3::new(v.x * a.cos() + v.z * a.sin(), v.y, -v.x * a.sin() + v.z * a.cos());
    let face = turned(0.35, Vec3::new(0.0, 0.0, 0.5));
    let wanted: Vec<[f32; 2]> = PIXELS
        .iter()
        .map(|&p| {
            let now = hit(&camera, p, centre + face, face.normalize());
            let was = centre + turned(-turn, now - centre);
            let (was, is) = (on_screen(&camera, was), on_screen(&camera, now));
            [was[0] - is[0], was[1] - is[1]]
        })
        .collect();
    assert!(wanted[0][0].abs() > 0.5, "a real motion: {:?}", wanted[0]);
    check("spinning", got, &wanted);
}

#[test]
fn a_posed_mesh_moves_by_its_vertices() {
    let (mut scene, _, block) = stage();
    // The cube's own copy, posed (as `game::anim` poses a skinned model's copy each step).
    let posed = scene.add_mesh(Mesh::cube(1.0));
    scene.objects[block].mesh = posed;
    scene.pose_mesh(posed, |_| {});
    let camera = camera_at(0.0);
    let step = Vec3::new(-0.05, 0.02, 0.0);
    let pose = |s: &mut Scene, _: &mut Camera| {
        s.pose_mesh(posed, |v| v.iter_mut().for_each(|v| v.pos += step));
    };
    let got = motion(scene, camera, pose, &PIXELS);
    let wanted: Vec<[f32; 2]> = PIXELS
        .iter()
        .map(|&p| {
            let now = hit(&camera, p, Vec3::new(0.0, 0.0, -1.5), Vec3::new(0.0, 0.0, 1.0));
            let (was, is) = (on_screen(&camera, now - step), on_screen(&camera, now));
            [was[0] - is[0], was[1] - is[1]]
        })
        .collect();
    assert!(wanted[0][0] > 0.5, "a real motion: {:?}", wanted[0]);
    check("posed", got, &wanted);
}

#[test]
fn a_moving_camera_moves_everything_it_sees() {
    let (scene, _, _) = stage();
    let camera = camera_at(0.0);
    let got = motion(scene, camera, |_, c| *c = camera_at(0.03), &[(160, 90), (40, 30), (300, 160)]);
    // The cube's front face at the centre, the wall at the corners; the camera then was at x = 0.
    let wanted: Vec<[f32; 2]> = [(160, 90), (40, 30), (300, 160)]
        .iter()
        .map(|&p| {
            let z = if p == (160, 90) { -1.5 } else { -5.95 };
            let now = hit(&camera_at(0.03), p, Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, 1.0));
            let (was, is) = (on_screen(&camera, now), on_screen(&camera_at(0.03), now));
            [was[0] - is[0], was[1] - is[1]]
        })
        .collect();
    assert!(wanted[0][0] > 0.5 && wanted[1][0] < wanted[0][0], "near moves more: {wanted:?}");
    check("camera", got, &wanted);
}
