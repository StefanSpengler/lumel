//! Bounce light on Vulkan: the volume the lit shading reads, against Direct3D 12
//! drawing the same probes (both trace them on the processor, so the numbers
//! are the same bits), and the card's own ray-query tracer against the
//! processor's, as `tests/gpu12_bounce.rs` holds Direct3D 12's. Skips where
//! Vulkan, Direct3D 12 or ray queries are missing.

use super::pictures::{open, settings, H, TIME, W};
use super::pictures_screen::{file, pair, same};
use super::VulkanRenderer;
use crate::camera::Camera;
use crate::compare::compare;
use crate::demo::World;
use crate::gpu12::D3d12Renderer;
use crate::render::View;
use crate::scene::{Bounce, Scene};

/// Numbers before the first probe: the volume's header, 5 float4s.
const HEAD: usize = 20;
const NOON: f32 = 24.0;

/// A scene file with its own bounce light, and its start camera.
fn lit(name: &str) -> (Scene, Camera) {
    let (scene, camera) = file(name);
    assert!(scene.env.bounce.active(), "{name} has bounce light on");
    (scene, camera)
}

/// A renderer whose probes the card traces, or `None` (and a note) where it can't.
fn on_card() -> Option<VulkanRenderer> {
    let mut vk = open(settings(View::Lit))?;
    vk.set_bounce_on_processor(false);
    if !vk.bounce_on_card() {
        let expected = std::env::var_os("LUMEL_EXPECT_GPU").is_some() && vk.can_trace();
        assert!(!expected, "LUMEL_EXPECT_GPU is set and the device traces, but bounce light's probes aren't traced");
        eprintln!("bounce light's probes aren't traced on this device");
        return None;
    }
    Some(vk)
}

