//! Geometry stage, once per frame and pass (camera view or sun view): moves
//! each mesh into place (vertex stage), then sets up its triangles: drops the
//! ones that are off screen, cuts away the part behind the camera (near
//! plane), drops back faces, and projects the rest to pixel coordinates.
//! The pixel stage (`raster`) only reads the finished [`TriangleList`].

use super::raster::{edge, EdgeFn, ScreenTriangle, ScreenVertex};
use crate::math::{Mat4, Vec3, Vec4};
use crate::mesh::Mesh;
use crate::scene::{Object, Scene};

/// Which triangles to skip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cull {
    /// Skip triangles facing away from the viewer (normal for closed meshes).
    #[default]
    Back,
    /// Keep every triangle (used for the shadow map).
    Off,
    /// Keep only the triangles facing away (a see-through object's inside).
    Front,
}

/// A vertex after the vertex stage: clip-space position plus shading attributes.
#[derive(Clone, Copy, Debug)]
pub struct ClipVertex {
    pub clip: Vec4,
    pub world: Vec3,
    pub normal: Vec3,
}

/// Screen triangles for one pass. Call [`TriangleList::begin`] first.
#[derive(Default)]
pub struct TriangleList {
    pub triangles: Vec<ScreenTriangle>,
    /// UVs at each triangle's corners (in the order of `ScreenTriangle::v`)
    /// when `with_uvs` is on: empty until the first triangle of a mesh with
    /// UVs whose object shows an image, then one per triangle (zeros for the rest).
    pub uvs: Vec<[[f32; 2]; 3]>,
    /// Keep UVs (the camera's pass; the shadow pass has no use for them).
    pub with_uvs: bool,
    view_proj: Mat4,
    width: usize,
    height: usize,
    cull: Cull,
    /// Reused per mesh to avoid allocating every frame.
    scratch: Vec<ClipVertex>,
}

impl TriangleList {
    /// Clears the list for a new pass seen through `view_proj` onto a `width` x `height` image.
    pub fn begin(&mut self, view_proj: Mat4, width: usize, height: usize, cull: Cull) {
        self.triangles.clear();
        self.uvs.clear();
        self.view_proj = view_proj;
        (self.width, self.height, self.cull) = (width, height, cull);
    }

    /// Which triangles the next meshes added keep (`begin` sets it first).
    pub fn set_cull(&mut self, cull: Cull) {
        self.cull = cull;
    }

    /// Adds object `index` of `scene` placed by `model`, with its UVs if it shows an image by them.
    pub fn add_object(&mut self, scene: &Scene, model: &Mat4, index: usize) {
        let (object, mesh) = (&scene.objects[index], scene.mesh(scene.objects[index].mesh));
        if self.with_uvs && object.material.is_textured() && mesh.has_uvs() {
            self.add_mesh_with_uvs(mesh, model, index);
        } else {
            self.add_mesh(mesh, model, index);
        }
    }

    /// Adds every object of `scene` that `include` accepts. `models` holds each
    /// object's model matrix, in `scene.objects` order.
    pub fn add_scene(&mut self, scene: &Scene, models: &[Mat4], include: impl Fn(&Object) -> bool) {
        self.add_where(scene, models, |index| include(&scene.objects[index]));
    }

    /// [`TriangleList::add_scene`] for the objects whose index `include` accepts.
    pub fn add_where(&mut self, scene: &Scene, models: &[Mat4], include: impl Fn(usize) -> bool) {
        assert_eq!(models.len(), scene.objects.len(), "need one model matrix per object");
        // The card's order: on equal depths the first drawn wins on both.
        for index in scene.draw_order() {
            if include(index) {
                self.add_object(scene, &models[index], index);
            }
        }
    }

    /// Like [`TriangleList::add_mesh`], also keeping the mesh's UVs in `uvs`.
    pub fn add_mesh_with_uvs(&mut self, mesh: &Mesh, model: &Mat4, object: usize) {
        self.uvs.resize(self.triangles.len(), [[0.0; 2]; 3]);
        self.fill_scratch(mesh, model);
        for t in &mesh.triangles {
            let corners = t.map(|i| (self.scratch[i as usize], mesh.uvs[i as usize]));
            setup_triangle_with_uvs(&corners, (self.width, self.height), self.cull, object, self);
        }
    }

    fn fill_scratch(&mut self, mesh: &Mesh, model: &Mat4) {
        let mvp = self.view_proj * *model;
        let normal_matrix = model.normal_matrix();
        self.scratch.clear();
        self.scratch.extend(mesh.vertices.iter().map(|v| ClipVertex {
            clip: mvp.transform(Vec4::point(v.pos)),
            world: model.transform_point(v.pos),
            normal: normal_matrix.mul_vec(v.normal),
        }));
    }

