//! See-through objects: an object whose `opacity` is below 1 is drawn after
//! the opaque objects and the sky, into the light buffer before the tone
//! map, blended "over" what is already there: `light * a + under * (1 - a)`
//! with `a` its opacity. Its light is shaded as any surface's, fog
//! included, so fog never stacks up through layers.
//!
//! Order: [`order`] sorts them by `order` (lower first), then by the camera
//! distance to the centre of their box (farthest first; for an orthographic
//! camera the distance along its view), then by object index. Every key is
//! whole and the sort has no ties, so both renderers and every run draw them
//! in the same order. Depth is tested against the opaque objects and not
//! written, so one see-through object never hides another: the later one
//! goes over. A closed mesh ([`Mesh::is_closed`](crate::mesh::Mesh::is_closed))
//! draws its back faces first, lit as seen from inside (the normal turned
//! round), then its front faces; an open one (a grid) only its front faces,
//! like an opaque one. Objects with opacity 0 are not drawn at all. Debug
//! views draw see-through objects like opaque ones.
//!
//! The blend is the card's: the shaded light in float32, `src * a + dst *
//! (1 - a)` per channel with `dst` the float16 already stored, rounded toward
//! zero into float16 ([`half::blend`]). The card's
//! blender may fuse or reorder the two products, so the two renderers can be
//! one float16 step apart there (`tests/gpu.rs` measures it).
//!
//! Particles (`particles`) draw in this pass too: each swarm between the
//! see-through objects by the same keys, its sprites over the light.
//!
//! Limits, on purpose (research report 2026-12-08: no order-independent
//! transparency): see-through objects that cross each other, or a big one
//! around a small one, can sort wrong for part of the picture, and a small
//! camera move can swap two; `order` is the way to fix such a pair.
//!
//! Shadows: `shadow-opacity` (default: its opacity) says how many of the 9
//! cells of a fixed 3x3 pattern in shadow-map texels it covers
//! (`Object::shadow_cells`; 0 casts none, 9 a full one). A caster writes its
//! depth only on those texels. The lookup's filter weighs 4x4 texels as the
//! exact area of a box 3 texels wide, so it averages any pattern that
//! repeats every 3 texels to the same value wherever it lands: inside a
//! shadow the pattern never shows, only a shadow `cells / 9` as dark. (A
//! 4x4 pattern, which the research suggested, left a visible grid under
//! that filter.) The sun's map and the spot tiles both use it, on both
//! renderers.

use super::geometry::{Cull, TriangleList};
use super::lanes::{Vec3x4, F4};
use super::materials::MaterialRow;
use super::shading::{self, ShadeContext};
use super::target::Band;
use super::{half, raster, surface};
use crate::camera::Camera;
use crate::math::{Mat4, Vec3};
use crate::scene::{Layers, Scene};

/// The 3x3 ordered pattern: texel (x, y) is covered by a shadow of `cells`
/// cells when `PATTERN[(y % 3) * 3 + x % 3] < cells` (the same table is in `shaders.hlsl`).
pub const PATTERN: [u8; 9] = [0, 7, 3, 6, 5, 2, 4, 1, 8];

/// Whether a shadow of `cells` cells covers shadow-map texel (`x`, `y`).
#[inline(always)]
pub fn covers(cells: u8, x: usize, y: usize) -> bool {
    PATTERN[(y % 3) * 3 + x % 3] < cells
}

/// One see-through object to draw, with its sort keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Translucent {
    pub index: usize,
    pub order: f32,
    /// From the camera to its box's centre (along the view for an orthographic camera).
    pub distance: f32,
}

/// The see-through objects `camera` draws at `time` (opacity above 0 and
/// below 1, a mesh with triangles, not in a `hide` layer), in drawing
/// order, into `out` (cleared first; kept so a frame allocates nothing).
pub fn order(scene: &Scene, camera: &Camera, time: f32, hide: Layers, out: &mut Vec<Translucent>) {
    out.clear();
    let (eye, along) = (camera.position, camera.parallel());
    for (index, o) in scene.objects.iter().enumerate() {
        if !(o.translucent() && o.opacity > 0.0) || o.layers & hide != 0 || scene.mesh(o.mesh).triangles.is_empty() {
            continue;
        }
        let Some(b) = scene.object_bounds(index, time) else { continue };
        let to: Vec3 = b.center() - eye;
        let distance = match along {
            Some(forward) => to.dot(forward),
            None => to.length(),
        };
        // Plus 0 makes -0 the same key as 0 (`total_cmp` puts it first).
        out.push(Translucent { index, order: o.order + 0.0, distance: distance + 0.0 });
    }
    out.sort_unstable_by(|a, b| {
        a.order.total_cmp(&b.order).then(b.distance.total_cmp(&a.distance)).then(a.index.cmp(&b.index))
    });
}

