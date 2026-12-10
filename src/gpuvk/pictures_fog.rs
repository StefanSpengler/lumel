//! Fog on Vulkan against Direct3D 12 (`tests/fog.rs`'s worlds and the scenes
//! that use it): the light volume of a thick uneven fog with a shadowed spot
//! and a lamp, the fog scenes, the cottage's light shafts, the walls a lit fog
//! hides behind one colour, and the same with the sun's shadow traced (the
//! fog then draws only a small map of its own). Within `pictures.rs`'s limits.

use super::pictures::{settings, H, TIME, W};
use super::pictures_screen::{pair, same};
use crate::camera::Camera;
use crate::math::Vec3;
use crate::render::{RenderSettings, View};
use crate::scene::{Light, Scene};

/// A scene from text, as `tests/fog.rs` builds them.
fn parsed(text: &str) -> Scene {
    let (file, problems) = crate::scene_file::parse(&format!("lumel scene 1\n{text}"));
    assert!(problems.is_empty(), "{problems:?}");
    file.build(std::path::Path::new(".")).unwrap()
}

fn ground(fog: &str) -> Scene {
    parsed(&format!("{fog}\nobject ground\n  shape box\n  at 0 -0.5 0\n  size 400 1 400\n  color 0.2 0.6 0.2\n"))
}

/// The demo in a thick, uneven, lit ground fog, with a shadowed spot and a point light.
pub(super) fn foggy_demo() -> Scene {
    let mut scene = crate::demo::World::Demo.build(None);
    scene.env.fog_density = 0.06;
    scene.env.fog.light = 2.0;
    scene.env.fog.falloff = 0.2;
    scene.env.fog.noise = 0.5;
    scene.env.fog.noise_size = 3.0;
    scene.env.fog.distance = 30.0;
    let spot = Light::spot(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, -0.2));
    scene.lights.push(Light { brightness: 40.0, range: 12.0, cone: [20.0, 30.0], shadows: true, ..spot });
    scene.lights.push(Light {
        brightness: 8.0,
        range: 6.0,
        volumetric: 3.0,
        ..Light::point(Vec3::new(-3.0, 1.5, 1.0))
    });
    scene
}

fn scene_file(name: &str) -> (Scene, Camera) {
    // Not `file`: the cottage's tree is a heavy model, a warning, not an error.
    let (file, problems) = crate::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
    assert!(!problems.iter().any(|p| p.error), "{name}: {problems:?}");
    (file.build(std::path::Path::new("scenes")).unwrap(), file.start_camera())
}

/// Which pixels differ in some channel by more than `over` levels.
fn gap(a: &[u32], b: &[u32], over: i32) -> Vec<bool> {
    let far = |x: u32, y: u32, shift: u32| (((x >> shift) & 255) as i32 - ((y >> shift) & 255) as i32).abs() > over;
    a.iter().zip(b).map(|(&x, &y)| far(x, y, 0) || far(x, y, 8) || far(x, y, 16)).collect()
}

/// `mask` grown by `radius` pixels in every direction.
fn dilate(mask: &[bool], width: usize, radius: usize) -> Vec<bool> {
    let height = mask.len() / width;
    let mut out = vec![false; mask.len()];
    for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
        let (x, y) = (i % width, i / width);
        for yy in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
            for xx in x.saturating_sub(radius)..=(x + radius).min(width - 1) {
                out[yy * width + xx] = true;
            }
        }
    }
    out
}

fn eye(y: f32, z: f32, look: Vec3) -> Camera {
    Camera::new(Vec3::new(0.0, y, z)).looking_at(look)
}

