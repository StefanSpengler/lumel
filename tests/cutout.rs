//! Alpha cutout (`cutout THRESHOLD`) on `scenes/cutout.scene`: leaf cards
//! from a glTF `MASK` material, a leaf panel and a chain-link fence. The
//! cut leaves holes where the images are clear, in the picture and in every
//! shadow; the processor, Direct3D 11 and Direct3D 12 draw it alike, and the
//! traced sun shadow alpha-tests the same corners the CPU tracer does.

use lumel::camera::Camera;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;
use lumel::scene_file::read;
use std::path::Path;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

/// The scene and its camera; `cut` false turns every cutout off (whole surfaces).
fn cutout_scene(cut: bool) -> (Scene, Camera) {
    let (file, problems) = read("scenes/cutout.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let mut scene = file.build(Path::new("scenes")).unwrap();
    let cutouts = scene.objects.iter().filter(|o| o.material.cutout().is_some()).count();
    assert_eq!(cutouts, 5, "three bushes (from the glTF's MASK), the panel and the fence");
    if !cut {
        for o in &mut scene.objects {
            o.material.finish_mut().cutout = 0.0;
        }
    }
    (scene, file.start_camera())
}

fn cpu_picture(scene: &Scene, camera: &Camera) -> Vec<u32> {
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render(scene, camera, TIME);
    cpu.pixels().to_vec()
}

#[test]
fn the_cut_leaves_holes_and_the_whole_cards_do_not() {
    let (cut, camera) = cutout_scene(true);
    let (whole, _) = cutout_scene(false);
    let d = lumel::compare::compare(&cpu_picture(&cut, &camera), &cpu_picture(&whole, &camera), W, 3);
    eprintln!("cut against whole: {} of {} pixels differ", d.different, W * H);
    // The cards, the panel and the fence (and their shadows) open up: a large share changes.
    assert!(d.different * 10 >= W * H, "{} pixels", d.different);
}

/// `inspect` counts what the picture shows: a box behind the chain-link fence is
/// seen through its holes, and hidden behind a whole fence; the fence's own
/// pixels are only its wires. Also seen through a see-through cut fence.
#[test]
fn inspect_sees_through_the_holes() {
    use lumel::math::Vec3;
    use lumel::scene::{Material, Object};
    let look = |cut: bool, opacity: f32| {
        let (mut scene, _) = cutout_scene(cut);
        let fence = (0..scene.objects.len()).find(|&i| scene.label(i) == "fence").unwrap();
        scene.objects[fence].opacity = opacity;
        let cube = scene.add_mesh(lumel::mesh::Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::new(0.9, 0.1, 0.1))).named("target").at(3.6, 1.0, -6.0));
        // From beyond the fence, looking at the box through it.
        let camera = Camera::new(Vec3::new(9.0, 1.0, -6.0)).looking_at(Vec3::new(0.0, 1.0, -6.0));
        let mut cpu = Renderer::with_settings(W, H, settings());
        let r = cpu.inspect(&scene, &camera, TIME);
        let target = r.objects.iter().position(|o| o.name == "target").unwrap();
        // The target's pixels, and how many of them list the fence in front.
        let (mut shown, mut behind_fence) = (0, 0);
        for (x, y) in (0..H).flat_map(|y| (0..W).map(move |x| (x, y))) {
            let Some(hit) = r.at(x, y).filter(|h| h.object == target) else { continue };
            shown += 1;
            behind_fence += usize::from(hit.through.contains(&fence));
        }
        (r.objects[target].clone(), r.objects[fence].clone(), (shown, behind_fence))
    };
    let (seen, wires, _) = look(true, 1.0);
    let (hidden, whole, _) = look(false, 1.0);
    eprintln!(
        "target {} of {} px seen through the cut fence, {} behind the whole one; fence {} px cut, {} whole",
        seen.visible_pixels, seen.unblocked_pixels, hidden.visible_pixels, wires.visible_pixels, whole.visible_pixels
    );
    assert_eq!(hidden.visible_pixels, 0, "a whole fence hides the box");
    assert!(seen.visible_pixels * 2 >= seen.unblocked_pixels, "most of the box shows through the holes: {seen:?}");
    assert!(wires.visible_pixels * 2 < whole.visible_pixels, "{wires:?} {whole:?}");
    assert!(wires.unblocked_pixels * 2 < whole.unblocked_pixels, "{wires:?} {whole:?}");
    // See-through and cut: its own count is only its wires in front of the box.
    let (_, glass, (shown, wired)) = look(true, 0.5);
    assert!(glass.visible_pixels > 0 && glass.visible_pixels * 2 < whole.visible_pixels, "{glass:?}");
    // A pixel's `through` lists it over its wires, not over its holes.
    let (_, _, (all, listed)) = look(false, 0.5);
    eprintln!("the see-through fence is listed over {wired} of the box's {shown} px cut, {listed} of {all} whole");
    assert!(all > 0 && listed == all, "a whole see-through fence is in front of every pixel of the box");
    assert!(wired > 0 && wired * 2 < shown, "the cut one only over its wires");
}

