//! Triangle setup, one triangle at a time: drops it when it is off screen,
//! cuts away the part behind the camera (near plane), drops back faces and
//! projects the rest to pixel coordinates as [`ScreenTriangle`]s; the sun's
//! zones go through [`setup_grid`] instead (snapped to its fixed grid).

use crate::math::{Aabb, Mat4, Vec3, Vec4};
use crate::render::raster::{edge, EdgeFn, ScreenTriangle, ScreenVertex};
use crate::render::sun_grid::snap;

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

/// [`setup_triangle`] for corners with UVs: the UVs are cut at the near
/// plane like the rest and stored in `uvs` in the corners' final order.
pub(super) fn setup_triangle_with_uvs(
    tri: &[(ClipVertex, [f32; 2]); 3],
    size: (usize, usize),
    cull: Cull,
    object: usize,
    (triangles, uvs): (&mut Vec<ScreenTriangle>, &mut Vec<[[f32; 2]; 3]>),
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
            uvs.push(if front { [uv[0], uv[2], uv[1]] } else { uv });
            triangles.push(t);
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

/// True if box `b`, placed by `mvp`, lies wholly beyond one side of the
/// view volume by more than rounding can move a point: then
/// [`outside_view`] drops every triangle of a mesh inside it, so skipping
/// the mesh changes nothing. A corner's clip position is the same blend of
/// the matrix rows as any point inside the box; the margin (ten times the
/// float error of those sums) covers the rounding of both.
pub(super) fn box_outside_view(b: &Aabb, mvp: &Mat4) -> bool {
    let corners = b.corners().map(|c| mvp.transform(Vec4::point(c)));
    let reach =
        [b.min.x.abs().max(b.max.x.abs()), b.min.y.abs().max(b.max.y.abs()), b.min.z.abs().max(b.max.z.abs()), 1.0];
    let size = |row: &[f32; 4]| -> f32 { row.iter().zip(reach).map(|(m, r)| m.abs() * r).sum() };
    let m = &mvp.m;
    let w_size = size(&m[3]);
    (0..3).any(|axis| {
        let margin = 1e-5 * (size(&m[axis]) + w_size);
        let at = |p: &Vec4| [p.x, p.y, p.z][axis];
        corners.iter().all(|p| at(p) - p.w > margin) || corners.iter().all(|p| -at(p) - p.w > margin)
    })
}

/// Cuts the triangle against the near plane (keeps z >= -w). Returns a polygon
/// with 0, 3 or 4 corners (the count is the second value).
pub(super) fn clip_near(tri: &[ClipVertex; 3]) -> ([ClipVertex; 4], usize) {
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

/// [`setup_triangle`] on the sun's grid (`render::sun_grid`), for shadow
/// maps: the corners come as texels from the grid's anchor and depth 0 to
/// 1; each is snapped to 1/256 of a texel and moved by `offset` (whole
/// texels), so the triangle covers the same texels with the same depths
/// wherever the map lies. Nothing is cut: the fill leaves texels outside depth 0 to 1.
pub fn setup_grid(
    tri: &[ClipVertex; 3],
    size: (usize, usize),
    offset: [f32; 2],
    object: usize,
    out: &mut Vec<ScreenTriangle>,
) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let v = tri.map(|c| {
        let (x, y) = (snap(c.clip.x) - offset[0], snap(c.clip.y) - offset[1]);
        ScreenVertex { x, y, z: c.clip.z, inv_w: 1.0, world: c.world, normal: c.normal }
    });
    let all = |test: &dyn Fn(&ScreenVertex) -> bool| v.iter().all(test);
    if all(&|p| p.x < 0.0) || all(&|p| p.x > w) || all(&|p| p.y < 0.0) || all(&|p| p.y > h) {
        return;
    }
    if all(&|p| p.z < 0.0) || all(&|p| p.z > 1.0) {
        return;
    }
    if let Some((t, _)) = make(v, size, Cull::Off, object) {
        out.push(t);
    }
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
    let v = corners.map(|cv| {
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
    make(v, size, cull, object)
}

/// The screen triangle with corners `v` (pixels), as [`project`] gives it.
fn make(v: [ScreenVertex; 3], size: (usize, usize), cull: Cull, object: usize) -> Option<(ScreenTriangle, bool)> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let [a, b, c] = v;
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
