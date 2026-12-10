//! Occlusion culling on Direct3D 12 (`src/gpu12/occlusion.rs`) only skips
//! work (`tests/occlusion.rs` runs every scene): the same pixels with it on
//! and off, frame after frame, in the city, its split views and the walled
//! world, and the CPU reference's pixels within what each test measured;
//! and it really leaves out what is hidden, counted (drawn, shown, hidden,
//! on) from the third frame on, frame for frame the counts saved before
//! (`tests/pictures/card/occlusion-*.txt`, as they matched Direct3D 11's).
//! A PC without Direct3D 12 skips.

#![cfg(windows)]

#[path = "saved/mod.rs"]
mod saved;

use lumel::camera::{Camera, Viewport};
use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{Pane, RenderSettings, Renderer};
use lumel::scene::{Material, Object, Scene};
use std::path::Path;

fn open(width: usize, height: usize) -> Option<D3d12Renderer> {
    D3d12Renderer::headless(width, height, RenderSettings::default(), false).ok()
}

/// The world of the scene file at `path` after its first three steps.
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

/// Direct3D 12 with occlusion and without, and the CPU reference, fed the same frames.
struct Trio {
    on: D3d12Renderer,
    off: D3d12Renderer,
    cpu: Renderer,
    frames: usize,
    /// The most pixels (more than 3 levels off) and mean any frame may differ from the CPU by.
    most: (usize, f64),
    /// Every count read, a line each, to hold against the counts saved before.
    counts: String,
}

impl Trio {
    fn new(width: usize, height: usize, most: (usize, f64)) -> Option<Trio> {
        let cpu = Renderer::with_settings(width, height, RenderSettings::default());
        let (on, off) = (open(width, height)?, open(width, height)?);
        Some(Trio { on, off, cpu, frames: 0, most, counts: String::new() })
    }

    /// Draws `scene` through `panes` on all three; panics where a pixel differs.
    fn panes(&mut self, what: &str, scene: &Scene, panes: &[Pane], time: f32) -> Vec<u32> {
        let mut with = scene.clone();
        with.env.occlusion_culling = true;
        let mut without = scene.clone();
        without.env.occlusion_culling = false;
        self.on.render_panes(&with, panes, time).unwrap();
        self.off.render_panes(&without, panes, time).unwrap();
        self.cpu.render_panes(&with, panes, time);
        let (a, b) = (self.on.pixels().unwrap(), self.off.pixels().unwrap());
        let off = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert_eq!(off, 0, "{what}, frame {}: {off} pixels differ with occlusion on", self.frames);
        let d = lumel::compare::compare(&a, self.cpu.pixels(), self.on.width(), 3);
        println!("{what}, frame {}: {} pixels differ from the CPU, mean {:.3}", self.frames, d.different, d.mean);
        let ok = d.different <= self.most.0 && d.mean <= self.most.1;
        assert!(ok, "{what}, frame {}: {d:?} differ from the CPU (at most {:?})", self.frames, self.most);
        self.frames += 1;
        a
    }

    fn frame(&mut self, what: &str, scene: &Scene, camera: &Camera, time: f32) -> Vec<u32> {
        self.panes(what, scene, &[Pane::full(*camera)], time)
    }

    /// Pane `pane`'s counts (occlusion ran there), noted for [`Trio::as_before`].
    fn same_counts(&mut self, pane: usize) -> lumel::gpu::OcclusionCounts {
        let c = self.on.occlusion_counts(pane).unwrap().expect("occlusion ran");
        self.counts += &format!("frame {} pane {pane}: {c:?}\n", self.frames - 1);
        c
    }

    /// Every count read is the one read before, frame for frame (as they matched Direct3D 11's).
    fn as_before(&self, name: &str) {
        let adapter = self.on.adapter().to_string();
        let changed = saved::CARD_EXACT.check_text(&adapter, &format!("occlusion-{name}"), &self.counts).err();
        saved::assert_none(&Vec::from_iter(changed), "gpu12_occlusion");
    }
}