#[test]
fn vulkan_draws_bounce_light_as_direct3d_12_does() {
    let _apart = super::tests::apart(true);
    let mut demo = World::Demo.build(None);
    demo.env.bounce = Bounce { on: true, ..Bounce::default() };
    let (showcase, showcase_camera) = lit("showcase");
    let cases = [("demo", demo, World::Demo.default_camera()), ("showcase", showcase, showcase_camera)];
    let mut bad = Vec::new();
    for (name, scene, camera) in cases {
        let Some((mut vk, mut d12)) = pair(settings(View::Lit), (W, H)) else { return };
        vk.render(&scene, &camera, TIME).unwrap();
        d12.render(&scene, &camera, TIME).unwrap();
        let (a, b) = (d12.pixels().unwrap(), vk.pixels().unwrap());
        bad.extend(same(&format!("bounce {name}"), &a, &b, W).err());
        // The same numbers on the card, and the picture really took them.
        let (vn, dn) = (vk.bounce_numbers().unwrap().expect("on"), d12.bounce_numbers().unwrap().expect("on"));
        assert_eq!(vn.0, dn.0, "{name}: the probes' numbers");
        assert_eq!(vn.1, dn.1, "{name}: the distance maps");
        let mut off = scene.clone();
        off.env.bounce.on = false;
        vk.render(&off, &camera, TIME).unwrap();
        let without = compare(&b, &vk.pixels().unwrap(), W, 3);
        assert!(without.different > W * H / 100, "{name}: bounce light changes only {} pixels", without.different);
        assert!(!vk.bounce_held(), "{name}: the volume is let go while bounce light is off");
        assert_eq!(vk.debug_messages(), Vec::<String>::new());
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn without_float32_filtering_the_shaders_blend_the_distance_tiles_by_hand() {
    // R32G32_SFLOAT filtering is optional in Vulkan. The fallback (picked over R16G16_SFLOAT,
    // which would round the mean-squared distances) blends the four texels in the shader; forced
    // here on a card that could filter, it must draw what Direct3D 12 and Vulkan's own sampler draw.
    let _apart = super::tests::apart(true);
    let s = settings(View::Lit);
    let Ok(mut manual) = VulkanRenderer::headless_with(W, H, s, true) else { return };
    manual.set_bounce_on_processor(true);
    let Some(mut sampled) = open(s) else { return };
    let Ok(mut d12) = D3d12Renderer::headless(W, H, s, false) else { return };
    d12.set_bounce_on_processor(true);
    let (scene, camera) = lit("showcase");
    for r in [&mut manual, &mut sampled] {
        r.render(&scene, &camera, TIME).unwrap();
    }
    d12.render(&scene, &camera, TIME).unwrap();
    let (m, v, d) = (manual.pixels().unwrap(), sampled.pixels().unwrap(), d12.pixels().unwrap());
    same("manual distance filter vs Direct3D 12", &d, &m, W).unwrap();
    same("manual distance filter vs Vulkan's sampler", &v, &m, W).unwrap();
    // The path is really taken: the card's own picture without bounce differs from it.
    let mut off = scene.clone();
    off.env.bounce.on = false;
    manual.render(&off, &camera, TIME).unwrap();
    let flat = compare(&m, &manual.pixels().unwrap(), W, 3);
    assert!(flat.different > W * H / 100, "bounce light changes only {} pixels", flat.different);
    assert_eq!(manual.debug_messages(), Vec::<String>::new());
    // And the card in hand is reported either way.
    eprintln!("this device filters 32-bit float images: {}", sampled.filters_float32_images());
}

#[test]
fn a_new_volume_reads_as_no_light_until_its_tiles_are_made() {
    // The atlases are cleared when made (a new image's contents are undefined): before the first
    // tiles exist every texel is zero (its fourth number, whether the probe counts, is 0), and
    // after them some are not.
    let _apart = super::tests::apart(false);
    let Some(mut vk) = open(settings(View::Lit)) else { return };
    let (scene, _) = lit("showcase");
    vk.begin_frame().unwrap();
    vk.sync_bounce(&scene, TIME, false).unwrap();
    let (.., light, depth) = vk.bounce_resources().expect("a volume was made");
    let texels = |vk: &mut VulkanRenderer| {
        let a = vk.read_image(light, 8).unwrap();
        let b = vk.read_image(depth, 8).unwrap();
        a.iter().chain(&b).filter(|v| **v != 0).count()
    };
    assert_eq!(texels(&mut vk), 0, "before any tile exists");
    vk.begin_frame().unwrap();
    vk.bounce_tiles_due().unwrap();
    assert!(texels(&mut vk) > 0, "after the tiles are made");
}

#[test]
fn the_card_traces_the_probes_the_processor_traces() {
    let _apart = super::tests::apart(false);
    let Some(mut card) = on_card() else { return };
    let mut cpu = open(settings(View::Lit)).expect("a device that traces also opens without");
    let (scene, camera) = lit("showcase");
    card.render(&scene, &camera, NOON).unwrap();
    cpu.render(&scene, &camera, NOON).unwrap();
    assert!(card.bounce_traced_on_card() > 0 && cpu.bounce_traced_on_card() == 0);
    let (a, a_depth) = card.bounce_numbers().unwrap().expect("bounce light is on");
    let (b, b_depth) = cpu.bounce_numbers().unwrap().expect("bounce light is on");
    assert_eq!((a.len(), a_depth.len()), (b.len(), b_depth.len()));
    assert_eq!(a[..HEAD], b[..HEAD], "the same header");
    // Per probe: 27 harmonic numbers and whether it counts; rays that graze an edge can meet a
    // different triangle in f32.
    let probes = (a.len() - HEAD) / 28;
    let (mut valid_differ, mut far, mut worst) = (0, 0, 0.0f32);
    for p in 0..probes {
        let at = HEAD + p * 28;
        let (x, y) = (&a[at..at + 28], &b[at..at + 28]);
        if x[27] != y[27] {
            valid_differ += 1;
            continue;
        }
        let scale = y[..3].iter().fold(0.0f32, |m, v| m.max(v.abs())).max(0.02);
        let off = x[..27].iter().zip(&y[..27]).fold(0.0f32, |m, (u, v)| m.max((u - v).abs())) / scale;
        worst = worst.max(off);
        far += (off > 0.05) as usize;
    }
    let depth_far = a_depth.iter().zip(&b_depth).filter(|(u, v)| (*u - *v).abs() > 0.02 * v.abs().max(0.1)).count();
    eprintln!(
        "{probes} probes: {valid_differ} differ in counting, {far} by over 5% (worst {:.3}%), {depth_far} of {} distance numbers by over 2%",
        worst * 100.0,
        a_depth.len()
    );
    assert!(valid_differ * 100 <= probes, "{valid_differ} of {probes} probes differ in whether they count");
    assert!(far * 100 <= probes, "{far} of {probes} probes differ by over 5%");
    assert!(depth_far * 100 <= a_depth.len(), "{depth_far} distance numbers differ by over 2%");
    assert_eq!(card.debug_messages(), Vec::<String>::new());
}

#[test]
fn the_card_traced_picture_is_the_processor_traced_one() {
    let _apart = super::tests::apart(false);
    let Some(mut card) = on_card() else { return };
    let mut cpu = open(settings(View::Lit)).expect("a device that traces also opens without");
    let (scene, camera) = lit("showcase");
    card.render(&scene, &camera, NOON).unwrap();
    cpu.render(&scene, &camera, NOON).unwrap();
    let d = compare(&cpu.pixels().unwrap(), &card.pixels().unwrap(), W, 3);
    let share = d.different as f64 / (W * H) as f64;
    eprintln!("{} of {} pixels differ by over 3 levels, max {}, mean {:.3}", d.different, W * H, d.max, d.mean);
    // The probes' numbers differ in the last bits (rays grazing an edge): a pixel where a
    // probe's weight sits on a threshold can move, nothing more.
    assert!(share <= 0.001 && d.mean <= 0.05, "{} pixels differ, mean {}", d.different, d.mean);
}

#[test]
fn the_card_traced_picture_is_direct3d_12s_card_traced_one() {
    let _apart = super::tests::apart(true);
    let Some(mut vk) = on_card() else { return };
    let Ok(mut d12) = D3d12Renderer::headless(W, H, settings(View::Lit), false) else { return };
    d12.set_bounce_on_processor(false);
    if !d12.bounce_on_card() {
        return;
    }
    let (scene, camera) = lit("showcase");
    vk.render(&scene, &camera, NOON).unwrap();
    d12.render(&scene, &camera, NOON).unwrap();
    let d = compare(&d12.pixels().unwrap(), &vk.pixels().unwrap(), W, 3);
    let share = d.different as f64 / (W * H) as f64;
    eprintln!("both on the card: {} pixels differ by over 3 levels, max {}, mean {:.3}", d.different, d.max, d.mean);
    assert!(share <= 0.001 && d.mean <= 0.05, "{} pixels differ, mean {}", d.different, d.mean);
}

#[test]
fn the_card_follows_the_plan_slice_by_slice() {
    let _apart = super::tests::apart(false);
    let Some(mut card) = on_card() else { return };
    let (scene, camera) = lit("showcase");
    let b = scene.env.bounce;
    card.render(&scene, &camera, NOON).unwrap();
    let first = card.bounce_traced_on_card();
    assert_eq!(first % b.bounces as usize, 0, "every probe, once per bounce");
    // After it a frame traces one slice (the plan's, the same as on Direct3D 12): 64 probes.
    card.render(&scene, &camera, NOON).unwrap();
    assert_eq!(card.bounce_traced_on_card() - first, 64);
}

#[test]
fn clips_keep_the_card_at_its_steady_update() {
    // anim.scene: a walking figure and a turning one, both playing clips (their meshes posed every
    // step, so their normals are sent again in place), in an auto-sized volume whose box they move.
    let _apart = super::tests::apart(false);
    let Some(mut card) = on_card() else { return };
    let (file, problems) = crate::scene_file::read("scenes/anim.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let mut game = crate::game::Game::from_scene_file(&file, std::path::Path::new("scenes")).unwrap();
    game.scene_mut().env.bounce = Bounce { on: true, ..Bounce::default() };
    let camera = file.start_camera();
    let mut player = crate::control::Player::new(camera, 0.0, false);
    let mut before = 0;
    for step in 0..=30 {
        if step > 0 {
            game.step(&mut player);
        }
        card.render(game.scene(), &camera, step as f32 / 60.0).unwrap();
        let now = card.bounce_traced_on_card();
        if step > 0 {
            assert_eq!(now - before, 64, "step {step}");
        }
        before = now;
    }
    assert_eq!(card.debug_messages(), Vec::<String>::new());
}

#[test]
fn the_volume_is_held_only_while_bounce_light_is_on() {
    let _apart = super::tests::apart(false);
    let Some(mut vk) = open(settings(View::Lit)) else { return };
    let (on, camera) = lit("showcase");
    let mut off = on.clone();
    off.env.bounce.on = false;
    for (scene, held) in [(&on, true), (&off, false), (&on, true), (&off, false)] {
        vk.render(scene, &camera, TIME).unwrap();
        assert_eq!(vk.bounce_held(), held);
    }
    assert_eq!(vk.debug_messages(), Vec::<String>::new());
}
