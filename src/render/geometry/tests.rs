//! Triangle setup (cull, clip, off screen, UVs) and the list's runs on
//! several threads against one thread, bit for bit.

use super::setup::{clip_near, setup_triangle_with_uvs};
use super::*;
use crate::camera::Camera;
use crate::math::Vec3;

fn cv(x: f32, y: f32, z: f32) -> ClipVertex {
    ClipVertex { clip: Vec4::new(x, y, z, 1.0), world: Vec3::ZERO, normal: Vec3::UP }
}

fn setup(tri: [ClipVertex; 3], cull: Cull) -> Vec<ScreenTriangle> {
    let mut out = Vec::new();
    setup_triangle(&tri, (32, 32), cull, 0, &mut out);
    out
}

#[test]
fn cube_in_front_of_the_camera_shows_its_front_faces_only() {
    let cam = Camera::new(Vec3::new(0.0, 0.0, 5.0));
    let mut list = TriangleList::default();
    list.begin(cam.projection(1.0) * cam.view(), 64, 64, Cull::Back);
    list.add_mesh(&Mesh::cube(1.0), &Mat4::IDENTITY, 7);
    assert_eq!(list.len(), 2, "only the face towards the camera");
    assert!(list.iter().all(|t| t.object == 7));

    list.begin(cam.projection(1.0) * cam.view(), 64, 64, Cull::Off);
    list.add_mesh(&Mesh::cube(1.0), &Mat4::IDENTITY, 0);
    assert_eq!(list.len(), 12, "with culling off, all 6 faces are kept");
}

#[test]
fn mesh_behind_the_camera_is_dropped() {
    let cam = Camera::new(Vec3::ZERO);
    let mut list = TriangleList::default();
    list.begin(cam.projection(1.0) * cam.view(), 64, 64, Cull::Off);
    list.add_mesh(&Mesh::cube(1.0), &Mat4::translation(Vec3::new(0.0, 0.0, 5.0)), 0);
    assert_eq!(list.len(), 0);
}

#[test]
fn back_faces_are_culled_only_when_asked() {
    let (a, b, c) = (cv(-0.8, -0.8, 0.0), cv(0.8, -0.8, 0.0), cv(0.0, 0.8, 0.0));
    assert_eq!(setup([a, b, c], Cull::Back).len(), 1);
    assert_eq!(setup([a, c, b], Cull::Back).len(), 0);
    assert_eq!(setup([a, c, b], Cull::Off).len(), 1);
    assert_eq!((setup([a, b, c], Cull::Front).len(), setup([a, c, b], Cull::Front).len()), (0, 1), "the inside only");
}

#[test]
fn triangle_through_the_near_plane_is_cut_into_two() {
    let tri = [cv(-0.5, -0.5, 0.0), cv(0.5, -0.5, 0.0), cv(0.0, 0.5, -3.0)];
    assert_eq!(clip_near(&tri).1, 4);
    let out = setup(tri, Cull::Back);
    assert_eq!(out.len(), 2);
    assert!(out.iter().flat_map(|t| t.v).all(|v| (0.0..=1.0).contains(&v.z)));
}

#[test]
fn off_screen_triangle_is_dropped() {
    assert!(setup([cv(2.0, 2.0, 0.0), cv(3.0, 2.0, 0.0), cv(2.5, 3.0, 0.0)], Cull::Off).is_empty());
}