#[test]
fn the_city_draws_the_cpus_pixels_and_leaves_most_out() {
    // The worst frame against the CPU on the RTX 3060 Ti (2026-12-10): 126 pixels (0.014%),
    // a mean of 0.042; the limits are those with about 10% over.
    let Some(mut trio) = Trio::new(1280, 720, (139, 0.047)) else { return };
    let (game, file) = world(Path::new("scenes/city.scene"));
    for k in 0..10 {
        let t = k as f32 * 0.25;
        trio.frame("city", game.scene(), &file.orbit_camera(t), t);
        if k >= 2 {
            trio.same_counts(0);
        }
    }
    let c = trio.on.occlusion_counts(0).unwrap().expect("occlusion ran");
    println!("city on Direct3D 12: {c:?}");
    assert!(c.on && c.hidden > c.shown * 4, "most of what is in view is hidden: {c:?}");
    assert!(c.drawn < (c.shown + c.hidden) / 2, "the scene pass leaves most of it out: {c:?}");
    assert_eq!(trio.off.occlusion_counts(0).unwrap(), None, "nothing runs with it off");
    trio.as_before("city");
}

#[test]
fn split_views_and_the_depth_prepass_draw_the_same_pixels() {
    // Measured as in the city: at worst 37 pixels, a mean of 0.033.
    let Some(mut trio) = Trio::new(640, 360, (41, 0.037)) else { return };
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
        trio.panes("city in two halves", &scene, &panes, t);
    }
    for pane in 0..2 {
        let c = trio.same_counts(pane);
        assert!(c.on && c.hidden > c.shown, "half {pane}: {c:?}");
    }
    trio.as_before("split");
}

#[test]
fn an_object_whose_occluder_moves_away_is_drawn_that_frame() {
    let mut s = Scene::default();
    let cube = s.add_mesh(Mesh::cube(1.0));
    let ball = s.add_mesh(Mesh::uv_sphere(1.0, 16, 32));
    let grey = Material::matte(Vec3::new(0.5, 0.5, 0.5));
    for i in 0..1100 {
        let (x, z) = ((i % 40) as f32 * 2.0 - 40.0, (i / 40) as f32 * 2.0 + 30.0);
        s.add(Object::new(cube, grey.clone()).at(x, 0.5, z).scaled(0.5, 0.5, 0.5));
    }
    let wall = s.add(Object::new(cube, grey).at(0.0, 2.0, -5.0).scaled(12.0, 6.0, 0.5));
    s.add(Object::new(ball, Material::matte(Vec3::new(0.9, 0.1, 0.1))).at(0.0, 1.5, -12.0));
    let red = |pixels: &[u32]| {
        let reddish = |p: u32| ((p >> 16) & 0xFF) > ((p >> 8) & 0xFF) + 40 && ((p >> 16) & 0xFF) > (p & 0xFF) + 40;
        pixels.iter().filter(|&&p| reddish(p)).count()
    };
    let camera = Camera::new(Vec3::new(0.0, 1.5, 0.0)).looking_at(Vec3::new(0.0, 1.5, -10.0));
    // Measured: no pixel more than 3 levels off the CPU's, a mean of 0.096 at worst.
    let Some(mut trio) = Trio::new(320, 180, (3, 0.106)) else { return };
    for _ in 0..4 {
        assert_eq!(red(&trio.frame("behind the wall", &s, &camera, 0.0)), 0, "the ball is behind the wall");
    }
    let c = trio.same_counts(0);
    assert!(c.on && c.hidden == 1 && c.drawn == 1, "the ball is left out: {c:?}");
    s.objects[wall].position.y = -20.0;
    assert!(red(&trio.frame("the wall gone", &s, &camera, 0.0)) > 100, "the ball shows the frame the wall goes");
    trio.as_before("wall");
}