#[test]
fn vulkan_draws_the_fog_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let post = "object post\n  shape box\n  at 0 2 -10\n  size 0.5 4 0.5\n";
    let walls = parsed(
        "sun off\nfog-density 0.4\nfog-light 1\nfog-distance 64\n\
         object near\n  shape box\n  at -20 1.6 -30\n  size 40 20 0.2\n  color 0.5 0.5 0.5\n\
         object far\n  shape box\n  at 60 1.6 -100\n  size 120 20 0.2\n  color 0.5 0.5 0.5\n",
    );
    let patchy = parsed(
        "fog-density 0.1\nfog-noise 0.9\nfog-noise-size 4\n\
         object ground\n  shape box\n  at 0 -0.5 0\n  size 200 1 200\n  color 0.3 0.5 0.2\n\
         object wall\n  shape box\n  at 0 4 -15\n  size 80 10 0.2\n  color 0.6 0.6 0.6\n",
    );
    let (fog, fog_camera) = scene_file("fog");
    let (cottage, cottage_camera) = scene_file("cottage");
    let lit_ground = ground(&format!("fog-quality high\nfog-distance 40\nfog-density 0.05\nfog-light 1\n{post}"));
    let cases = [
        ("foggy demo", foggy_demo(), crate::demo::World::Demo.default_camera()),
        ("fog scene", fog, fog_camera),
        ("cottage", cottage, cottage_camera),
        ("lit walls", walls, eye(1.6, 0.0, Vec3::new(0.0, 1.6, -1.0))),
        ("patchy", patchy, eye(1.6, 0.0, Vec3::new(0.0, 1.6, -1.0))),
        ("height fog from above", ground("fog-density 0.05\nfog-falloff 0.35"), eye(260.0, 40.0, Vec3::ZERO)),
        ("lit ground, high quality", lit_ground, eye(1.6, 0.0, Vec3::new(0.0, 1.0, -10.0))),
    ];
    let mut bad = Vec::new();
    for (name, scene, camera) in cases {
        let Some((mut vk, mut d12)) = pair(settings(View::Lit), (W, H)) else { return };
        vk.render(&scene, &camera, TIME).unwrap();
        d12.render(&scene, &camera, TIME).unwrap();
        let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
        if name == "cottage" {
            // Its 385,000-triangle tree leaves silhouette pixels apart on the two APIs with no fog
            // at all (146 here): the fog must add no more than that.
            let mut clear = scene.clone();
            clear.env.fog_density = 0.0;
            clear.env.fog.light = 0.0;
            vk.render(&clear, &camera, TIME).unwrap();
            d12.render(&clear, &camera, TIME).unwrap();
            // Where, not how many: every pixel the fog leaves apart by over 3 levels lies within
            // 2 pixels of one that differs at all without it.
            let base = dilate(&gap(&d12.pixels().unwrap(), &vk.pixels().unwrap(), 0), W, 2);
            let with = gap(&a, &b, 3);
            let outside = with.iter().zip(&base).filter(|(w, b)| **w && !**b).count();
            eprintln!(
                "fog cottage: {} pixels differ, {outside} outside the fog-off differences",
                with.iter().filter(|w| **w).count()
            );
            if outside > 0 {
                bad.push(format!("fog cottage: {outside} differing pixels where the picture without fog agrees"));
            }
            continue;
        }
        bad.extend(same(&format!("fog {name}"), &a, &b, W).err());
        assert_eq!(vk.debug_messages(), Vec::<String>::new());
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn the_cottage_check_sees_where_pictures_differ_not_only_how_many() {
    // Two pictures of 8 x 8 that differ on 2 pixels: the same count in another place is outside
    // the first one's (dilated) differences.
    let (a, mut b, mut c) = (vec![0u32; 64], vec![0u32; 64], vec![0u32; 64]);
    (b[9], b[10]) = (50, 50);
    (c[9], c[54]) = (50, 50);
    let base = dilate(&gap(&a, &b, 0), 8, 1);
    let outside = |m: Vec<bool>| m.iter().zip(&base).filter(|(w, b)| **w && !**b).count();
    assert_eq!(outside(gap(&a, &b, 3)), 0, "the same places");
    assert_eq!(outside(gap(&a, &c, 3)), 1, "the same size, a patch elsewhere");
    assert_eq!(gap(&a, &b, 60).iter().filter(|g| **g).count(), 0, "under the threshold");
}

#[test]
fn the_fog_changes_vulkans_picture() {
    let _apart = super::tests::apart(false);
    let Some(mut vk) = super::pictures::open(settings(View::Lit)) else { return };
    let (clear, camera) = (crate::demo::World::Demo.build(None), crate::demo::World::Demo.default_camera());
    vk.render(&clear, &camera, TIME).unwrap();
    let before = vk.pixels().unwrap();
    vk.render(&foggy_demo(), &camera, TIME).unwrap();
    let d = crate::compare::compare(&before, &vk.pixels().unwrap(), W, 3);
    assert!(d.different > W * H / 4, "only {} pixels differ", d.different);
}

#[test]
fn vulkan_holds_the_volume_only_while_drawn_and_only_as_big_as_the_picture_needs() {
    let _apart = super::tests::apart(true);
    let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let Some((mut vk, mut d12)) = pair(s, (640, 360)) else { return };
    let world = |fog: &str| ground(&format!("fog-quality high\nfog-distance 40\n{fog}"));
    let (lit, unlit, empty) =
        (world("fog-density 0.05\nfog-light 1"), world("fog-density 0.05"), world("fog-density 0\nfog-light 1"));
    let camera = eye(1.6, 0.0, Vec3::new(0.0, 1.0, -10.0));
    let texels = |w: usize, h: usize| w.div_ceil(8) * h.div_ceil(8) * 97;
    let mut draw = |scene: &Scene, (w, h): (usize, usize)| {
        vk.resize(w, h).unwrap();
        d12.resize(w, h).unwrap();
        vk.render(scene, &camera, TIME).unwrap();
        d12.render(scene, &camera, TIME).unwrap();
        (vk.fog_held(), d12.fog_held())
    };
    for (scene, size, n, what) in [
        (&lit, (640, 360), texels(640, 360), "lit fog: the picture's grid"),
        (&lit, (160, 90), texels(160, 90), "a much smaller picture gives memory back"),
        (&unlit, (160, 90), 0, "fog-light off: nothing held"),
        (&lit, (160, 90), texels(160, 90), "and on again"),
        (&empty, (160, 90), 0, "fog-light on a fog of density 0: nothing built or held"),
    ] {
        assert_eq!(draw(scene, size), (n, n), "{what}");
    }
}

#[test]
fn with_the_sun_traced_the_fog_draws_a_small_map_of_its_own_and_glass_never_remakes_it() {
    let _apart = super::tests::apart(true);
    let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let Some((mut vk, mut d12)) = pair(s, (320, 180)) else { return };
    if vk.set_ray_traced_shadows(true).is_err() || d12.set_ray_traced_shadows(true).is_err() {
        return;
    }
    let fogged = ground(
        "fog-density 0.05\nfog-light 1\nshadow-resolution 4096\n\
         object post\n  shape box\n  at 0 2 -10\n  size 0.5 4 0.5\n",
    );
    let camera = eye(1.6, 0.0, Vec3::new(0.0, 1.0, -10.0));
    vk.render(&fogged, &camera, TIME).unwrap();
    d12.render(&fogged, &camera, TIME).unwrap();
    assert_eq!(vk.sun_map_size(), Some(1024), "the fog alone needs one zone of 1024");
    same("traced fog", &d12.pixels().unwrap(), &vk.pixels().unwrap(), 320).unwrap();
    let world = |opacity: f32| {
        ground(&format!(
            "fog-density 0.05\nfog-light 1\n\
             object glass\n  shape box\n  at 0 1.5 -8\n  size 2 2 0.1\n  opacity {opacity}\n"
        ))
    };
    let (shown, gone) = (world(0.4), world(0.0));
    let camera = eye(1.6, 0.0, Vec3::new(0.0, 1.5, -8.0));
    vk.render(&shown, &camera, TIME).unwrap();
    let made = vk.sun_maps_made();
    for k in 0..8 {
        vk.render(if k % 2 == 0 { &gone } else { &shown }, &camera, TIME).unwrap();
    }
    assert_eq!(vk.sun_maps_made(), made, "glass coming and going: the maps stay");
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}
