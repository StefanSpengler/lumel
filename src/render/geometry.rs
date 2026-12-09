//! Geometry stage, once per frame and pass (camera view or sun view): moves
//! each mesh into place (vertex stage), then sets up its triangles (`setup`:
//! drops the ones off screen, cuts away the part behind the camera, drops
//! back faces, projects the rest to pixel coordinates). The pixel stage
//! (`raster`) only reads the finished [`TriangleList`]. An object whose
//! mesh box lies wholly beyond one side of the view (`setup::box_outside_view`,
//! with room for rounding) is left out first: setup would drop each of its
//! triangles anyway, so the list comes out the same bits.
//!
//! With more than one thread, [`TriangleList::add_where`] cuts the draw
//! order into runs of whole objects of about the same number of triangles,
//! sets each run up on its own task into a part of its own, and keeps the
//! parts in draw order. Nothing is copied to join them: passes walk the parts
//! in order ([`TriangleList::in_band`]), so they see the triangles exactly as
//! one thread makes them, whatever the thread count. [`TriangleList::sort`]
//! sorts each part's triangles into bands (`Bins`), also in parallel.
//!
//! Files: `geometry/setup.rs` (one triangle: clip, cull, project),
//! `geometry/tests.rs`.

mod setup;
#[cfg(test)]
mod tests;

pub use setup::{setup_triangle, ClipVertex, Cull};

use super::gbuffer::Before;
use super::parallel;
use super::raster::{CutCorners, DepthTriangle, ScreenTriangle};
use super::target::Bins;
use crate::math::{Aabb, Mat4, Vec3, Vec4};
use crate::mesh::Mesh;
use crate::scene::{Object, Scene};
use std::ops::Range;
use std::sync::Arc;

/// An object's model matrix the frame before and its posed vertices then
/// (`None`: the same as now), in the motion view.
type Was<'a> = Option<(&'a Mat4, Option<&'a [Vec3]>)>;

/// Fewest triangles worth a task of their own in [`TriangleList::add_where`].
const MIN_RUN: usize = 4096;
/// Runs per thread: more balance the load better, each costs a task.
const RUNS_PER_THREAD: usize = 4;

/// How a pass sets up its triangles.
#[derive(Clone, Copy)]
struct Setup<'a> {
    view_proj: Mat4,
    size: (usize, usize),
    cull: Cull,
    with_uvs: bool,
    depth_only: bool,
    grid: Option<[f32; 2]>,
    before: Option<&'a Before>,
}

/// Objects a task tests against the view in [`Setup::seen`].
const SEEN_CHUNK: usize = 1024;

impl Setup<'_> {
    /// Whether object `index` placed by `model` may make a triangle: a
    /// mesh wholly off screen makes none, so its vertices are skipped too.
    /// The sun's grid drops triangles by its own rule (`setup::setup_grid`).
    fn sees(&self, scene: &Scene, model: &Mat4, index: usize) -> bool {
        let off = |b: Aabb| setup::box_outside_view(&b, &(self.view_proj * *model));
        self.grid.is_some() || !scene.mesh_box(scene.objects[index].mesh).is_some_and(off)
    }

    /// The objects of `picked` that [`Setup::sees`], in the same order, tested on `threads` threads.
    fn seen(&self, scene: &Scene, models: &[Mat4], picked: Vec<usize>, threads: usize) -> Vec<usize> {
        let sees = |&i: &usize| self.sees(scene, &models[i], i);
        if self.grid.is_some() || threads == 1 || picked.len() < 2 * SEEN_CHUNK {
            return picked.into_iter().filter(sees).collect();
        }
        let chunks: Vec<&[usize]> = picked.chunks(SEEN_CHUNK).collect();
        parallel::run_each(chunks, threads, |c| c.iter().copied().filter(sees).collect::<Vec<_>>()).concat()
    }
}

