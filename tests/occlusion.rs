//! Occlusion culling (`src/gpu/occlusion.rs`) only skips work: every scene
//! in `scenes/` and the big built-in worlds draw the same pixels, frame after
//! frame while the camera moves, with it on and off; an object that comes
//! into view as the camera turns, or out from behind an occluder that moves
//! away, is drawn that same frame. And it really leaves hidden objects out.
//! On the graphics card if there is one, else on WARP. Its leaks: `occlusion_leaks.rs`.

#![cfg(windows)]

use lumel::camera::{Camera, Viewport};
use lumel::control::{Input, Player};
use lumel::demo::World;
use lumel::game::{advance, Game};
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{Pane, RenderSettings};
use lumel::scene::{Material, Object, Scene};
use std::path::Path;

fn open(width: usize, height: usize) -> GpuRenderer {
    let make = |software| {
        GpuRenderer::headless(width, height, RenderSettings::default(), GpuOptions { software, debug: false })
    };
    let gpu = make(false).or_else(|_| make(true)).expect("a device opens");
    if std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    gpu
}

/// Two renderers, one with occlusion and one without, fed the same frames.
struct Pair {
    on: GpuRenderer,
    off: GpuRenderer,
    frames: usize,
}

impl Pair {
    fn new(width: usize, height: usize) -> Pair {
        Pair { on: open(width, height), off: open(width, height), frames: 0 }
    }

    /// Draws `scene` from `camera` on both; panics where a pixel differs.
    fn frame(&mut self, what: &str, scene: &Scene, camera: &Camera, time: f32) -> Vec<u32> {
        self.panes(what, scene, &[Pane::full(*camera)], time)
    }

    /// Draws `scene` through `panes` on both; panics where a pixel differs.
    fn panes(&mut self, what: &str, scene: &Scene, panes: &[Pane], time: f32) -> Vec<u32> {
        let mut with = scene.clone();
        with.env.occlusion_culling = true;
        let mut without = scene.clone();
        without.env.occlusion_culling = false;
        self.on.render_panes(&with, panes, time).unwrap();
        self.off.render_panes(&without, panes, time).unwrap();
        let (a, b) = (self.on.pixels().unwrap(), self.off.pixels().unwrap());
        let different = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert_eq!(different, 0, "{what}, frame {}: {different} pixels differ with occlusion on", self.frames);
        self.frames += 1;
        a
    }
}

/// The world of the scene file at `path` after its first three steps (its
/// scripts have started and spawned what they spawn at the start).
fn world(path: &Path) -> (Game, lumel::scene_file::SceneFile) {
    let (scene_file, _, textures) = lumel::scene_file::read_with_images(path.to_str().unwrap()).unwrap();
    let mut game = Game::from_scene_file_with(&scene_file, path.parent().unwrap(), &textures).unwrap();
    let mut player = Player::new(game.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    let mut settings = RenderSettings::default();
    for _ in 0..3 {
        advance(&mut player, &mut game, &Input::default(), &mut settings);
    }
    (game, scene_file)
}

#[test]
fn every_scene_draws_the_same_pixels_with_occlusion_on_and_off() {
    let mut pair = Pair::new(320, 180);
    let mut scenes: Vec<_> = std::fs::read_dir("scenes")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "scene"))
        .collect();
    scenes.sort();
    assert!(scenes.len() > 30, "the scenes were found");
    for path in &scenes {
        let (game, scene_file) = world(path);
        // Bench's orbit, a frame every 0.4 s: each new view reveals what the last hid.
        for k in 0..6 {
            let t = k as f32 * 0.4;
            pair.frame(&path.display().to_string(), game.scene(), &scene_file.orbit_camera(t), t);
        }
    }
    // The big built-in worlds, culled on the card, from their orbits.
    for world in [World::Stress { objects: 20_000 }, World::Textured { objects: 5_000 }] {
        let scene = world.build(None);
        for k in 0..6 {
            let t = k as f32 * 0.4;
            pair.frame(world.name(), &scene, &world.orbit_camera(t), t);
        }
    }
}

#[test]
fn the_city_draws_the_same_pixels_at_full_size_and_leaves_most_out() {
    let mut pair = Pair::new(1280, 720);
    let (game, scene_file) = world(Path::new("scenes/city.scene"));
    for k in 0..10 {
        let t = k as f32 * 0.25;
        pair.frame("city", game.scene(), &scene_file.orbit_camera(t), t);
    }
    let c = pair.on.occlusion_counts(0).unwrap().expect("occlusion ran");
    println!("city: {c:?}");
    assert!(c.on, "occlusion stays on in the city");
    assert!(c.hidden > c.shown * 4, "most of what is in view is hidden: {c:?}");
    assert!(c.drawn < (c.shown + c.hidden) / 2, "the scene pass leaves most of it out: {c:?}");
    let off = pair.off.occlusion_counts(0).unwrap();
    assert_eq!(off, None, "nothing runs with it off");
}