/// The CPU's see-through pass for one view: its triangles in drawing order
/// and which band each reaches, kept between frames.
pub(crate) struct TranslucentPass {
    list: TriangleList,
    /// Per triangle: it faces away (an inside, drawn first, its normal turned round).
    inside: Vec<bool>,
    /// Per triangle: its object's place in `order`.
    rank: Vec<u32>,
    order: Vec<Translucent>,
    /// The view's particles, drawn between the see-through objects by their rank (`particles`).
    particles: super::particles::Prepared,
}

impl Default for TranslucentPass {
    fn default() -> Self {
        let mut list = TriangleList::default();
        list.with_uvs = true;
        let particles = Default::default();
        TranslucentPass { list, inside: Vec::new(), rank: Vec::new(), order: Vec::new(), particles }
    }
}

impl TranslucentPass {
    /// Lists the see-through triangles `camera` sees through `view_proj` on a
    /// `size` picture split into bands of `rows`, and the particles it sees
    /// between them; false when there are neither.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        scene: &Scene,
        models: &[Mat4],
        (camera, hide): (&Camera, Layers),
        view_proj: Mat4,
        (width, height): (usize, usize),
        (rows, sky): (usize, &super::ambient::SkyLight),
        time: f32,
    ) -> bool {
        order(scene, camera, time, hide, &mut self.order);
        self.list.begin(view_proj, width, height, Cull::Back);
        self.inside.clear();
        self.rank.clear();
        self.particles.prepare(scene, camera, (width, height), time, hide, sky);
        self.particles.rank(&self.order);
        if self.order.is_empty() {
            self.list.sort(height, rows); // no triangles, but bands to look them up in
            return !self.particles.is_empty();
        }
        for (rank, t) in self.order.iter().enumerate() {
            if scene.mesh_closed(scene.objects[t.index].mesh) {
                self.list.set_cull(Cull::Front);
                self.list.add_object(scene, &models[t.index], t.index);
                self.inside.resize(self.list.len(), true);
            }
            self.list.set_cull(Cull::Back);
            self.list.add_object(scene, &models[t.index], t.index);
            self.inside.resize(self.list.len(), false);
            self.rank.resize(self.list.len(), rank as u32);
        }
        self.list.sort(height, rows);
        true
    }

    /// Triangles in the list after [`TranslucentPass::prepare`].
    pub fn triangles(&self) -> usize {
        self.list.len()
    }

    /// Blends `band`'s see-through triangles over its light, in order, each
    /// object's after the particles that draw before it, then the rest of
    /// the particles; how many pixels it shaded. Their light is times `pre`
    /// (the pre-exposure, `Film::pre_scale`), as the light under it is.
    pub fn draw(
        &self,
        band: &mut Band<u64>,
        scene: &Scene,
        rows: &[MaterialRow],
        ctx: &ShadeContext,
        surfaces: &[Option<surface::Surface>],
        pre: F4,
    ) -> usize {
        let (mut shaded, mut next) = (0, 0);
        for (k, t, uvs) in self.list.in_band(band.y0) {
            shaded += super::particles::draw_until(band, &self.particles, &mut next, self.rank[k] as usize);
            let inside = self.inside[k];
            let object = &scene.objects[t.object];
            let (material, row, a) = (&object.material, &rows[t.object], object.opacity);
            // Times -1 is exact: the inside's normal turned round; times 1 changes nothing.
            let turn = F4::splat(if inside { -1.0 } else { 1.0 });
            let put = |p: &mut u64, c: [f32; 3]| *p = half::blend(*p, c, a);
            shaded += match surfaces.get(t.object).and_then(Option::as_ref) {
                None => raster::blend_quads(
                    band,
                    t,
                    |world, normal| {
                        let surf = shading::Surf4::plain(row, surface::albedo4(material, world));
                        each(shading::shade4(ctx, row, world, normal * turn, &surf) * pre)
                    },
                    put,
                ),
                Some(s) => {
                    let corner_uvs = if s.uv { uvs } else { None };
                    raster::blend_textured(
                        band,
                        t,
                        corner_uvs,
                        (
                            |lane: &raster::TexLane| surface::keeps(s, lane),
                            |lanes: &[raster::TexLane; 4]| {
                                let surf = surface::textured4(s, row, lanes, inside);
                                let world = Vec3x4::new(lanes.each_ref().map(|l| l.world));
                                let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                                each(shading::shade4(ctx, row, world, normal * turn, &surf) * pre)
                            },
                        ),
                        put,
                    )
                }
            };
        }
        shaded + super::particles::draw_until(band, &self.particles, &mut next, usize::MAX)
    }
}

