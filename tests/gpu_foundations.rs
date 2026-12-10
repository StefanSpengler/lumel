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
use lumel::gpu12::D3d12Renderer;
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

fn gpu(view: View) -> D3d12Renderer {
    D3d12Renderer::headless(W, H, settings(view), false).expect("a device opens")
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
    let sharp = |gpu: &mut D3d12Renderer| gpu.settings.antialias = false;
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
            println!("{name} {view:?}: {} pixels differ, mean {:.3}", d.different, d.mean);
            // Measured on the RTX 3060 Ti (2026-12-10): at worst 8 pixels, a mean of 0.248.
            let ok = d.different <= 11 && d.mean <= 0.273;
            assert!(ok, "{name} {view:?}: {} pixels differ, mean {}", d.different, d.mean);
        }
    }
}

/// A view of a wall straight ahead, 6 m away, and a cube in front of it;
/// a ball, low on the left, comes between them in the scene but after them
/// on the card (drawn by mesh), so the card has to find each object's frame before.
fn stage() -> (Scene, usize, usize) {
    let mut scene = Scene::default();
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let ball = scene.add_mesh(Mesh::uv_sphere(0.5, 12, 16));
    let wall =
        scene.add(Object::new(cube, Material::matte(Vec3::splat(0.6))).at(0.0, 0.0, -6.0).scaled(30.0, 20.0, 0.1));
    scene.add(Object::new(ball, Material::matte(Vec3::new(0.2, 0.5, 0.8))).at(-2.5, -1.2, -3.0));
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
    let (mut later, mut moved) = (scene.clone(), camera);
    change(&mut later, &mut moved);
    let frames = [(scene, vec![Pane::full(camera)]), (later, vec![Pane::full(moved)])];
    frames_motion(&frames, pixels).pop().expect("two frames")
}

/// The motion at some pixels, CPU then card.
type Motions = (Vec<[f32; 2]>, Vec<[f32; 2]>);

/// Draws each of `frames` (a scene and its panes) in turn on both renderers
/// and returns, after each, the motion at each of `pixels`, CPU then card.
fn frames_motion(frames: &[(Scene, Vec<Pane>)], pixels: &[(usize, usize)]) -> Vec<Motions> {
    let mut cpu = Renderer::with_settings(W, H, settings(View::Motion));
    let mut card = gpu(View::Motion);
    let read = |p: &[u32]| pixels.iter().map(|&(x, y)| motion_of(p[y * W + x])).collect();
    let mut got = Vec::new();
    for (scene, panes) in frames {
        cpu.render_panes(scene, panes, 0.0);
        card.render_panes(scene, panes, 0.0).expect("the frame draws");
        got.push((read(cpu.pixels()), read(&card.pixels().unwrap())));
    }
    got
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
fn a_meshs_first_pose_moves_nothing_and_each_later_pose_moves_by_its_step() {
    let (mut scene, _, block) = stage();
    let posed = scene.add_mesh(Mesh::cube(1.0));
    scene.objects[block].mesh = posed;
    let step = Vec3::new(-0.05, 0.02, 0.0);
    let camera = camera_at(0.0);
    // Never posed, posed for the first time (no pose before it to move from), then
    // posed again three times (the card reuses its spare vertex buffer from the third pose).
    let mut frames = vec![(scene.clone(), vec![Pane::full(camera)])];
    for _ in 0..4 {
        let mut next = frames.last().expect("one").0.clone();
        next.pose_mesh(posed, |v| v.iter_mut().for_each(|v| v.pos += step));
        frames.push((next, vec![Pane::full(camera)]));
    }
    let got = frames_motion(&frames, &PIXELS);
    let still = vec![[0.0; 2]; PIXELS.len()];
    // The front face stays at z = -1.5: each pose moves it across by one step.
    let moved: Vec<[f32; 2]> = PIXELS
        .iter()
        .map(|&p| {
            let now = hit(&camera, p, Vec3::new(0.0, 0.0, -1.5), Vec3::new(0.0, 0.0, 1.0));
            let (was, is) = (on_screen(&camera, now - step), on_screen(&camera, now));
            [was[0] - is[0], was[1] - is[1]]
        })
        .collect();
    assert!(moved[0][0] > 0.5, "a real motion: {:?}", moved[0]);
    check("never posed", got[0].clone(), &still);
    check("first pose", got[1].clone(), &still);
    for (k, pose) in got.iter().enumerate().skip(2) {
        check(&format!("pose {k}"), pose.clone(), &moved);
    }
}

#[test]
fn turning_the_motion_view_on_mid_animation_starts_from_still() {
    let (mut scene, _, block) = stage();
    let posed = scene.add_mesh(Mesh::cube(1.0));
    scene.objects[block].mesh = posed;
    let camera = camera_at(0.0);
    let mut cpu = Renderer::with_settings(W, H, settings(View::Lit));
    let mut card = gpu(View::Lit);
    // Posed every frame, lit for three frames, then in the motion view: its first frame has no frame before.
    for frame in 0..5 {
        scene.pose_mesh(posed, |v| v.iter_mut().for_each(|v| v.pos.x -= 0.05));
        if frame == 3 {
            (cpu.settings.view, card.settings.view) = (View::Motion, View::Motion);
        }
        cpu.render(&scene, &camera, 0.0);
        card.render(&scene, &camera, 0.0).expect("the frame draws");
        if frame >= 3 {
            let card_pixels = card.pixels().unwrap();
            for (who, p) in [("cpu", cpu.pixels()), ("card", &card_pixels[..])] {
                let m = motion_of(p[90 * W + 160]);
                println!("frame {frame} {who}: {m:?}");
                let moved = m[0] > 0.5;
                assert_eq!(moved, frame == 4, "frame {frame} on the {who}: the centre moved {m:?}");
            }
        }
    }
}

#[test]
fn each_pane_moves_by_its_own_camera() {
    let (scene, _, _) = stage();
    // The main view's camera moves; the corner's, looking at the same scene, stays.
    let corner = lumel::camera::Viewport { x: 0.62, y: 0.05, width: 0.33, height: 0.45 };
    let panes = |x: f32| vec![Pane::full(camera_at(x)), Pane { camera: camera_at(0.0), viewport: corner, hide: 0 }];
    let (main, side) = ((60, 140), (250, 50));
    let got = frames_motion(&[(scene.clone(), panes(0.0)), (scene, panes(0.03))], &[main, side]);
    let (cpu, card) = &got[1];
    for (who, m) in [("cpu", cpu), ("card", card)] {
        println!("two panes {who}: main {:?}, corner {:?}", m[0], m[1]);
        assert!(m[0][0] > 0.25, "{who}: the main view's wall moved {:?}", m[0]);
        assert!(m[1][0].abs().max(m[1][1].abs()) <= 1.0 / 32.0, "{who}: the corner moved {:?}", m[1]);
    }
    let off = (cpu[0][0] - card[0][0]).abs().max((cpu[0][1] - card[0][1]).abs());
    assert!(off <= 2.0 / 32.0, "the renderers' main views differ: {:?} and {:?}", cpu[0], card[0]);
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
