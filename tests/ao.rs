//! Ambient occlusion and contact shadows (`scene::ao`): Direct3D 12 against
//! the CPU reference within the worst this test measured, in the lit view and their own `ao` and
//! `contact` views, and against what the card drew before (`saved/mod.rs`: no
//! pixel more than 3 levels off); they change only what they should (occlusion only the
//! sky's light, never the sun; nothing at all when off or at intensity 0);
//! they really darken a corner; and with the sun traced (`sun-shadow-rays`)
//! contact shadows are not drawn. Runs on the graphics card, or skips
//! quietly where Direct3D 12 can't open.

#![cfg(windows)]

#[path = "saved/mod.rs"]
mod saved;

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Ao, Contact, Scene};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

fn on(mut scene: Scene, ao: bool, contact: bool) -> Scene {
    scene.env.ao = Ao { on: ao, ..Ao::default() };
    scene.env.contact = Contact { on: contact, ..Contact::default() };
    scene
}

fn file(name: &str) -> (Scene, Camera) {
    let (file, problems) = lumel::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
    assert!(problems.is_empty(), "{name}: {problems:?}");
    let mut scene = file.build(std::path::Path::new("scenes")).unwrap();
    // Bounce light replaces the sky's light these tests look at, and traces on the card
    // there: it has its own tests (`gpu12_bounce.rs`).
    scene.env.bounce.on = false;
    // The tests turn occlusion on themselves (`on`), from a scene without it.
    (scene.env.ao.on, scene.env.contact.on) = (false, false);
    (scene, file.start_camera())
}

fn cpu(scene: &Scene, camera: &Camera, view: View) -> Vec<u32> {
    let mut r = Renderer::with_settings(W, H, settings(view));
    r.render(scene, camera, TIME);
    r.pixels().to_vec()
}

/// The card's picture and its adapter.
fn d12(scene: &Scene, camera: &Camera, s: RenderSettings) -> Option<(Vec<u32>, String)> {
    let mut gpu = D3d12Renderer::headless(W, H, s, false).ok()?;
    gpu.render(scene, camera, TIME).unwrap();
    Some((gpu.pixels().unwrap(), gpu.adapter().to_string()))
}

/// A file name for a saved picture: letters, digits and dashes.
fn file_name(what: &str) -> String {
    what.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect()
}

/// (name, scene, camera, views): the demo with each on and the views; scene files with both.
fn cases() -> Vec<(String, Scene, Camera, &'static [View])> {
    let demo = World::Demo.build(None);
    let cam = World::Demo.default_camera();
    let mut out = vec![
        ("demo ao".to_string(), on(demo.clone(), true, false), cam, &[View::Lit, View::Ao][..]),
        ("demo contact".to_string(), on(demo.clone(), false, true), cam, &[View::Lit, View::Contact][..]),
        ("demo both".to_string(), on(demo, true, true), cam, &[View::Lit][..]),
    ];
    for name in ["showcase", "materials"] {
        let (scene, camera) = file(name);
        out.push((name.to_string(), on(scene, true, true), camera, &[View::Lit, View::Ao, View::Contact][..]));
    }
    // A slab that casts and one with `shadow off`: the cards skip the second's contact shadow as the CPU
    // does; twins on each other (either drawn last) tie to `shadow off`; and the same with a world big
    // enough that the card culls (its other way to draw which surfaces cast).
    for (slabs, filler) in [(&[true][..], 0), (&[false], 0), (&[true, false], 0), (&[false, true], 0)]
        .into_iter()
        .chain([(&[true][..], 1100), (&[false], 1100), (&[true, false], 1100), (&[false, true], 1100)])
    {
        let (scene, camera) = slab_scene(slabs, filler);
        out.push((format!("slabs {slabs:?} filler {filler}"), scene, camera, &[View::Lit, View::Contact][..]));
    }
    // Occlusion at half size (`ao-resolution 2`): the half-size viewport, and the blur that spreads it back.
    let (scene, camera) = file("showcase");
    let mut half = on(scene, true, true);
    half.env.ao.resolution = 2;
    out.push(("showcase half".to_string(), half, camera, &[View::Lit, View::Ao][..]));
    out
}