#[test]
fn split_views_and_the_depth_prepass_draw_the_same_pixels() {
    let mut pair = Pair::new(640, 360);
    let (game, file) = world(Path::new("scenes/city.scene"));
    let mut scene = game.scene().clone();
    let half = |x: f32, camera: Camera| Pane {
        viewport: Viewport { x, y: 0.0, width: 0.5, height: 1.0 },
        ..Pane::full(camera)
    };
    for k in 0..16 {
        let t = k as f32 * 0.2;
        scene.env.depth_prepass = k >= 8;
        let panes = [half(0.0, file.orbit_camera(t)), half(0.5, file.orbit_camera(t + 3.0))];
        pair.panes("city in two halves", &scene, &panes, t);
    }
    for pane in 0..2 {
        let c = pair.on.occlusion_counts(pane).unwrap().expect("each half counts");
        assert!(c.on && c.hidden > c.shown, "half {pane}: {c:?}");
    }
}

/// What occlusion does in the big worlds over bench's orbit: objects drawn,
/// shown and hidden, on or off. `cargo test --release --test occlusion counts -- --ignored --nocapture`
#[test]
#[ignore]
fn counts() {
    let mut gpu = open(1920, 1080);
    let (city, file) = world(Path::new("scenes/city.scene"));
    let worlds = [World::Stress { objects: 50_000 }, World::Textured { objects: 10_000 }];
    let built: Vec<_> = worlds.iter().map(|w| w.build(None)).collect();
    let cases = [
        ("city", city.scene(), Box::new(|t| file.orbit_camera(t)) as Box<dyn Fn(f32) -> Camera>),
        ("stress 50k", &built[0], Box::new(|t| worlds[0].orbit_camera(t))),
        ("textured 10k", &built[1], Box::new(|t| worlds[1].orbit_camera(t))),
    ];
    for (name, scene, camera) in cases {
        let mut last = None;
        for k in 0..240 {
            let t = k as f32 / 60.0;
            gpu.render(scene, &camera(t), t).unwrap();
            last = gpu.occlusion_counts(0).unwrap().or(last);
            if k % 40 == 39 {
                println!("{name} t={t:.2}: {last:?}");
            }
        }
    }
}

/// A wall before the camera, a red ball behind it, and 1,100 small grey
/// boxes far off to the side (so the world is culled on the card).
fn walled() -> (Scene, usize, usize) {
    let mut s = Scene::default();
    let cube = s.add_mesh(Mesh::cube(1.0));
    let ball = s.add_mesh(Mesh::uv_sphere(1.0, 16, 32));
    let grey = Material::matte(Vec3::new(0.5, 0.5, 0.5));
    for i in 0..1100 {
        let (x, z) = ((i % 40) as f32 * 2.0 - 40.0, (i / 40) as f32 * 2.0 + 30.0);
        s.add(Object::new(cube, grey.clone()).at(x, 0.5, z).scaled(0.5, 0.5, 0.5));
    }
    let wall = s.add(Object::new(cube, grey).at(0.0, 2.0, -5.0).scaled(12.0, 6.0, 0.5));
    let red = s.add(Object::new(ball, Material::matte(Vec3::new(0.9, 0.1, 0.1))).at(0.0, 1.5, -12.0));
    (s, wall, red)
}

/// How many pixels are the red ball's.
fn red(pixels: &[u32]) -> usize {
    let reddish = |p: u32| {
        let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
        r > g + 40 && r > b + 40
    };
    pixels.iter().filter(|&&p| reddish(p)).count()
}

#[test]
fn an_object_whose_occluder_moves_away_is_drawn_that_frame() {
    let (mut scene, wall, _) = walled();
    let camera = Camera::new(Vec3::new(0.0, 1.5, 0.0)).looking_at(Vec3::new(0.0, 1.5, -10.0));
    let mut pair = Pair::new(320, 180);
    for _ in 0..4 {
        let pixels = pair.frame("behind the wall", &scene, &camera, 0.0);
        assert_eq!(red(&pixels), 0, "the ball is behind the wall");
    }
    let c = pair.on.occlusion_counts(0).unwrap().unwrap();
    assert!(c.on && c.hidden == 1 && c.drawn == 1, "the ball is left out: {c:?}");
    // The wall drops away: the very next frame shows the ball.
    scene.objects[wall].position.y = -20.0;
    let pixels = pair.frame("the wall gone", &scene, &camera, 0.0);
    assert!(red(&pixels) > 100, "the ball shows the frame the wall goes");
}

#[test]
fn an_object_coming_into_view_as_the_camera_turns_is_drawn_that_frame() {
    let (scene, _, _) = walled();
    let mut pair = Pair::new(320, 180);
    // Looking at the wall from beside it, then turning round its end to the ball.
    let eye = Vec3::new(8.0, 1.5, -2.0);
    for k in 0..8 {
        let look = Vec3::new(0.0, 1.5, -5.0).lerp(Vec3::new(0.0, 1.5, -12.0), k as f32 / 7.0);
        let camera = Camera::new(eye + Vec3::new(k as f32 * 0.8, 0.0, -(k as f32) * 1.2)).looking_at(look);
        pair.frame("turning", &scene, &camera, 0.0);
    }
    // And a quick turn from away to straight at it, every frame on both.
    let eye = Vec3::new(9.0, 1.5, -12.0);
    for k in 0..6 {
        let angle = (5 - k) as f32 * 0.6;
        let dir = Vec3::new(-angle.cos(), 0.0, angle.sin());
        let pixels = pair.frame("snap turn", &scene, &Camera::new(eye).looking_at(eye + dir), 0.0);
        if k == 5 {
            assert!(red(&pixels) > 100, "the ball shows the frame the camera faces it");
        }
    }
}
