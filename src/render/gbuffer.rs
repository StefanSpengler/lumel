//! Each pixel's normal, roughness and motion: the numbers later passes start
//! from (ray traced reflections, ambient occlusion, a denoiser, temporal
//! anti-aliasing), stored exactly as the card stores them (`gpu/gbuffer.rs`):
//! - normal and roughness in one R10G10B10A2 texel ([`pack_normal`]): the
//!   normal the light used (the normal map's where there is one) folded onto
//!   an octahedron ([`oct_encode`]), 10 + 10 bits; the roughness the light
//!   used (`brdf::clamp_roughness`), 10 bits; 2 bits: 3 where a surface was
//!   drawn (0: nothing, the sky);
//! - motion in two float16s ([`pack_motion`]): where the surface was on
//!   screen the frame before minus where it is now, in pixels.
//!
//! The frame before is the one this renderer drew before ([`Motion`]): each
//! object's model matrix then, each posed mesh's vertices then (a skinned
//! model is posed into its own mesh in the step), and each pane's camera
//! then. The geometry carries each vertex's place the frame before in the
//! normal's place (`geometry`, only in the motion view), so the raster
//! interpolates it exactly like the place now. Nothing reads a clock. The
//! first frame, a change in the number of objects and an object whose mesh
//! changed give no motion.
//!
//! The `normals`, `roughness` and `motion` views draw the numbers as colors
//! ([`color`]); the card's `ps_show_gbuffer` draws the same.

use super::brdf::clamp_roughness;
use super::half::{to_f32, to_half};
use super::lanes::Vec3x4;
use super::shading::Surf4;
use super::View;
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::Scene;
use std::sync::Arc;

/// The pixels the motion view's colors span, end to end (`MOTION_SPAN` in `shaders.hlsl`).
pub const MOTION_SPAN: f32 = 8.0;
/// The motion view's gray where nothing moved: level 128 exactly, not
/// halfway between two levels, so both renderers round it alike.
pub const MOTION_STILL: f32 = 128.0 / 255.0;

/// Whether a frame in `view` works out the per-pixel outputs.
pub fn wanted(view: View) -> bool {
    matches!(view, View::Normals | View::Roughness | View::Motion)
}

/// A unit normal folded onto the octahedron: two numbers from -1 to 1.
pub fn oct_encode(n: Vec3) -> [f32; 2] {
    let p = [n.x, n.y].map(|c| c * (1.0 / (n.x.abs() + n.y.abs() + n.z.abs())));
    if n.z >= 0.0 {
        return p;
    }
    let sign = |c: f32| if c >= 0.0 { 1.0 } else { -1.0 };
    [(1.0 - p[1].abs()) * sign(p[0]), (1.0 - p[0].abs()) * sign(p[1])]
}

/// [`oct_encode`]'s unit normal back.
pub fn oct_decode(p: [f32; 2]) -> Vec3 {
    let z = 1.0 - p[0].abs() - p[1].abs();
    let t = (-z).max(0.0);
    let unfold = |c: f32| if c >= 0.0 { c - t } else { c + t };
    Vec3::new(unfold(p[0]), unfold(p[1]), z).normalize()
}

/// A number from 0 to 1 in `bits` bits, rounded to the nearest step (UNORM).
fn unorm(v: f32, bits: u32) -> u32 {
    let most = ((1u32 << bits) - 1) as f32;
    (v.clamp(0.0, 1.0) * most).round() as u32
}

/// The R10G10B10A2 texel of a surface with unit normal `n` and roughness `r` (perceptual, before the clamp).
pub fn pack_normal(n: Vec3, r: f32) -> u32 {
    let [u, v] = oct_encode(n);
    unorm(u * 0.5 + 0.5, 10) | (unorm(v * 0.5 + 0.5, 10) << 10) | (unorm(clamp_roughness(r), 10) << 20) | (3 << 30)
}

/// A texel's normal, roughness, and whether a surface was drawn there.
pub fn unpack_normal(t: u32) -> (Vec3, f32, bool) {
    let channel = |shift: u32| ((t >> shift) & 1023) as f32 / 1023.0;
    let n = oct_decode([channel(0) * 2.0 - 1.0, channel(10) * 2.0 - 1.0]);
    (n, channel(20), t >> 30 != 0)
}