/// The cottage as its file has it (half-size occlusion, contact shadows, a `shadow off` path): the
/// cards differ from the CPU on its leaves and cutouts whatever is on (`tests/cutout.rs`), so the
/// check is that the occlusion and contact shadows add next to nothing to that.
#[test]
fn the_cottage_with_half_size_occlusion_adds_little_to_the_cards_difference() {
    // (Its heavy tree is a warning of the file's, which `file` would refuse.)
    let (cottage, _) = lumel::scene_file::read("scenes/cottage.scene").unwrap();
    let (scene, camera) = (cottage.build(std::path::Path::new("scenes")).unwrap(), cottage.start_camera());
    assert_eq!(scene.env.ao.resolution, 2);
    let plain = on(scene.clone(), false, false);
    let s = settings(View::Lit);
    let Some((card, adapter)) = d12(&scene, &camera, s) else { return };
    let (card_plain, _) = d12(&plain, &camera, s).unwrap();
    let (a, b) = (
        compare(&cpu(&scene, &camera, View::Lit), &card, W, 3),
        compare(&cpu(&plain, &camera, View::Lit), &card_plain, W, 3),
    );
    eprintln!("cottage: {} pixels differ from the CPU with them on, {} without", a.different, b.different);
    assert!(a.different <= b.different + W * H / 500, "{} on, {} without", a.different, b.different);
    saved::assert_none(
        &saved::CARD.check(&adapter, "ao-cottage", &card, W).err().into_iter().collect::<Vec<_>>(),
        "ao",
    );
}

/// Against the CPU, the worst measured on the RTX 3060 Ti (2026-12-10) with about 10% over:
/// (pixels more than 3 levels off of the 57,600, mean). The lit view: 129 (showcase at half size),
/// mean 0.258. The `ao` and `contact` views show the raw signal, where the two rasterizers' depths
/// (up to ~100 float steps apart on far, steep walls) tip a sector at a wall's edge: 759 pixels
/// (showcase's `ao` view at half size), mean 0.267. The shaders themselves match the CPU's math on
/// the card's own depth to 3 levels at every pixel (`gpu12::ao`'s test).
const LIT: (usize, f64) = (142, 0.29);
const RAW: (usize, f64) = (835, 0.30);

#[test]
fn direct3d_12_draws_what_the_cpu_draws_and_what_it_drew_before() {
    let mut changed = Vec::new();
    for (name, scene, camera, views) in cases() {
        for &view in views {
            let s = settings(view);
            let Some((b, adapter)) = d12(&scene, &camera, s) else { return };
            let a = cpu(&scene, &camera, view);
            let c = compare(&a, &b, W, 3);
            eprintln!("{name} {view:?}: {} pixels differ from the CPU, mean {:.3}", c.different, c.mean);
            let most = if view == View::Lit { LIT } else { RAW };
            let fits = c.different <= most.0 && c.mean <= most.1;
            assert!(fits, "{name} {view:?}: {} pixels differ from the CPU, mean {}", c.different, c.mean);
            changed.extend(saved::CARD.check(&adapter, &file_name(&format!("ao {name} {view:?}")), &b, W).err());
        }
    }
    saved::assert_none(&changed, "ao");
}

#[test]
fn off_or_at_intensity_zero_changes_no_pixel() {
    let (scene, camera) = file("showcase");
    let plain = cpu(&scene, &camera, View::Lit);
    let mut zero = on(scene.clone(), true, true);
    zero.env.ao.intensity = 0.0;
    zero.env.contact.intensity = 0.0;
    assert_eq!(cpu(&zero, &camera, View::Lit), plain, "CPU");
    let Some((a, _)) = d12(&scene, &camera, settings(View::Lit)) else { return };
    let (b, _) = d12(&zero, &camera, settings(View::Lit)).unwrap();
    assert_eq!(compare(&a, &b, W, 0).different, 0, "Direct3D 12");
}

#[test]
fn occlusion_dims_only_the_sky_light_and_darkens_corners() {
    // Without the sky's light (ambient 0) occlusion has nothing to dim: the sun and lamps stay.
    let (mut scene, camera) = file("showcase");
    scene.env.ambient = lumel::math::Vec3::ZERO;
    scene.env.sky_reflect = lumel::math::Vec3::ZERO;
    let without = cpu(&scene, &camera, View::Lit);
    assert_eq!(cpu(&on(scene.clone(), true, false), &camera, View::Lit), without, "CPU");
    // On the card against the same frame with the prepass (which occlusion turns on): its mask
    // keeps the sun's share in 8 bits, a level or two off the in-shader lookup.
    let mut prepass = scene.clone();
    prepass.env.depth_prepass = true;
    if let Some((a, _)) = d12(&prepass, &camera, settings(View::Lit)) {
        let (b, _) = d12(&on(scene, true, false), &camera, settings(View::Lit)).unwrap();
        assert_eq!(compare(&a, &b, W, 0).different, 0, "Direct3D 12");
    }
    // With it, the picture only gets darker, and visibly somewhere.
    let (scene, camera) = file("showcase");
    let (off, ao) = (cpu(&scene, &camera, View::Lit), cpu(&on(scene, true, false), &camera, View::Lit));
    let level = |p: u32| (p >> 16 & 255) + (p >> 8 & 255) + (p & 255);
    let brighter = off.iter().zip(&ao).filter(|(a, b)| level(**b) > level(**a) + 3).count();
    let darker = off.iter().zip(&ao).filter(|(a, b)| level(**b) + 9 < level(**a)).count();
    assert!(brighter < W * H / 500, "{brighter} pixels got brighter");
    assert!(darker > W * H / 100, "only {darker} pixels got darker");
}