/// One run of the pass's triangles in draw order, made by one task.
#[derive(Default)]
struct Part {
    triangles: Vec<ScreenTriangle>,
    /// As `TriangleList::uvs` describes, for this part's triangles.
    uvs: Vec<[[f32; 2]; 3]>,
    /// Its triangles instead of `triangles` when only depth is drawn.
    depth: Vec<DepthTriangle>,
    /// A cutout caster's corners per `depth` triangle: empty until the
    /// part's first cutout triangle, then one each (default for the rest).
    cuts: Vec<CutCorners>,
    bins: Bins,
    /// Reused per mesh to avoid allocating every frame.
    scratch: Vec<ClipVertex>,
    /// The one or two triangles one setup made, on their way into `depth`.
    held: Vec<ScreenTriangle>,
    /// The list index of its first triangle.
    first: usize,
}

/// Screen triangles for one pass, in draw order. Call [`TriangleList::begin`] first.
pub struct TriangleList {
    /// Keep UVs (the camera's pass; the shadow pass has no use for them):
    /// a part's UVs stay empty until its first triangle of a mesh with UVs
    /// whose object shows an image, then there is one per triangle (zeros
    /// for the rest), in the order of `ScreenTriangle::v`.
    pub with_uvs: bool,
    /// Only depth is drawn (shadow maps): the vertex stage works out clip
    /// positions only, and triangles are kept as slim [`DepthTriangle`]s
    /// ([`TriangleList::in_band_depth`]). Depth and coverage come out the
    /// same bits either way.
    pub depth_only: bool,
    /// Depth only, on the sun's grid (`setup::setup_grid`): the matrix gives
    /// texels from the grid's anchor, and this moves them onto the map.
    pub grid: Option<[f32; 2]>,
    /// Threads [`TriangleList::add_where`] and [`TriangleList::sort`] use.
    pub threads: usize,
    /// The motion view: each vertex carries where it was the frame before
    /// in place of its normal (`gbuffer`), from these placements and shapes.
    pub before: Option<Arc<Before>>,
    view_proj: Mat4,
    size: (usize, usize),
    cull: Cull,
    parts: Vec<Part>,
    /// Parts in use; single adds go to the last.
    used: usize,
}

impl Default for TriangleList {
    fn default() -> Self {
        let (view_proj, size, cull) = (Mat4::IDENTITY, (0, 0), Cull::Back);
        let parts = Vec::new();
        let (with_uvs, depth_only, grid) = (false, false, None);
        TriangleList { with_uvs, depth_only, grid, threads: 1, before: None, view_proj, size, cull, parts, used: 0 }
    }
}

impl TriangleList {
    /// Clears the list for a new pass seen through `view_proj` onto a `width` x `height` image.
    pub fn begin(&mut self, view_proj: Mat4, width: usize, height: usize, cull: Cull) {
        (self.view_proj, self.size, self.cull) = (view_proj, (width, height), cull);
        self.used = 1;
        if self.parts.is_empty() {
            self.parts.push(Part::default());
        }
        self.parts[0].clear(0);
    }

    /// Which triangles the next meshes added keep (`begin` sets it first).
    pub fn set_cull(&mut self, cull: Cull) {
        self.cull = cull;
    }