    /// Adds `mesh` placed by `model`. `object` (an index into `Scene::objects`)
    /// is stored on each triangle so the pixel stage can find its material.
    pub fn add_mesh(&mut self, mesh: &Mesh, model: &Mat4, object: usize) {
        debug_assert!(self.width > 0 && self.height > 0, "call begin() before adding meshes");
        self.fill_scratch(mesh, model);
        for t in &mesh.triangles {
            let corners = t.map(|i| self.scratch[i as usize]);
            setup_triangle(&corners, (self.width, self.height), self.cull, object, &mut self.triangles);
        }
        if !self.uvs.is_empty() {
            self.uvs.resize(self.triangles.len(), [[0.0; 2]; 3]);
        }
    }
}

/// [`setup_triangle`] for corners with UVs: the UVs are cut at the near
/// plane like the rest and stored in `list.uvs` in the corners' final order.
fn setup_triangle_with_uvs(
    tri: &[(ClipVertex, [f32; 2]); 3],
    size: (usize, usize),
    cull: Cull,
    object: usize,
    list: &mut TriangleList,
) {
    if outside_view(&tri.map(|c| c.0)) {
        return;
    }
    let lerp = |a: &(ClipVertex, [f32; 2]), b: &(ClipVertex, [f32; 2]), t: f32| {
        let uv = [a.1[0] + (b.1[0] - a.1[0]) * t, a.1[1] + (b.1[1] - a.1[1]) * t];
        (lerp_vertex(&a.0, &b.0, t), uv)
    };
    let (poly, n) = clip_near_with(tri, |c| c.0.clip, lerp);
    for i in 1..n.saturating_sub(1) {
        if let Some((t, front)) = project([&poly[0].0, &poly[i].0, &poly[i + 1].0], size, cull, object) {
            let uv = [poly[0].1, poly[i].1, poly[i + 1].1];
            list.uvs.push(if front { [uv[0], uv[2], uv[1]] } else { uv });
            list.triangles.push(t);
        }
    }
}

/// Clips, culls and projects one triangle onto a `size.0` x `size.1` image,
/// appending 0, 1 or 2 screen triangles to `out`.
pub fn setup_triangle(
    tri: &[ClipVertex; 3],
    size: (usize, usize),
    cull: Cull,
    object: usize,
    out: &mut Vec<ScreenTriangle>,
) {
    if outside_view(tri) {
        return;
    }
    let (poly, n) = clip_near(tri);
    for i in 1..n.saturating_sub(1) {
        if let Some((t, _)) = project([&poly[0], &poly[i], &poly[i + 1]], size, cull, object) {
            out.push(t);
        }
    }
}

/// True if all corners are beyond the same side of the view volume.
fn outside_view(tri: &[ClipVertex; 3]) -> bool {
    let all = |test: fn(&Vec4) -> bool| tri.iter().all(|v| test(&v.clip));
    all(|p| p.x > p.w)
        || all(|p| p.x < -p.w)
        || all(|p| p.y > p.w)
        || all(|p| p.y < -p.w)
        || all(|p| p.z > p.w)
        || all(|p| p.z < -p.w)
}

/// Cuts the triangle against the near plane (keeps z >= -w). Returns a polygon
/// with 0, 3 or 4 corners (the count is the second value).
fn clip_near(tri: &[ClipVertex; 3]) -> ([ClipVertex; 4], usize) {
    clip_near_with(tri, |v| v.clip, lerp_vertex)
}

/// The point `t` of the way from `a` to `b`.
fn lerp_vertex(a: &ClipVertex, b: &ClipVertex, t: f32) -> ClipVertex {
    ClipVertex {
        clip: a.clip + (b.clip - a.clip) * t,
        world: a.world.lerp(b.world, t),
        normal: a.normal.lerp(b.normal, t),
    }
}

/// [`clip_near`] for any corner type, given its clip position and how to blend two.
#[inline(always)]
fn clip_near_with<T: Copy>(
    tri: &[T; 3],
    clip: impl Fn(&T) -> Vec4,
    lerp: impl Fn(&T, &T, f32) -> T,
) -> ([T; 4], usize) {
    let mut out = [tri[0]; 4];
    let mut n = 0;
    for (i, cur) in tri.iter().enumerate() {
        let next = &tri[(i + 1) % 3];
        let (c, d) = (clip(cur), clip(next));
        let (dc, dn) = (c.z + c.w, d.z + d.w);
        if dc >= 0.0 {
            out[n] = *cur;
            n += 1;
        }
        if (dc >= 0.0) != (dn >= 0.0) {
            out[n] = lerp(cur, next, dc / (dc - dn));
            n += 1;
        }
    }
    (out, n)
}