/// Four lanes of light as four pixels' red, green and blue.
fn each(c: Vec3x4) -> [[f32; 3]; 4] {
    let (x, y, z) = (c.x.to_array(), c.y.to_array(), c.z.to_array());
    std::array::from_fn(|i| [x[i], y[i], z[i]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    fn glass(scene: &mut Scene, z: f32, opacity: f32) -> usize {
        let cube = scene.add_mesh(Mesh::cube(1.0));
        let mut o = Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 0.0, z);
        o.opacity = opacity;
        scene.add(o)
    }

    fn indices(scene: &Scene, camera: &Camera) -> Vec<usize> {
        let mut out = Vec::new();
        order(scene, camera, 0.0, 0, &mut out);
        out.iter().map(|t| t.index).collect()
    }

    #[test]
    fn farthest_first_then_order_then_index_and_only_the_see_through_ones() {
        let mut scene = Scene::default();
        let near = glass(&mut scene, -2.0, 0.5);
        let far = glass(&mut scene, -8.0, 0.5);
        glass(&mut scene, -5.0, 1.0); // opaque
        glass(&mut scene, -6.0, 0.0); // invisible
        let twin = glass(&mut scene, -8.0, 0.3); // the same distance as `far`
        let camera = Camera::new(Vec3::ZERO);
        assert_eq!(indices(&scene, &camera), [far, twin, near], "back to front; a tie by index");
        scene.objects[far].order = 1.0;
        assert_eq!(indices(&scene, &camera), [twin, near, far], "a higher order draws later, over the rest");
        scene.objects[near].order = -1.0;
        assert_eq!(indices(&scene, &camera), [near, twin, far]);
        scene.objects[twin].layers = 1;
        let mut out = Vec::new();
        order(&scene, &camera, 0.0, 1, &mut out);
        assert_eq!(out.iter().map(|t| t.index).collect::<Vec<_>>(), [near, far], "a hidden layer is left out");
    }

    #[test]
    fn order_minus_zero_is_order_zero() {
        let mut scene = Scene::default();
        let near = glass(&mut scene, -2.0, 0.5);
        let far = glass(&mut scene, -8.0, 0.5);
        scene.objects[far].order = -0.0;
        assert_eq!(indices(&scene, &Camera::new(Vec3::ZERO)), [far, near], "the distance decides");
        scene.objects[far].order = 0.0;
        scene.objects[near].order = -0.0;
        assert_eq!(indices(&scene, &Camera::new(Vec3::ZERO)), [far, near]);
    }

    #[test]
    fn a_debug_view_after_a_lit_one_counts_the_see_through_triangles_once() {
        use crate::render::{RenderSettings, Renderer, View};
        let mut scene = Scene::default();
        glass(&mut scene, -4.0, 0.5);
        let camera = Camera::new(Vec3::ZERO);
        let lit = RenderSettings { view: View::Lit, ..RenderSettings::default() };
        let normals = RenderSettings { view: View::Normals, ..lit };
        let mut fresh = Renderer::with_settings(64, 48, normals);
        let want = fresh.render(&scene, &camera, 0.0).on_screen;
        let mut r = Renderer::with_settings(64, 48, lit);
        assert!(r.render(&scene, &camera, 0.0).on_screen > want, "lit: the cube's inside too");
        r.settings = normals;
        assert_eq!(r.render(&scene, &camera, 0.0).on_screen, want);
    }

    #[test]
    fn the_same_pixels_on_one_thread_and_on_seven() {
        use crate::render::{RenderSettings, Renderer};
        let mut scene = Scene::default();
        for (i, z) in [-3.0, -4.0, -5.0].into_iter().enumerate() {
            let at = glass(&mut scene, z, 0.3 + 0.2 * i as f32);
            scene.objects[at].position.x = 0.3 * i as f32;
        }
        let camera = Camera::new(Vec3::new(0.5, 0.5, 0.0));
        let picture = |threads| {
            let mut r = Renderer::with_settings(96, 64, RenderSettings { threads, ..RenderSettings::default() });
            r.render(&scene, &camera, 0.0);
            (r.pixels().to_vec(), r.light().to_vec())
        };
        assert!(picture(1) == picture(7));
    }

    #[test]
    fn the_same_order_however_the_objects_are_listed_before_sorting() {
        // Many objects at the same few distances and orders: the keys leave no ties.
        let mut scene = Scene::default();
        for i in 0..60 {
            let at = glass(&mut scene, -1.0 - (i % 3) as f32, 0.5);
            scene.objects[at].order = (i % 2) as f32;
        }
        let camera = Camera::new(Vec3::ZERO);
        let first = indices(&scene, &camera);
        // The same objects listed the other way round sort to the same objects.
        let mut reversed = scene.clone();
        reversed.objects.reverse();
        let back: Vec<usize> = indices(&reversed, &camera).iter().map(|&i| 59 - i).collect();
        let same_keys = |i: usize, j: usize| scene.objects[i].order == scene.objects[j].order && i % 3 == j % 3;
        assert!(first.iter().zip(&back).all(|(&a, &b)| same_keys(a, b)), "{first:?} {back:?}");
        let keys: Vec<(f32, f32)> =
            first.iter().map(|&i| (scene.objects[i].order, -scene.objects[i].position.z)).collect();
        assert!(keys.windows(2).all(|w| w[0].0 < w[1].0 || (w[0].0 == w[1].0 && w[0].1 >= w[1].1)), "{keys:?}");
    }

    #[test]
    fn an_orthographic_camera_sorts_by_the_distance_along_its_view() {
        let mut scene = Scene::default();
        let ahead = glass(&mut scene, -10.0, 0.5);
        let mut side = Object::new(scene.objects[ahead].mesh, Material::matte(Vec3::ONE)).at(30.0, 0.0, -4.0);
        side.opacity = 0.5;
        let side = scene.add(side);
        let mut camera = Camera::new(Vec3::ZERO);
        assert_eq!(indices(&scene, &camera), [side, ahead], "perspective: straight-line distance");
        camera.projection = crate::camera::Projection::Orthographic;
        assert_eq!(indices(&scene, &camera), [ahead, side], "orthographic: along the view");
    }

    #[test]
    fn the_pattern_covers_exactly_cells_of_every_three_by_three_block() {
        let mut sorted = PATTERN;
        sorted.sort_unstable();
        assert_eq!(sorted, std::array::from_fn(|i| i as u8), "each rank once");
        for cells in 0..=crate::scene::SHADOW_CELLS {
            for (bx, by) in [(0, 0), (3, 9), (2046, 12)] {
                let n = (0..9).filter(|k| covers(cells, bx + k % 3, by + k / 3)).count();
                assert_eq!(n, cells as usize);
            }
        }
        assert!(covers(1, 0, 0) && !covers(1, 1, 0), "the first cell is the top-left one");
    }

    #[test]
    fn inside_a_lighter_shadow_the_lookup_sees_no_pattern() {
        use crate::render::sun_shadows::SunShadows;
        // A wide caster high over a floor, its shadow a third, two thirds, then all of the sun.
        let cases = [(1.0 / 3.0, 3.0 / 9.0), (2.0 / 3.0, 6.0 / 9.0), (0.5, 5.0 / 9.0), (1.0, 1.0)];
        // The 3x3 box, and zones whose filter is widened for a softer edge.
        for ((amount, want), softness) in cases.into_iter().flat_map(|c| [(c, 0.0), (c, 0.6)]) {
            let mut scene = Scene::default();
            scene.env.sun_dir = Vec3::new(0.0, 1.0, 0.05).normalize();
            (scene.env.shadow_resolution, scene.env.shadow_softness) = (256, softness);
            let cube = scene.add_mesh(Mesh::cube(1.0));
            let mut roof = Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 4.0, 0.0).scaled(12.0, 0.2, 12.0);
            roof.shadow_opacity = amount;
            scene.add(roof);
            let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
            let mut sun = SunShadows::default();
            let camera = Camera::new(Vec3::new(0.0, 2.0, 4.0)).looking_at(Vec3::new(0.0, 0.0, -1.0));
            sun.build(&scene, &models, (&camera, 1.0), 0.0, 3);
            assert_eq!(sun.zones().cascades[0].widen > 0.0, softness > 0.0, "{:?}", sun.zones().cascades[0]);
            // Every spot under the middle of the roof, at many sub-texel offsets, is as dark.
            for i in 0..40 {
                let p = Vec3::new(-2.0 + i as f32 * 0.1013, 0.0, 1.0 - i as f32 * 0.0471);
                let lit = sun.sample(p, Vec3::UP);
                assert!((lit - (1.0 - want as f32)).abs() < 1e-5, "{amount} {softness}: {lit} at {p:?}");
            }
        }
    }
}