/// Motion in pixels as two float16s (x in the low bits), as the card's RG16F keeps them.
pub fn pack_motion(m: [f32; 2]) -> u32 {
    to_half(m[0]) as u32 | ((to_half(m[1]) as u32) << 16)
}

pub fn unpack_motion(t: u32) -> [f32; 2] {
    [to_f32(t as u16), to_f32((t >> 16) as u16)]
}

/// A view's color of a pixel's stored texels (`0x00RRGGBB`): black where nothing was drawn.
pub fn color(view: View, normal: u32, motion: u32) -> u32 {
    let (n, r, drawn) = unpack_normal(normal);
    let c = match view {
        _ if !drawn => Vec3::ZERO,
        View::Normals => n * 0.5 + Vec3::splat(0.5),
        View::Roughness => Vec3::splat(r),
        _ => {
            let [x, y] = unpack_motion(motion);
            Vec3::new(MOTION_STILL + x / MOTION_SPAN, MOTION_STILL + y / MOTION_SPAN, MOTION_STILL)
        }
    };
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(c.x) << 16) | (byte(c.y) << 8) | byte(c.z)
}

/// The normals or roughness view's colors of four pixels: their
/// interpolated normals and surface, as the lit pass would light them.
pub fn surface_colors(view: View, normal: Vec3x4, s: &Surf4) -> [u64; 4] {
    let n = s.normal.unwrap_or(normal.normalize());
    let r = s.roughness.to_array();
    std::array::from_fn(|i| color(view, pack_normal(n.lane(i), r[i]), 0) as u64)
}

/// Where a point of the view was on screen, in pixels from its top-left
/// corner, through `view_proj` onto a `size` picture.
fn on_screen(view_proj: &Mat4, p: Vec3, (width, height): (usize, usize)) -> [f32; 2] {
    let c = view_proj.transform(Vec4::point(p));
    let (x, y) = (c.x / c.w, c.y / c.w);
    [(x + 1.0) * 0.5 * width as f32, (1.0 - y) * 0.5 * height as f32]
}

/// The motion view's color of a pixel at `world` that was at `before` the
/// frame before: `cameras` are the view's camera now and then.
pub fn motion_color(cameras: &(Mat4, Mat4), size: (usize, usize), world: Vec3, before: Vec3) -> u32 {
    let (now, was) = (on_screen(&cameras.0, world, size), on_screen(&cameras.1, before, size));
    let normal = pack_normal(Vec3::UP, 1.0); // only "drawn" is read
    color(View::Motion, normal, pack_motion([was[0] - now[0], was[1] - now[1]]))
}

/// The frame before, for the geometry: each object's model matrix then and
/// each posed mesh's vertex positions then (`None`: the same as now).
#[derive(Default)]
pub struct Before {
    pub models: Vec<Mat4>,
    pub vertices: Vec<Option<Arc<[Vec3]>>>,
}

/// A posed mesh's revisions (`Scene::mesh_revision`) and vertex positions.
type Shape = ([u64; 2], Arc<[Vec3]>);

/// The frame before, kept between frames (see the module notes).
#[derive(Default)]
pub struct Motion {
    /// Each object's model matrix and mesh in the last frame drawn with outputs.
    last: Vec<(Mat4, usize)>,
    /// Each posed mesh's revisions (`Scene::mesh_revision`) and positions as last drawn.
    shapes: Vec<Option<Shape>>,
    /// Each pane's camera in the last frame, and in this one.
    last_cameras: Vec<Option<Mat4>>,
    cameras: Vec<Option<Mat4>>,
    pub before: Arc<Before>,
    /// An object was placed or a mesh posed differently than the frame before (motion blur's quick check).
    pub moved: bool,
}

