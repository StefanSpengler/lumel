//! Particles on the CPU: the order among see-through objects (ranks and
//! pixels), soft edges against geometry, and particles the view can't use
//! (behind the camera, huge, zero-sized, hidden) left out or kept in bounds.

use super::*;
use crate::mesh::Mesh;
use crate::particles::{Emitter, Particle};
use crate::render::{RenderSettings, Renderer};
use crate::scene::{Material, Object};

const W: usize = 96;
const H: usize = 64;

/// One white particle `size` across at `at`, adding (`blend` 1) or covering (0) light.
fn swarm(at: Vec3, size: f32, blend: f32) -> Swarm {
    let emitter = Emitter { size: [size; 4], opacity: [1.0; 4], blend, soft: 0.0, ..Emitter::default() };
    let mut s = Swarm::new("dot", emitter);
    s.particles.push(Particle { at, age: 0.0, velocity: Vec3::ZERO, life: 10.0 });
    s
}

fn glass(scene: &mut Scene, z: f32) {
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let mut pane = Object::new(cube, Material::matte(Vec3::new(1.0, 0.0, 0.0))).at(0.0, 0.0, z).scaled(4.0, 4.0, 0.1);
    pane.opacity = 0.8;
    scene.add(pane);
}

fn middle_light(scene: &Scene) -> [f32; 3] {
    let mut r = Renderer::with_settings(W, H, RenderSettings { antialias: false, ..RenderSettings::default() });
    r.render(scene, &Camera::new(Vec3::ZERO), 0.0);
    crate::render::half::unpack(r.light()[H / 2 * W + W / 2])
}

#[test]
fn a_swarm_behind_a_pane_draws_before_it_and_one_in_front_after() {
    let mut scene = Scene::default();
    scene.env.fog_density = 0.0;
    glass(&mut scene, -5.0);
    scene.particles = vec![swarm(Vec3::new(0.0, 0.0, -8.0), 1.0, 1.0), swarm(Vec3::new(0.0, 0.0, -2.0), 1.0, 1.0)];
    let camera = Camera::new(Vec3::ZERO);
    let mut p = Prepared::default();
    p.prepare(&scene, &camera, (W, H), 0.0, 0, &SkyLight::NONE);
    let mut see = Vec::new();
    crate::render::translucent::order(&scene, &camera, 0.0, 0, &mut see);
    p.rank(&see);
    let ranks: Vec<(usize, usize)> = p.groups.iter().map(|g| (g.swarm, g.rank)).collect();
    assert_eq!(ranks, [(0, 0), (1, 1)], "behind: before the pane; in front: after it");
    // The pane takes 80% of what is behind it, so the far dot shows much dimmer.
    let only = |i: usize| {
        let mut one = scene.clone();
        one.particles = vec![scene.particles[i].clone()];
        middle_light(&one)
    };
    let (far, near) = (only(0), only(1));
    assert!(far[1] < near[1] * 0.5, "far {far:?} near {near:?}");
    // A higher order on the pane puts it after both, whatever the distances.
    scene.objects[0].order = 1.0;
    crate::render::translucent::order(&scene, &camera, 0.0, 0, &mut see);
    p.rank(&see);
    assert!(p.groups.iter().all(|g| g.rank == 0));
}

#[test]
fn a_soft_particle_fades_where_it_meets_a_wall_and_a_hard_one_cuts() {
    let mut scene = Scene::default();
    scene.env.fog_density = 0.0;
    let cube = scene.add_mesh(Mesh::cube(1.0));
    scene.add(Object::new(cube, Material::matte(Vec3::splat(0.1))).at(0.0, 0.0, -6.0).scaled(10.0, 10.0, 1.0));
    let wall = middle_light(&scene);
    // 0.2 m in front of the wall's face (at z -5.5).
    let mut dot = swarm(Vec3::new(0.0, 0.0, -5.3), 1.0, 1.0);
    scene.particles = vec![dot.clone()];
    let hard = middle_light(&scene)[0] - wall[0];
    dot.emitter.soft = 1.0;
    scene.particles = vec![dot];
    let soft = middle_light(&scene)[0] - wall[0];
    assert!(hard > 0.5, "a hard cut shows it whole: {hard}");
    assert!(soft > 0.05 && soft < hard * 0.4, "0.2 of 1 m soft: about a fifth: {soft} of {hard}");
}