#[cfg(windows)]
mod card {
    use super::*;
    use lumel::compare::compare;
    use lumel::gpu::{GpuOptions, GpuRenderer};
    use lumel::gpu12::ray_reference::TracedScene;
    use lumel::gpu12::D3d12Renderer;

    fn d3d11(scene: &Scene, camera: &Camera) -> Vec<u32> {
        let mut gpu = GpuRenderer::headless(W, H, settings(), GpuOptions::default()).unwrap();
        gpu.render(scene, camera, TIME).unwrap();
        gpu.pixels().unwrap()
    }

    #[test]
    fn the_card_draws_the_cutouts_as_the_processor_does() {
        let (scene, camera) = cutout_scene(true);
        let cpu = cpu_picture(&scene, &camera);
        let d11 = d3d11(&scene, &camera);
        let d = compare(&cpu, &d11, W, 3);
        eprintln!("CPU against Direct3D 11: {} pixels differ, mean {:.3}", d.different, d.mean);
        // Edges of cut texels round either way (the same rule as textured_scene.rs).
        assert!(d.different as f64 <= 0.005 * (W * H) as f64 && d.mean <= 0.5, "{d:?}");
        let Ok(mut gpu12) = D3d12Renderer::headless(W, H, settings(), false) else { return };
        gpu12.render(&scene, &camera, TIME).unwrap();
        let d = compare(&d11, &gpu12.pixels().unwrap(), W, 0);
        assert_eq!(d.different, 0, "Direct3D 12 draws what Direct3D 11 draws");
    }

    /// Direct3D 12 tracing the sun's shadow, or `None` where it can't (see `gpu12_rays.rs`).
    fn traced() -> Option<D3d12Renderer> {
        let mut gpu = D3d12Renderer::headless(W, H, settings(), false).ok()?;
        if let Err(e) = gpu.set_ray_traced_shadows(true) {
            let expected = std::env::var_os("LUMEL_EXPECT_GPU").is_some() && gpu.can_trace();
            assert!(!expected, "LUMEL_EXPECT_GPU is set and the card traces, but: {e}");
            eprintln!("no ray traced shadows here: {e}");
            return None;
        }
        Some(gpu)
    }

    fn mask_of(gpu: &mut D3d12Renderer, scene: &Scene, camera: &Camera) -> (Vec<u8>, Vec<f32>) {
        gpu.render(scene, camera, TIME).unwrap();
        let (mask, depth) = gpu.mask_and_depth().unwrap();
        (mask.expect("the lit view used the mask"), depth)
    }

    #[test]
    fn traced_shadows_fall_through_the_holes_as_the_cpu_traces_them() {
        let Some(mut gpu) = traced() else { return };
        let (scene, camera) = cutout_scene(true);
        let (whole, _) = cutout_scene(false);
        let (mask, depth) = mask_of(&mut gpu, &scene, &camera);
        let cpu = TracedScene::new(&scene, TIME).mask(&gpu.last_rays().unwrap(), &depth, W);
        let differ = mask.iter().zip(&cpu).filter(|(a, b)| a != b).count();
        let shadowed = cpu.iter().filter(|&&v| v == 0).count();
        eprintln!("{differ} of {} traced pixels differ from the CPU ({shadowed} in shadow)", W * H);
        // The same bound as gpu12_rays.rs: rays grazing an edge (of a triangle or a texel) go either way.
        assert!(differ * 500 <= W * H, "{differ} pixels differ");
        // Whole cards shadow more: the holes let the sun through.
        // Compared only where both drew the same surface (a hole shows what is behind the card).
        let (solid, solid_depth) = mask_of(&mut gpu, &whole, &camera);
        let same: Vec<usize> = (0..W * H).filter(|&i| depth[i] < 1.0 && depth[i] == solid_depth[i]).collect();
        let opened = same.iter().filter(|&&i| mask[i] == 255 && solid[i] == 0).count();
        let closed = same.iter().filter(|&&i| mask[i] == 0 && solid[i] == 255).count();
        eprintln!("cutting lights {opened} pixels the whole cards shadow, shadows {closed}");
        assert!(opened * 100 >= W * H && closed == 0, "{opened} opened, {closed} closed");
    }