#[test]
fn with_the_sun_traced_contact_shadows_are_not_drawn() {
    let (scene, camera) = file("showcase");
    let mut traced = scene.clone();
    traced.env.sun_shadow_rays = true;
    let Ok(mut gpu) = D3d12Renderer::headless(W, H, settings(View::Lit), false) else { return };
    if !gpu.can_trace_shadows() {
        return;
    }
    gpu.render(&traced, &camera, TIME).unwrap();
    let a = gpu.pixels().unwrap();
    gpu.render(&on(traced, false, true), &camera, TIME).unwrap();
    assert_eq!(compare(&a, &gpu.pixels().unwrap(), W, 0).different, 0);
}

/// A wall with a thin slab a hand's width in front of it and the sun high in front: the slab's
/// shadow on the wall, in the `contact` view (how many pixels lost more than a fifth of the sun).
///
/// `slabs` lists one slab per entry, each with that entry's `casts`, all at the same place (two
/// make an exact tie of depth). `filler` more far-off objects: from 1024 objects the card culls
/// (`gpu::culling::FROM`), and contact shadows then draw which surfaces cast another way.
fn slab_scene(slabs: &[bool], filler: usize) -> (Scene, Camera) {
    let mut scene = World::Demo.build(None);
    scene.objects.clear();
    let cube = scene.add_mesh(lumel::mesh::Mesh::cube(1.0));
    let paint = lumel::scene::Material::matte(lumel::math::Vec3::new(0.8, 0.8, 0.8));
    scene.add(lumel::scene::Object::new(cube, paint.clone()).named("wall").at(0.0, 1.5, -1.1).scaled(6.0, 3.0, 0.2));
    for &casts in slabs {
        let slab =
            lumel::scene::Object::new(cube, paint.clone()).named("slab").at(0.0, 1.5, -0.7).scaled(1.0, 0.6, 0.05);
        scene.add(if casts { slab } else { slab.no_shadow() });
    }
    for i in 0..filler {
        // Behind the camera and out of every view.
        let at = (i % 32) as f32 * 2.0 - 32.0;
        scene.add(
            lumel::scene::Object::new(cube, paint.clone()).at(at, 1.0, 40.0 + (i / 32) as f32).scaled(0.5, 0.5, 0.5),
        );
    }
    scene.env.sun_dir = lumel::math::Vec3::new(0.7, 0.4, 0.6).normalize();
    // Not the full intensity: a fully shaded pixel is black, as the sky is.
    scene.env.contact = Contact { on: true, intensity: 0.6, thickness: 0.5, ..Contact::default() };
    (scene, Camera::new(lumel::math::Vec3::new(0.0, 1.5, 4.0)).looking_at(lumel::math::Vec3::new(0.0, 1.5, -1.0)))
}

#[test]
fn contact_shadows_come_only_from_surfaces_that_cast() {
    let shaded = |slabs: &[bool]| {
        let (scene, camera) = slab_scene(slabs, 0);
        let pixels = cpu(&scene, &camera, View::Contact);
        pixels.iter().filter(|&&p| (1..204).contains(&(p & 255))).count()
    };
    let (with, without) = (shaded(&[true]), shaded(&[false]));
    assert!(with > 200, "a casting slab shades the wall: {with} pixels");
    assert_eq!(without, 0, "a `shadow off` slab shades nothing: {without} pixels");
    // The tie rule, for the CPU and both cards: where a casting surface and a `shadow off` one lie
    // exactly on each other, the `shadow off` one counts (it is the object that asked for no shadow),
    // whichever was drawn last.
    for twins in [[true, false], [false, true]] {
        assert_eq!(shaded(&twins), 0, "a casting and a `shadow off` slab on each other shade nothing: {twins:?}");
    }
}