#[test]
fn uvs_are_cut_at_the_near_plane_and_follow_their_corners() {
    // UV = world x, y at every corner, so every corner made by the cut must keep that.
    let corner = |x: f32, y: f32, z: f32| {
        (ClipVertex { clip: Vec4::new(x, y, z, 1.0), world: Vec3::new(x, y, z), normal: Vec3::UP }, [x, y])
    };
    let mut list = TriangleList::default();
    list.begin(Mat4::IDENTITY, 32, 32, Cull::Off);
    let part = &mut list.parts[0];
    for tri in [
        [corner(-0.5, -0.5, 0.0), corner(0.5, -0.5, 0.0), corner(0.0, 0.5, -3.0)],
        [corner(-0.5, -0.5, 0.0), corner(0.0, 0.5, 0.0), corner(0.5, -0.5, 0.0)],
    ] {
        setup_triangle_with_uvs(&tri, (32, 32), Cull::Off, 0, (&mut part.triangles, &mut part.uvs));
    }
    assert_eq!(
        (part.triangles.len(), part.uvs.len()),
        (3, 3),
        "two from the cut, one whole; one of the two windings swaps corners"
    );
    for (t, uvs) in part.triangles.iter().zip(&part.uvs) {
        for (v, uv) in t.v.iter().zip(uvs) {
            assert!((v.world.x - uv[0]).abs() < 1e-6 && (v.world.y - uv[1]).abs() < 1e-6, "{v:?} {uv:?}");
        }
    }
    // A plain mesh after a textured one keeps the lists side by side.
    list.add_mesh(&Mesh::cube(1.0), &Mat4::IDENTITY, 1);
    assert!(list.len() > 3);
    assert_eq!(list.parts[0].uvs.len(), list.len());
}

/// Everything about a triangle as bits, with its list index and UVs.
fn bits(list: &TriangleList, rows: usize, height: usize) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    for y0 in (0..height).step_by(rows) {
        for (index, t, uvs) in list.in_band(y0) {
            let mut b = vec![index as u32, t.object as u32, t.x0 as u32, t.x1 as u32, t.y0 as u32, t.y1 as u32];
            for v in &t.v {
                let f = [v.x, v.y, v.z, v.inv_w, v.world.x, v.world.y, v.world.z, v.normal.x, v.normal.y, v.normal.z];
                b.extend(f.map(f32::to_bits));
            }
            b.push(t.inv_area.to_bits());
            b.extend(uvs.into_iter().flatten().flatten().map(|u| u.to_bits()));
            out.push(b);
        }
    }
    out
}

#[test]
fn runs_on_any_thread_count_make_the_same_triangles_in_the_same_order() {
    use crate::scene::Material;
    // Hundreds of spinning, scaled objects of several meshes, some showing an image.
    let mut scene = Scene::default();
    let meshes = [scene.add_mesh(Mesh::uv_sphere(1.0, 12, 24)), scene.add_mesh(Mesh::cube(1.0))];
    for k in 0..400 {
        let material = Material::matte(Vec3::ONE);
        let material = if k % 7 == 0 { material.textured(0, [1.0, 1.0]) } else { material };
        let (x, z) = ((k % 20) as f32 * 2.0 - 20.0, (k / 20) as f32 * -2.0 - 3.0);
        let o = Object::new(meshes[k % 2], material).at(x, (k % 3) as f32, z).spinning(0.3, 1.0, 0.1);
        scene.add(o);
    }
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.7)).collect();
    let camera = Camera::new(Vec3::new(0.0, 4.0, 6.0));
    let (w, h, rows) = (320, 180, 7);
    let make = |threads: usize| {
        let mut list = TriangleList { with_uvs: true, threads, ..TriangleList::default() };
        list.begin(camera.projection(w as f32 / h as f32) * camera.view(), w, h, Cull::Back);
        list.add_where(&scene, &models, |i| i % 5 != 3);
        list.add_object(&scene, &models[3], 3); // a single add after the runs goes last
        list.sort(h, rows);
        (bits(&list, rows, h), list.len(), list.used)
    };
    let (one, len, parts) = make(1);
    assert!(len > 20_000 && parts == 1, "{len} triangles in {parts} part");
    for threads in [3, 7, 16] {
        let (many, len_many, parts) = make(threads);
        assert!(parts > 2, "{threads} threads: {parts} parts");
        assert_eq!(len_many, len);
        assert!(many == one, "{threads} threads differ from one");
    }
}