    fn setup<'a>(&self, before: Option<&'a Before>) -> Setup<'a> {
        debug_assert!(self.used > 0 && self.size.0 > 0 && self.size.1 > 0, "call begin() before adding meshes");
        let (with_uvs, depth_only, grid) = (self.with_uvs, self.depth_only || self.grid.is_some(), self.grid);
        Setup { view_proj: self.view_proj, size: self.size, cull: self.cull, with_uvs, depth_only, grid, before }
    }

    /// Adds object `index` of `scene` placed by `model`, with its UVs if it shows an image by them.
    pub fn add_object(&mut self, scene: &Scene, model: &Mat4, index: usize) {
        let before = self.before.clone();
        let setup = self.setup(before.as_deref());
        if setup.sees(scene, model, index) {
            self.parts[self.used - 1].add_object(&setup, scene, model, index);
        }
    }

    /// Adds `mesh` placed by `model`. `object` (an index into `Scene::objects`)
    /// is stored on each triangle so the pixel stage can find its material.
    #[cfg(test)]
    pub fn add_mesh(&mut self, mesh: &Mesh, model: &Mat4, object: usize) {
        let setup = self.setup(None);
        self.parts[self.used - 1].add_mesh(&setup, mesh, model, object, None);
    }

    /// Adds every object of `scene` that `include` accepts. `models` holds each
    /// object's model matrix, in `scene.objects` order.
    pub fn add_scene(&mut self, scene: &Scene, models: &[Mat4], include: impl Fn(&Object) -> bool) {
        self.add_where(scene, models, |index| include(&scene.objects[index]));
    }

    /// [`TriangleList::add_scene`] for the objects whose index `include`
    /// accepts, in runs on `threads` threads (see the module doc).
    pub fn add_where(&mut self, scene: &Scene, models: &[Mat4], include: impl Fn(usize) -> bool) {
        assert_eq!(models.len(), scene.objects.len(), "need one model matrix per object");
        // The card's order: on equal depths the first drawn wins on both.
        let picked: Vec<usize> = scene.draw_order().into_iter().filter(|&i| include(i)).collect();
        let before = self.before.clone();
        let setup = self.setup(before.as_deref());
        // Left out before the work is cut into runs, so the runs stay even.
        let picked = setup.seen(scene, models, picked, self.threads.max(1));
        let count = |i: usize| scene.mesh(scene.objects[i].mesh).triangles.len();
        let runs = runs(&picked, count, self.threads.max(1));
        if runs.len() < 2 {
            for &i in &picked {
                self.parts[self.used - 1].add_object(&setup, scene, &models[i], i);
            }
            return;
        }
        let from = self.used;
        self.used += runs.len();
        self.parts.resize_with(self.parts.len().max(self.used), Part::default);
        let jobs: Vec<_> = self.parts[from..self.used].iter_mut().zip(runs).collect();
        parallel::run_each(jobs, self.threads, |(part, run)| {
            part.clear(0);
            for &i in &picked[run] {
                part.add_object(&setup, scene, &models[i], i);
            }
        });
        let mut first = self.parts[from - 1].first + self.parts[from - 1].len();
        for part in &mut self.parts[from..self.used] {
            part.first = first;
            first += part.len();
        }
    }

    /// How many triangles the list holds.
    pub fn len(&self) -> usize {
        self.parts[..self.used].last().map_or(0, |p| p.first + p.len())
    }

    /// Every triangle, in draw order.
    pub fn iter(&self) -> impl Iterator<Item = &ScreenTriangle> {
        self.parts[..self.used].iter().flat_map(|p| &p.triangles)
    }

    /// Every triangle, in draw order, with its corner UVs if its part keeps any.
    pub fn iter_with_uvs(&self) -> impl Iterator<Item = (&ScreenTriangle, Option<&[[f32; 2]; 3]>)> {
        self.parts[..self.used].iter().flat_map(|p| p.triangles.iter().enumerate().map(|(i, t)| (t, p.uvs.get(i))))
    }

    /// Sorts the triangles into bands of `rows` rows of an image `height` rows tall.
    pub fn sort(&mut self, height: usize, rows: usize) {
        let parts: Vec<&mut Part> = self.parts[..self.used].iter_mut().collect();
        parallel::run_each(parts, self.threads.max(1), |p| match p.depth.is_empty() {
            true => p.bins.sort(&p.triangles, height, rows),
            false => p.bins.sort(&p.depth, height, rows),
        });
    }

    /// [`TriangleList::in_band`] for a depth-only list: each triangle, and
    /// its corners for the alpha test if its part holds a cutout caster.
    pub fn in_band_depth(&self, y0: usize) -> impl Iterator<Item = (&DepthTriangle, Option<&CutCorners>)> {
        self.parts[..self.used]
            .iter()
            .flat_map(move |p| p.bins.of_row(y0).iter().map(move |&i| (&p.depth[i as usize], p.cuts.get(i as usize))))
    }

    /// The triangles that may reach the band starting at row `y0`, in draw
    /// order (after [`TriangleList::sort`]): each one's list index and its
    /// corner UVs if its part keeps any.
    pub fn in_band(&self, y0: usize) -> impl Iterator<Item = (usize, &ScreenTriangle, Option<&[[f32; 2]; 3]>)> {
        self.parts[..self.used].iter().flat_map(move |p| {
            p.bins
                .of_row(y0)
                .iter()
                .map(move |&i| (p.first + i as usize, &p.triangles[i as usize], p.uvs.get(i as usize)))
        })
    }
}