    /// A posed (animated) UV-mapped cutout: its UVs never move, so the traced shadow's
    /// corners go to the card once, not every frame, and the shadow still follows the pose.
    #[test]
    fn a_posed_leaf_card_sends_its_corners_once() {
        let Some(mut gpu) = traced() else { return };
        let (mut scene, camera) = cutout_scene(true);
        let card = scene
            .objects
            .iter()
            .find(|o| o.material.cutout().is_some() && scene.mesh(o.mesh).has_uvs())
            .expect("the shrub's leaf cards have UVs")
            .mesh;
        for frame in 0..12 {
            // Sway the cards' tops: a new vertex revision every frame, as a clip gives.
            scene.pose_mesh(card, |v| {
                for p in v.iter_mut().filter(|p| p.pos.y > 0.5) {
                    p.pos.x += 0.02 * if frame % 2 == 0 { 1.0 } else { -1.0 };
                }
            });
            gpu.render(&scene, &camera, TIME).unwrap();
        }
        assert_eq!(gpu.ray_cut_uploads(), 1, "made once, kept through 12 poses");
        // Still traced where the posed cards are: against the CPU tracing the posed scene.
        let (mask, depth) = mask_of(&mut gpu, &scene, &camera);
        let cpu = TracedScene::new(&scene, TIME).mask(&gpu.last_rays().unwrap(), &depth, W);
        let differ = mask.iter().zip(&cpu).filter(|(a, b)| a != b).count();
        assert!(differ * 500 <= W * H, "{differ} pixels differ from the CPU after posing");
    }

    #[test]
    fn traced_and_mapped_cutout_shadows_differ_only_along_edges() {
        let Some(mut traced) = traced() else { return };
        let mut mapped = D3d12Renderer::headless(W, H, settings(), false).unwrap();
        let (mut scene, camera) = cutout_scene(true);
        scene.env.depth_prepass = true; // so the shadow maps fill the mask too
        let (rays, depth) = mask_of(&mut traced, &scene, &camera);
        let (maps, _) = mask_of(&mut mapped, &scene, &camera);
        // A pixel is on an edge when the traced mask has both lit and shadow within `R` pixels.
        const R: isize = 3;
        let on_edge = |i: usize| {
            let (x, y) = ((i % W) as isize, (i / W) as isize);
            let (mut lit, mut dark) = (false, false);
            for dy in -R..=R {
                for dx in -R..=R {
                    let (u, v) = (x + dx, y + dy);
                    if (0..W as isize).contains(&u) && (0..H as isize).contains(&v) {
                        let m = rays[v as usize * W + u as usize];
                        (lit, dark) = (lit || m >= 128, dark || m < 128);
                    }
                }
            }
            lit && dark
        };
        let drawn: Vec<usize> = (0..W * H).filter(|&i| depth[i] < 1.0).collect();
        let disagree: Vec<usize> = drawn.iter().copied().filter(|&i| (rays[i] >= 128) != (maps[i] >= 128)).collect();
        let inside = disagree.iter().filter(|&&i| !on_edge(i)).count();
        eprintln!(
            "traced and mapped disagree on {} of {} drawn pixels, {inside} away from an edge",
            disagree.len(),
            drawn.len()
        );
        // The shapes match: the leaf and wire shadows are the same holes, softened by the maps' texels.
        assert!(disagree.len() * 100 <= 10 * drawn.len(), "{} pixels", disagree.len());
        // Away from any edge they differ only on the leaves themselves, where a ray from one
        // crossed card meets the next (shadowed) and the maps' bias steps past it (lit):
        // measured 75 of 34,783 drawn pixels (0.22%).
        assert!(inside * 200 <= drawn.len(), "{inside} pixels disagree away from any edge");
    }
}