/// The screen triangle, and whether it faces the viewer (then its corners
/// are stored in the order a, c, b).
fn project(
    corners: [&ClipVertex; 3],
    size: (usize, usize),
    cull: Cull,
    object: usize,
) -> Option<(ScreenTriangle, bool)> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let [a, b, c] = corners.map(|cv| {
        let inv_w = 1.0 / cv.clip.w;
        ScreenVertex {
            x: (cv.clip.x * inv_w + 1.0) * 0.5 * w,
            y: (1.0 - cv.clip.y * inv_w) * 0.5 * h,
            z: cv.clip.z * inv_w * 0.5 + 0.5,
            inv_w,
            world: cv.world,
            normal: cv.normal,
        }
    });
    // The screen's y axis points down, so counter-clockwise (front) faces have negative area.
    let area = edge(&a, &b, c.x, c.y);
    let front = area < 0.0;
    if area.abs() < 1e-9 || (cull == Cull::Back && !front) || (cull == Cull::Front && front) {
        return None;
    }
    let v = if front { [a, c, b] } else { [a, b, c] };

    // Pixel centres sit at +0.5, so only pixels whose centre can be inside count.
    let range = |lo: f32, hi: f32, limit: f32| {
        let first = (lo - 0.5).ceil().max(0.0);
        let end = ((hi - 0.5).floor() + 1.0).clamp(0.0, limit);
        (first as usize, end as usize)
    };
    let (x0, x1) = range(v[0].x.min(v[1].x).min(v[2].x), v[0].x.max(v[1].x).max(v[2].x), w);
    let (y0, y1) = range(v[0].y.min(v[1].y).min(v[2].y), v[0].y.max(v[1].y).max(v[2].y), h);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let edges = [EdgeFn::new(&v[1], &v[2]), EdgeFn::new(&v[2], &v[0]), EdgeFn::new(&v[0], &v[1])];
    Some((ScreenTriangle { v, edges, inv_area: 1.0 / area.abs(), x0, x1, y0, y1, object }, front))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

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
        assert_eq!(list.triangles.len(), 2, "only the face towards the camera");
        assert!(list.triangles.iter().all(|t| t.object == 7));

        list.begin(cam.projection(1.0) * cam.view(), 64, 64, Cull::Off);
        list.add_mesh(&Mesh::cube(1.0), &Mat4::IDENTITY, 0);
        assert_eq!(list.triangles.len(), 12, "with culling off, all 6 faces are kept");
    }

    #[test]
    fn mesh_behind_the_camera_is_dropped() {
        let cam = Camera::new(Vec3::ZERO);
        let mut list = TriangleList::default();
        list.begin(cam.projection(1.0) * cam.view(), 64, 64, Cull::Off);
        list.add_mesh(&Mesh::cube(1.0), &Mat4::translation(Vec3::new(0.0, 0.0, 5.0)), 0);
        assert!(list.triangles.is_empty());
    }

    #[test]
    fn back_faces_are_culled_only_when_asked() {
        let (a, b, c) = (cv(-0.8, -0.8, 0.0), cv(0.8, -0.8, 0.0), cv(0.0, 0.8, 0.0));
        assert_eq!(setup([a, b, c], Cull::Back).len(), 1);
        assert_eq!(setup([a, c, b], Cull::Back).len(), 0);
        assert_eq!(setup([a, c, b], Cull::Off).len(), 1);
        assert_eq!(
            (setup([a, b, c], Cull::Front).len(), setup([a, c, b], Cull::Front).len()),
            (0, 1),
            "the inside only"
        );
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
        for tri in [
            [corner(-0.5, -0.5, 0.0), corner(0.5, -0.5, 0.0), corner(0.0, 0.5, -3.0)],
            [corner(-0.5, -0.5, 0.0), corner(0.0, 0.5, 0.0), corner(0.5, -0.5, 0.0)],
        ] {
            setup_triangle_with_uvs(&tri, (32, 32), Cull::Off, 0, &mut list);
        }
        assert_eq!(
            (list.triangles.len(), list.uvs.len()),
            (3, 3),
            "two from the cut, one whole; one of the two windings swaps corners"
        );
        for (t, uvs) in list.triangles.iter().zip(&list.uvs) {
            for (v, uv) in t.v.iter().zip(uvs) {
                assert!((v.world.x - uv[0]).abs() < 1e-6 && (v.world.y - uv[1]).abs() < 1e-6, "{v:?} {uv:?}");
            }
        }
        // A plain mesh after a textured one keeps the lists side by side.
        list.add_mesh(&Mesh::cube(1.0), &Mat4::IDENTITY, 1);
        assert!(list.triangles.len() > 3);
        assert_eq!(list.uvs.len(), list.triangles.len());
    }
}