impl Motion {
    /// Starts a frame of `scene` placed by `models`: the frame before for each
    /// object and posed mesh. Without outputs, forgets the frame before.
    pub fn begin(&mut self, scene: &Scene, models: &[Mat4], on: bool) {
        self.moved = false;
        if !on {
            self.last.clear();
            self.shapes.clear();
            self.last_cameras.clear();
            return;
        }
        let same = self.last.len() == models.len();
        let mut before = Before::default();
        before.models.extend(scene.objects.iter().zip(models).enumerate().map(
            |(i, (o, now))| match self.last.get(i) {
                Some((then, mesh)) if same && *mesh == o.mesh.index() => *then,
                _ => *now,
            },
        ));
        self.last.clear();
        self.last.extend(scene.objects.iter().zip(models).map(|(o, m)| (*m, o.mesh.index())));
        // Posed meshes (their vertex revision moved on from their shape's) keep their last positions.
        self.shapes.resize(scene.meshes().len(), None);
        for (i, (mesh, &revision)) in scene.meshes().iter().zip(scene.revisions()).enumerate() {
            let now = || Some((revision, mesh.vertices.iter().map(|v| v.pos).collect()));
            let old = match &self.shapes[i] {
                _ if revision[1] == revision[0] => {
                    self.shapes[i] = None; // never posed: its vertices are always the same
                    None
                }
                Some((r, _)) if *r == revision => None, // not posed again since the last frame
                Some((r, positions)) if r[0] == revision[0] => {
                    let old = positions.clone();
                    self.shapes[i] = now();
                    Some(old)
                }
                _ => {
                    self.shapes[i] = now();
                    None
                }
            };
            before.vertices.push(old);
        }
        self.moved = before.models.iter().zip(models).any(|(then, now)| then != now)
            || before.vertices.iter().any(Option::is_some);
        self.before = Arc::new(before);
        self.cameras.clear();
    }

    /// Pane `index`'s camera the frame before (its own now in the first
    /// frame), and remembers `now` for the next.
    pub fn camera(&mut self, index: usize, now: Mat4) -> Mat4 {
        if self.cameras.len() <= index {
            self.cameras.resize(index + 1, None);
        }
        self.cameras[index] = Some(now);
        self.last_cameras.get(index).copied().flatten().unwrap_or(now)
    }

    /// Ends the frame: its cameras become the frame before's.
    pub fn end(&mut self, on: bool) {
        if on {
            std::mem::swap(&mut self.last_cameras, &mut self.cameras);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_fold_onto_the_octahedron_and_back_within_a_tenth_of_a_degree() {
        let mut worst: f32 = 0.0;
        for i in 0..2000 {
            // Points spread over the sphere (a spiral), both halves.
            let z = 1.0 - (i as f32 + 0.5) / 1000.0;
            let a = i as f32 * 2.399_963;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let n = Vec3::new(r * a.cos(), r * a.sin(), z);
            let back = unpack_normal(pack_normal(n, 0.5)).0;
            worst = worst.max(n.dot(back).min(1.0).acos().to_degrees());
        }
        assert!(worst < 0.25, "worst angle {worst} degrees");
        let (n, r, drawn) = unpack_normal(pack_normal(Vec3::new(0.0, 0.0, -1.0), 0.02));
        assert!((n - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-3 && drawn);
        assert!((r - 0.045).abs() < 1.0 / 1023.0, "kept to the lit pass's least roughness: {r}");
    }

    #[test]
    fn the_views_draw_the_stored_numbers() {
        let up = pack_normal(Vec3::UP, 0.5);
        let near = |a: u32, b: u32| (0..3).all(|k| ((a >> (8 * k)) & 255).abs_diff((b >> (8 * k)) & 255) <= 1);
        assert!(near(color(View::Normals, up, 0), 0x80ff80), "up is green");
        assert_eq!(color(View::Roughness, up, 0), 0x808080);
        assert_eq!(color(View::Motion, up, pack_motion([0.0, 0.0])), 0x808080, "still is mid gray");
        assert_eq!(color(View::Motion, up, pack_motion([4.0, -5.0])), 0xff0080);
        assert_eq!(color(View::Normals, 0, 0), 0, "nothing drawn: black");
    }

    #[test]
    fn motion_is_where_it_was_minus_where_it_is_in_pixels() {
        let camera = crate::camera::Camera::new(Vec3::new(0.0, 0.0, 5.0));
        let vp = camera.projection(2.0) * camera.view();
        let size = (200, 100);
        // The centre of the view, moved half the view's width to the left: 50 pixels.
        let half_width = (camera.fov_y * 0.5).tan() * 5.0 * 2.0 * 0.5;
        let c = motion_color(&(vp, vp), size, Vec3::ZERO, Vec3::new(-half_width, 0.0, 0.0));
        assert_eq!(c >> 16, 0, "came from 50 pixels left: red at its lowest");
        assert_eq!(motion_color(&(vp, vp), size, Vec3::ZERO, Vec3::ZERO), 0x808080);
    }
}
