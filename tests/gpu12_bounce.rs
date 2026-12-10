//! Bounce light's probes traced on the card (Direct3D 12, DXR 1.1 ray
//! queries) against the processor's tracer: the same plan, the same rays,
//! the same numbers to within float rounding. Skips quietly without DXR 1.1
//! or without the dxc-built shader.

#![cfg(windows)]

use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 24.0;
/// Numbers before the first probe: the volume's header, 5 float4s.
const HEAD: usize = 20;

fn open(processor: bool) -> Option<D3d12Renderer> {
    let settings = RenderSettings { shadows: true, antialias: true, threads: 8, view: View::Lit, boxes: false };
    let mut gpu = D3d12Renderer::headless(W, H, settings, false).ok()?;
    gpu.set_bounce_on_processor(processor);
    if !processor && !gpu.bounce_on_card() {
        let expected = std::env::var_os("LUMEL_EXPECT_GPU").is_some() && gpu.can_trace_shadows();
        assert!(!expected, "LUMEL_EXPECT_GPU is set and the card traces, but bounce light's probes don't");
        eprintln!("bounce light's probes aren't traced on this card");
        return None;
    }
    Some(gpu)
}

fn showcase() -> (lumel::game::Game, lumel::camera::Camera) {
    let (file, problems) = lumel::scene_file::read("scenes/showcase.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let game = lumel::game::Game::from_scene_file(&file, std::path::Path::new("scenes")).unwrap();
    (game, file.start_camera())
}

#[test]
fn the_card_traces_the_probes_the_processor_traces() {
    let Some(mut card) = open(false) else { return };
    let mut cpu = open(true).expect("a card that traces also opens without");
    let (game, camera) = showcase();
    let scene = game.scene();
    assert!(scene.env.bounce.active(), "the showcase has bounce light on");
    card.render(scene, &camera, TIME).unwrap();
    cpu.render(scene, &camera, TIME).unwrap();
    assert!(card.bounce_traced_on_card() > 0 && cpu.bounce_traced_on_card() == 0);
    let (a, a_depth) = card.bounce_numbers().unwrap().expect("bounce light is on");
    let (b, b_depth) = cpu.bounce_numbers().unwrap().expect("bounce light is on");
    assert_eq!((a.len(), a_depth.len()), (b.len(), b_depth.len()));
    assert_eq!(a[..HEAD], b[..HEAD], "the same header");
    // Per probe: 27 harmonic numbers and whether it counts; the first (the light from all round)
    // carries most of it. Rays that graze an edge can meet a different triangle in f32.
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
}

#[test]
fn clips_and_spinners_keep_every_renderer_at_its_steady_update() {
    // anim.scene: a walking figure and a turning one, both playing clips (their meshes posed every
    // step), in an auto-sized volume whose box they move. No frame after the first traces the
    // whole volume again: the card 64 probes a frame, the processor 16 (2,048 rays at 128).
    let (file, problems) = lumel::scene_file::read("scenes/anim.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let mut game = lumel::game::Game::from_scene_file(&file, std::path::Path::new("scenes")).unwrap();
    game.scene_mut().env.bounce = lumel::scene::Bounce { on: true, ..lumel::scene::Bounce::default() };
    let camera = file.start_camera();
    let mut player = lumel::control::Player::new(camera, 0.0, false);
    let settings = RenderSettings { shadows: true, antialias: true, threads: 8, view: View::Lit, boxes: false };
    let mut card = open(false);
    // Direct3D 12 with its probes traced on the processor, as where the card can't trace them.
    let mut processor = D3d12Renderer::headless(W, H, settings, false).unwrap();
    processor.set_bounce_on_processor(true);
    let mut cpu = lumel::render::Renderer::with_settings(W, H, settings);
    let traced = |card: &Option<D3d12Renderer>, processor: &D3d12Renderer, cpu: &lumel::render::Renderer| {
        [
            card.as_ref().map_or(0, |c| c.bounce_traced_on_card()),
            processor.bounce_traced_on_processor(),
            cpu.bounce_traced(),
        ]
    };
    let mut before = [0; 3];
    for step in 0..=60 {
        if step > 0 {
            game.step(&mut player);
        }
        let (scene, time) = (game.scene(), step as f32 / 60.0);
        if let Some(c) = card.as_mut() {
            c.render(scene, &camera, time).unwrap();
        }
        processor.render(scene, &camera, time).unwrap();
        cpu.render(scene, &camera, time);
        let now = traced(&card, &processor, &cpu);
        if step > 0 {
            let card_step = if card.is_some() { 64 } else { 0 };
            assert_eq!(
                [now[0] - before[0], now[1] - before[1], now[2] - before[2]],
                [card_step, 16, 16],
                "step {step}"
            );
        }
        before = now;
    }
}

/// The probes' numbers of `a` against `b`: (probes that differ in counting, by over 5%, of how many).
fn probe_gap(a: &[f32], b: &[f32]) -> (usize, usize, usize) {
    let probes = (a.len() - HEAD) / 28;
    let (mut valid_differ, mut far) = (0, 0);
    for p in 0..probes {
        let at = HEAD + p * 28;
        let (x, y) = (&a[at..at + 28], &b[at..at + 28]);
        if x[27] != y[27] {
            valid_differ += 1;
            continue;
        }
        let scale = y[..3].iter().fold(0.0f32, |m, v| m.max(v.abs())).max(0.02);
        far += (x[..27].iter().zip(&y[..27]).fold(0.0f32, |m, (u, v)| m.max((u - v).abs())) / scale > 0.05) as usize;
    }
    (valid_differ, far, probes)
}

#[test]
fn after_the_light_jumps_the_card_and_the_processor_agree_again() {
    // The card updates 64 probes a frame (512 after a jump), the processor 16: right after the
    // sun jumps from morning to evening they differ, and once the processor has been round
    // the volume three times (light bouncing again reads the round before) they agree.
    let Some(mut card) = open(false) else { return };
    let mut cpu = open(true).expect("a card that traces also opens without");
    let (game, camera) = showcase();
    let scene = game.scene();
    card.render(scene, &camera, TIME).unwrap();
    cpu.render(scene, &camera, TIME).unwrap();
    // The sun set low in the west at once, its light warmer and dimmer.
    let mut later = scene.clone();
    later.env.sun_dir = lumel::math::Vec3::new(-0.9, 0.15, 0.3).normalize();
    later.env.sun_color = lumel::math::Vec3::new(1.0, 0.6, 0.35);
    let scene = &later;
    let evening = TIME;
    card.render(scene, &camera, evening).unwrap();
    cpu.render(scene, &camera, evening).unwrap();
    let (a, _) = card.bounce_numbers().unwrap().unwrap();
    let (b, _) = cpu.bounce_numbers().unwrap().unwrap();
    let (_, far_after_one, probes) = probe_gap(&a, &b);
    // render::bounce::PROCESSOR_RAYS (2,048) a frame at the showcase's rays.
    let rounds = 3 * probes.div_ceil(lumel::render::PROCESSOR_RAYS / scene.env.bounce.rays as usize);
    for _ in 1..rounds {
        card.render(scene, &camera, evening).unwrap();
        cpu.render(scene, &camera, evening).unwrap();
    }
    let (a, _) = card.bounce_numbers().unwrap().unwrap();
    let (b, _) = cpu.bounce_numbers().unwrap().unwrap();
    let (valid_differ, far, _) = probe_gap(&a, &b);
    eprintln!(
        "{probes} probes: {far_after_one} differ by over 5% one frame after the jump, {far} after {rounds} frames"
    );
    assert!(far_after_one * 10 > probes, "the jump shows: {far_after_one} probes differ right after it");
    assert!(
        valid_differ * 100 <= probes && far * 100 <= probes,
        "{valid_differ}, {far} of {probes} after {rounds} frames"
    );
}

#[test]
fn the_card_traced_picture_is_the_processor_traced_one() {
    let Some(mut card) = open(false) else { return };
    let mut cpu = open(true).expect("a card that traces also opens without");
    let (game, camera) = showcase();
    card.render(game.scene(), &camera, TIME).unwrap();
    cpu.render(game.scene(), &camera, TIME).unwrap();
    let d = lumel::compare::compare(&cpu.pixels().unwrap(), &card.pixels().unwrap(), W, 3);
    let share = d.different as f64 / (W * H) as f64;
    eprintln!("{} of {} pixels differ by over 3 levels, max {}, mean {:.3}", d.different, W * H, d.max, d.mean);
    // The probes' numbers differ in the last bits (rays grazing an edge): a pixel where a
    // probe's weight sits on a threshold can move, nothing more.
    assert!(share <= 0.001 && d.mean <= 0.05, "{} pixels differ, mean {}", d.different, d.mean);
}

#[test]
fn the_card_follows_the_plan_slice_by_slice() {
    let Some(mut card) = open(false) else { return };
    let (game, camera) = showcase();
    let b = game.scene().env.bounce;
    card.render(game.scene(), &camera, TIME).unwrap();
    let first = card.bounce_traced_on_card();
    assert_eq!(first % b.bounces as usize, 0, "every probe, once per bounce");
    for frame in 1..=3 {
        card.render(game.scene(), &camera, TIME).unwrap();
        assert_eq!(card.bounce_traced_on_card(), first + frame * b.update as usize);
    }
    // Off: nothing more, and the views go.
    let mut off = game.scene().clone();
    off.env.bounce.on = false;
    card.render(&off, &camera, TIME).unwrap();
    assert_eq!(card.bounce_traced_on_card(), first + 3 * b.update as usize);
    assert!(card.bounce_numbers().unwrap().is_none());
}