#[test]
fn a_fogged_particle_under_the_physical_sky_is_the_same_color_for_both_renderers() {
    let mut scene = Scene::default();
    scene.env.fog_density = 0.05;
    scene.env.atmosphere.physical = true;
    scene.env.sun_dir = Vec3::new(0.0, 0.1, -1.0).normalize();
    scene.particles = vec![swarm(Vec3::new(0.0, 0.0, -20.0), 1.0, 0.0)];
    let camera = Camera::new(Vec3::ZERO);
    // The card's sky light has no drawn view; the CPU renderer's has.
    let mut card = SkyLight::NONE;
    card.update(&scene.env);
    let mut cpu = SkyLight::NONE;
    cpu.update_drawn(&scene.env, 2);
    assert!(card.physical.as_ref().unwrap().view.is_none() && cpu.physical.as_ref().unwrap().view.is_some());
    let color = |light: &SkyLight| {
        let mut p = Prepared::default();
        p.prepare(&scene, &camera, (W, H), 0.0, 0, light);
        p.sprites[0].color
    };
    assert_eq!(color(&card), color(&cpu));
}

#[test]
fn a_big_swarm_made_on_all_cores_and_radix_sorted_is_the_one_made_in_turn() {
    // 20,000 particles: chunks on several cores and the radix sort. The
    // sprites must be the ones made one by one, sorted by comparing.
    let mut s = swarm(Vec3::ZERO, 0.3, 0.2);
    s.particles = (0..20_000u32)
        .map(|i| {
            let r = |k: u32| (i.wrapping_mul(2_654_435_761).wrapping_add(k * 40_503) >> 8) as f32 / 16_777_216.0;
            let at = Vec3::new(r(1) * 8.0 - 4.0, r(2) * 6.0 - 3.0, -2.0 - r(3) * 9.0);
            // Some share a place: equal distances keep the order they were made in.
            let at = if i % 7 == 0 { Vec3::new(0.0, 0.0, -5.0) } else { at };
            Particle { at, age: r(4), velocity: Vec3::new(0.0, r(5), 0.0), life: 2.0 }
        })
        .collect();
    let mut scene = Scene::default();
    scene.particles = vec![s];
    let camera = Camera::new(Vec3::ZERO);
    let mut p = Prepared::default();
    p.prepare(&scene, &camera, (W, H), 0.0, 0, &SkyLight::NONE);
    let projection = camera.projection(W as f32 / H as f32);
    let view = (&(projection * camera.view()), &projection, Lens::of(&projection, false));
    let (swarm, pre, size) = (&scene.particles[0], camera.film.pre_scale(), (W as f32, H as f32));
    let one = |q: &Particle| {
        let mut s = sprite((&scene, &SkyLight::NONE), &camera, view, size, swarm, (q.at, q.velocity), q.age / q.life)?;
        s.color[..3].iter_mut().for_each(|c| *c *= pre);
        Some(s)
    };
    let mut want: Vec<Sprite> = swarm.particles.iter().filter_map(one).collect();
    let mut order: Vec<(f32, usize)> = want.iter().enumerate().map(|(i, s)| (s.distance + 0.0, i)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    want = order.iter().map(|&(_, i)| want[i]).collect();
    assert!(want.len() > 10_000, "{}", want.len());
    assert!(p.sprites == want, "the same sprites in the same order");
    // And the same pixels as when every band looked at every sprite (pinned from then).
    let mut r = Renderer::with_settings(W, H, RenderSettings::default());
    r.render(&scene, &camera, 0.0);
    let hash = r.light().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &l| (h ^ l).wrapping_mul(0x0100_0000_01b3));
    assert_eq!(hash, BIG_SWARM_PIXELS, "{hash:#x}");
}