/// The draw order `picked` cut into runs of whole objects of about the same
/// number of triangles (`count` per object) for `threads` threads; one run
/// when the work is too small to split.
fn runs(picked: &[usize], count: impl Fn(usize) -> usize, threads: usize) -> Vec<Range<usize>> {
    let total: usize = picked.iter().map(|&i| count(i)).sum();
    if threads == 1 || total < 2 * MIN_RUN {
        let all = 0..picked.len();
        return vec![all];
    }
    let goal = total.div_ceil(threads * RUNS_PER_THREAD).max(MIN_RUN);
    let (mut runs, mut start, mut sum) = (Vec::new(), 0, 0);
    for (k, &i) in picked.iter().enumerate() {
        sum += count(i);
        if sum >= goal {
            runs.push(start..k + 1);
            (start, sum) = (k + 1, 0);
        }
    }
    if start < picked.len() {
        runs.push(start..picked.len());
    }
    runs
}

impl Part {
    /// Empties it, its first triangle to be list index `first`.
    fn clear(&mut self, first: usize) {
        self.triangles.clear();
        self.uvs.clear();
        self.depth.clear();
        self.cuts.clear();
        self.first = first;
    }

    fn len(&self) -> usize {
        self.triangles.len() + self.depth.len()
    }

    fn add_object(&mut self, setup: &Setup, scene: &Scene, model: &Mat4, index: usize) {
        let (object, mesh) = (&scene.objects[index], scene.mesh(scene.objects[index].mesh));
        // The motion view: where it was the frame before (`gbuffer::Before`).
        let before = setup.before.map(|b| {
            let shape = b.vertices.get(object.mesh.index()).and_then(Option::as_deref);
            (b.models.get(index).unwrap_or(model), shape.filter(|s| s.len() == mesh.vertices.len()))
        });
        if setup.depth_only && object.material.cutout().is_some() {
            self.add_cut_mesh(setup, mesh, model, index, object.scale);
        } else if setup.with_uvs && object.material.is_textured() && mesh.has_uvs() {
            self.add_mesh_with_uvs(setup, mesh, model, index, before);
        } else {
            self.add_mesh(setup, mesh, model, index, before);
        }
    }

    fn add_mesh_with_uvs(&mut self, setup: &Setup, mesh: &Mesh, model: &Mat4, object: usize, before: Was) {
        self.uvs.resize(self.triangles.len(), [[0.0; 2]; 3]);
        self.fill_scratch(setup, mesh, model, before);
        for t in &mesh.triangles {
            let corners = t.map(|i| (self.scratch[i as usize], mesh.uvs[i as usize]));
            let out = (&mut self.triangles, &mut self.uvs);
            setup::setup_triangle_with_uvs(&corners, setup.size, setup.cull, object, out);
        }
    }