#[test]
fn skipping_meshes_off_screen_keeps_every_triangle_bit_for_bit() {
    use crate::scene::Material;
    // Balls, boxes and rings all around the camera, many across the edges of
    // its view (beside, above, behind, through the near plane, past the far one).
    let mut scene = Scene::default();
    let meshes = [
        scene.add_mesh(Mesh::uv_sphere(1.0, 8, 12)),
        scene.add_mesh(Mesh::cube(1.0)),
        scene.add_mesh(Mesh::torus(1.0, 0.3, 12, 6)),
    ];
    for k in 0..3000 {
        let (x, y, z) =
            ((k % 30) as f32 * 7.3 - 105.0, (k / 30 % 10) as f32 * 4.1 - 18.0, (k / 300) as f32 * -60.0 + 8.0);
        let o = Object::new(meshes[k % 3], Material::matte(Vec3::ONE)).at(x, y, z);
        scene.add(o.scaled(1.0 + (k % 4) as f32 * 0.5, 1.0, 0.7).spinning(0.2, 1.0, 0.4));
    }
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.9)).collect();
    let camera = Camera::new(Vec3::new(0.0, 0.0, 0.0)).looking_at(Vec3::new(3.0, -1.0, -10.0));
    let (w, h, rows) = (200, 120, 8);
    let view_proj = camera.projection(w as f32 / h as f32) * camera.view();
    let mut culled = TriangleList { threads: 4, ..TriangleList::default() };
    culled.begin(view_proj, w, h, Cull::Back);
    culled.add_where(&scene, &models, |_| true);
    culled.sort(h, rows);
    let mut every = TriangleList::default();
    every.begin(view_proj, w, h, Cull::Back);
    for i in scene.draw_order() {
        every.add_mesh(scene.mesh(scene.objects[i].mesh), &models[i], i);
    }
    every.sort(h, rows);
    let skipped = (0..scene.objects.len())
        .filter(|&i| setup::box_outside_view(&scene.mesh_box(scene.objects[i].mesh).unwrap(), &(view_proj * models[i])))
        .count();
    assert!(skipped > 500 && skipped < 2500, "{skipped} of 3000 skipped");
    assert!(culled.len() > 1000 && bits(&culled, rows, h) == bits(&every, rows, h), "{} triangles", culled.len());
}

#[test]
fn depth_only_makes_the_same_depth_and_coverage_without_world_or_normal() {
    let mut scene = Scene::default();
    let ball = scene.add_mesh(Mesh::uv_sphere(1.0, 12, 24));
    for k in 0..30 {
        let o = Object::new(ball, crate::scene::Material::matte(Vec3::ONE)).at(k as f32 - 15.0, 0.5, -6.0 - k as f32);
        scene.add(o.scaled(1.0, 2.0, 0.5).spinning(0.4, 1.0, 0.0));
    }
    let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(1.3)).collect();
    let camera = Camera::new(Vec3::new(0.0, 3.0, 5.0));
    let make = |depth_only: bool| {
        let mut list = TriangleList { depth_only, threads: 3, ..TriangleList::default() };
        list.begin(camera.projection(1.5) * camera.view(), 240, 160, Cull::Off);
        list.add_where(&scene, &models, |_| true);
        list.sort(160, 10);
        list
    };
    let (full, slim) = (make(false), make(true));
    // What a depth fill reads, band by band in draw order (floats print so they read back to the same bits).
    let read = |t: &DepthTriangle| format!("{t:?}");
    let bands = |list: &TriangleList, slim: bool| {
        let mut out = Vec::new();
        for y0 in (0..160).step_by(10) {
            match slim {
                true => out.extend(list.in_band_depth(y0).map(|(t, _)| read(t))),
                false => out.extend(list.in_band(y0).map(|(_, t, _)| read(&DepthTriangle::from(t)))),
            }
        }
        out
    };
    let (a, b) = (bands(&full, false), bands(&slim, true));
    assert!(a.len() > 1000 && a == b, "{} triangles", a.len());
    assert_eq!((slim.len(), slim.iter().count()), (full.len(), 0), "kept slim only");
}

#[test]
fn runs_cover_the_order_once_with_whole_objects() {
    let picked: Vec<usize> = (0..50).collect();
    let count = |i: usize| 1000 + i * 37;
    for threads in [1, 2, 7, 64] {
        let r = runs(&picked, count, threads);
        assert_eq!(r.first().map(|r| r.start), Some(0));
        assert_eq!(r.last().map(|r| r.end), Some(50));
        assert!(r.windows(2).all(|p| p[0].end == p[1].start && p[0].start < p[0].end));
        assert_eq!(r.len() == 1, threads == 1, "{threads} threads: {} runs", r.len());
    }
    let all = 0..2;
    assert_eq!(runs(&[0, 1], |_| 10, 16), vec![all], "too little work to split");
}