const BIG_SWARM_PIXELS: u64 = 0xd3e5_489e_7912_8922;

#[test]
fn far_particles_are_seen_through_the_air_the_same_for_both_renderers() {
    // 20 m counted as 20 km of air, no fog: only the air between changes them.
    let mut scene = Scene::default();
    scene.env.fog_density = 0.0;
    scene.env.atmosphere.physical = true;
    scene.env.sun_dir = Vec3::new(0.3, 0.4, -1.0).normalize();
    scene.particles = vec![swarm(Vec3::new(0.0, 0.0, -20.0), 1.0, 0.0), swarm(Vec3::new(0.0, 0.0, -20.0), 1.0, 1.0)];
    let camera = Camera::new(Vec3::ZERO);
    let colors = |scale: f32, drawn: bool| {
        let mut s = scene.clone();
        s.env.atmosphere.aerial_scale = scale;
        let mut light = SkyLight::NONE;
        if drawn {
            light.update_drawn(&s.env, 2);
        } else {
            light.update(&s.env);
        }
        let mut p = Prepared::default();
        p.prepare(&s, &camera, (W, H), 0.0, 0, &light);
        p.sprites.iter().map(|s| s.color).collect::<Vec<_>>()
    };
    let (card, cpu, clear) = (colors(1000.0, false), colors(1000.0, true), colors(0.0, true));
    assert_eq!(card, cpu, "the card's sky light and the CPU's give the same particles");
    // A covering white dot: dimmed, and the air's blue laid over it.
    let (hazy, plain) = (card[0], clear[0]);
    assert!(hazy[0] < plain[0] && hazy[2] / hazy[0] > plain[2] / plain[0], "{hazy:?} {plain:?}");
    // An adding one: only dimmed (the air's light is the surface's behind it).
    let (hazy, plain) = (card[1], clear[1]);
    assert!(hazy[0] < plain[0] && hazy[3] == 0.0, "{hazy:?} {plain:?}");
}

#[test]
fn particles_the_view_cant_use_are_left_out_or_kept_in_bounds() {
    let mut scene = Scene::default();
    let camera = Camera::new(Vec3::ZERO);
    let mut hidden = swarm(Vec3::new(0.0, 0.0, -4.0), 1.0, 0.0);
    hidden.hidden = true;
    scene.particles = vec![
        swarm(Vec3::new(0.0, 0.0, 4.0), 1.0, 0.0),   // behind the camera
        swarm(Vec3::new(0.0, 0.0, -0.01), 1.0, 0.0), // inside the near plane
        swarm(Vec3::new(0.0, 0.0, -4.0), 0.0, 0.0),  // no size
        swarm(Vec3::new(90.0, 0.0, -4.0), 1.0, 0.0), // off to the side
        hidden,
    ];
    let mut p = Prepared::default();
    p.prepare(&scene, &camera, (W, H), 0.0, 0, &SkyLight::NONE);
    assert!(p.is_empty(), "{:?}", p.groups);
    // A huge one just past the near plane covers the view, its shape capped.
    scene.particles = vec![swarm(Vec3::new(0.0, 0.0, -0.2), 9_000.0, 0.0)];
    p.prepare(&scene, &camera, (W, H), 0.0, 0, &SkyLight::NONE);
    let s = p.sprites[0];
    assert!(s.across[0] <= MOST_PIXELS && s.along[1] <= MOST_PIXELS && s.distance > 0.0, "{s:?}");
    assert!(s.color.iter().all(|c| c.is_finite()));
    let mut r = Renderer::with_settings(W, H, RenderSettings::default());
    r.render(&scene, &camera, 0.0);
    assert!(r.light().iter().all(|&l| crate::render::half::unpack(l).iter().all(|c| c.is_finite())));
}