    fn add_mesh(&mut self, setup: &Setup, mesh: &Mesh, model: &Mat4, object: usize, before: Was) {
        self.fill_scratch(setup, mesh, model, before);
        if setup.depth_only {
            for t in &mesh.triangles {
                let corners = t.map(|i| self.scratch[i as usize]);
                match setup.grid {
                    Some(offset) => setup::setup_grid(&corners, setup.size, offset, object, &mut self.held),
                    None => setup_triangle(&corners, setup.size, setup.cull, object, &mut self.held),
                }
                self.depth.extend(self.held.iter().map(DepthTriangle::from));
                self.held.clear();
            }
            if !self.cuts.is_empty() {
                self.cuts.resize(self.depth.len(), CutCorners::default());
            }
            return;
        }
        for t in &mesh.triangles {
            let corners = t.map(|i| self.scratch[i as usize]);
            setup_triangle(&corners, setup.size, setup.cull, object, &mut self.triangles);
        }
        if !self.uvs.is_empty() {
            self.uvs.resize(self.triangles.len(), [[0.0; 2]; 3]);
        }
    }

    /// A cutout caster in a depth-only pass: its triangles as any, and each
    /// one's corners for the alpha test (`CutCorners`). Each vertex carries
    /// its image place (its UV, or its position times the object's `scale`)
    /// and its normal in the object's frame where the others carry world
    /// ones, so clipping and corner order keep them, as `vs_shadow_cut` does.
    fn add_cut_mesh(&mut self, setup: &Setup, mesh: &Mesh, model: &Mat4, object: usize, scale: Vec3) {
        let mvp = setup.view_proj * *model;
        let size = Vec3::new(scale.x.abs(), scale.y.abs(), scale.z.abs());
        let across = Vec3::new(size.y * size.z, size.x * size.z, size.x * size.y);
        let uv = mesh.has_uvs();
        self.scratch.clear();
        self.scratch.extend(mesh.vertices.iter().enumerate().map(|(i, v)| ClipVertex {
            clip: mvp.transform(Vec4::point(v.pos)),
            world: if uv { Vec3::new(mesh.uvs[i][0], mesh.uvs[i][1], 0.0) } else { v.pos * size },
            normal: v.normal * across,
        }));
        self.cuts.resize(self.depth.len(), CutCorners::default());
        for t in &mesh.triangles {
            let corners = t.map(|i| self.scratch[i as usize]);
            match setup.grid {
                Some(offset) => setup::setup_grid(&corners, setup.size, offset, object, &mut self.held),
                None => setup_triangle(&corners, setup.size, setup.cull, object, &mut self.held),
            }
            self.depth.extend(self.held.iter().map(DepthTriangle::from));
            self.cuts.extend(self.held.iter().map(CutCorners::from));
            self.held.clear();
        }
    }

    fn fill_scratch(&mut self, setup: &Setup, mesh: &Mesh, model: &Mat4, before: Was) {
        let mvp = setup.view_proj * *model;
        self.scratch.clear();
        if setup.depth_only {
            let (world, normal) = (Vec3::ZERO, Vec3::ZERO);
            let clip = |v: &crate::mesh::Vertex| ClipVertex { clip: mvp.transform(Vec4::point(v.pos)), world, normal };
            self.scratch.extend(mesh.vertices.iter().map(clip));
            return;
        }
        if let Some((then, shape)) = before {
            // Where each vertex was the frame before, in the normal's place.
            self.scratch.extend(mesh.vertices.iter().enumerate().map(|(i, v)| ClipVertex {
                clip: mvp.transform(Vec4::point(v.pos)),
                world: model.transform_point(v.pos),
                normal: then.transform_point(shape.map_or(v.pos, |s| s[i])),
            }));
            return;
        }
        let normal_matrix = model.normal_matrix();
        self.scratch.extend(mesh.vertices.iter().map(|v| ClipVertex {
            clip: mvp.transform(Vec4::point(v.pos)),
            world: model.transform_point(v.pos),
            normal: normal_matrix.mul_vec(v.normal),
        }));
    }
}
