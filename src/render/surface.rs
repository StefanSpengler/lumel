//! A surface's own color before light: the material's pattern at one pixel.
//! Plain and checker need only the world position ([`albedo4`]); a texture
//! or the missing-image checker needs where the pixel is in the object's
//! own frame and how fast that changes across the screen ([`textured`]),
//! the same as `surface_albedo` in `shaders.hlsl`.
//!
//! Where an image goes:
//! - models with UVs use them (`v` down the image), times the tile;
//! - everything else is projected from three sides in the object's frame
//!   (triplanar): the object's turn and place undone, its size kept, so
//!   the image moves and turns with the object and `tile` is repeats per
//!   metre. Each side's weight is the object-space normal to the power
//!   4 (`(n * n)` squared, the same on the card), so the sides blend only
//!   near edges; a power of 1 would smear the three images together.

use super::lanes::Vec3x4;
use super::materials::MaterialRow;
use super::raster::TexLane;
use super::sample::{level_of_detail, sample, usable};
use super::shading::Surf4;
use crate::math::Vec3;
use crate::scene::{Material, Object, Pattern};
use crate::texture::Texture;

/// Squares of the missing-image checker per metre (projected) or per UV unit.
const MISSING_PER_METRE: f32 = 4.0;
const MISSING_PER_UV: f32 = 8.0;
const MAGENTA: Vec3 = Vec3::new(1.0, 0.0, 1.0);

/// The base color of four pixels of a plain or checkered material.
#[inline(always)]
pub fn albedo4(mat: &Material, world: Vec3x4) -> Vec3x4 {
    Vec3x4::new(std::array::from_fn(|i| mat.albedo_at(world.lane(i))))
}

/// An object's frame at one moment: turns world points and directions into
/// the object's own axes in metres (its turn and place undone, its size kept,
/// mirrored axes unmirrored), as the card gets them from `position * |size|`.
#[derive(Clone, Copy, Debug)]
pub struct LocalFrame {
    rows: [Vec3; 3],
    origin: Vec3,
}

impl LocalFrame {
    pub fn of(object: &Object, time: f32) -> Self {
        let turn = object.turn_matrix(time);
        let s = object.scale;
        let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        // The turn's inverse is its transpose: its columns become rows.
        let column = |j: usize, k: f32| Vec3::new(turn.m[0][j], turn.m[1][j], turn.m[2][j]) * k;
        let rows = [column(0, sign(s.x)), column(1, sign(s.y)), column(2, sign(s.z))];
        LocalFrame { rows, origin: object.position_at(time) }
    }

    pub fn direction(&self, d: Vec3) -> Vec3 {
        Vec3::new(self.rows[0].dot(d), self.rows[1].dot(d), self.rows[2].dot(d))
    }

    pub fn point(&self, p: Vec3) -> Vec3 {
        self.direction(p - self.origin)
    }
}

/// What a textured or missing-image pixel needs to know about its object.
pub struct Surface<'a> {
    pub material: &'a Material,
    /// The image, or `None` when it is missing or unusable.
    pub texture: Option<&'a Texture>,
    pub frame: LocalFrame,
    /// The mesh has UVs: use them instead of projecting.
    pub uv: bool,
}

impl<'a> Surface<'a> {
    /// The surface of `object` (whose mesh has UVs if `uv`) at `time`.
    pub fn new(object: &'a Object, textures: &'a [std::sync::Arc<Texture>], uv: bool, time: f32) -> Self {
        let texture = match object.material.pattern {
            Pattern::Texture(t) => textures.get(t.index as usize).map(|t| &**t).filter(|t| usable(t)),
            _ => None,
        };
        Surface { material: &object.material, texture, frame: LocalFrame::of(object, time), uv }
    }
}

/// Four pixels of a textured (or missing-image, or mapped) surface: their
/// base colors and the finish their material `row` and maps give them.
/// `inside`: the back of a see-through object, lit as seen from inside.
pub fn textured4(s: &Surface, row: &MaterialRow, lanes: &[TexLane; 4], inside: bool) -> Surf4 {
    let _ = inside;
    let albedo = Vec3x4::new(lanes.each_ref().map(|l| textured(s, l)));
    Surf4::plain(row, albedo)
}

/// The base color of one pixel of a textured (or missing-image) surface.
pub fn textured(s: &Surface, lane: &TexLane) -> Vec3 {
    let (c, n, dx, dy) = if s.uv {
        let uv = |p: [f32; 2]| Vec3::new(p[0], p[1], 0.0);
        (uv(lane.uv), Vec3::new(0.0, 0.0, 1.0), uv(lane.uv_dx), uv(lane.uv_dy))
    } else {
        let f = &s.frame;
        (f.point(lane.world), f.direction(lane.normal), f.direction(lane.dx), f.direction(lane.dy))
    };
    let (Pattern::Texture(use_), Some(texture)) = (s.material.pattern, s.texture) else {
        return missing(c, n, s.uv);
    };
    let tile = use_.tile;
    let rgb = if s.uv {
        let at = |p: Vec3| [p.x * tile[0], p.y * tile[1]];
        read(texture, at(c), at(dx), at(dy))
    } else {
        triplanar(texture, tile, c, n, dx, dy)
    };
    s.material.color * rgb
}

/// Linear RGB of `t` at `uv`, with the level of detail from the steps `dx`, `dy`.
fn read(t: &Texture, uv: [f32; 2], dx: [f32; 2], dy: [f32; 2]) -> Vec3 {
    let lod = level_of_detail((t.mips[0].width, t.mips[0].height), dx, dy);
    let c = sample(t, uv[0], uv[1], lod);
    Vec3::new(c[0], c[1], c[2])
}

/// The image seen from three sides of the object's frame, blended by the normal `n`.
fn triplanar(t: &Texture, tile: [f32; 2], c: Vec3, n: Vec3, dx: Vec3, dy: Vec3) -> Vec3 {
    let w = Vec3::new(n.x * n.x, n.y * n.y, n.z * n.z);
    let w = w * w;
    let sum = w.x + w.y + w.z;
    let w = if sum > 0.0 { Vec3::new(w.x / sum, w.y / sum, w.z / sum) } else { Vec3::splat(1.0 / 3.0) };
    let side = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let scaled = |u: f32, v: f32| [u * tile[0], v * tile[1]];
    let mut rgb = Vec3::ZERO;
    // Each side faces the image upright and unmirrored from outside.
    if w.x > 0.0 {
        let s = side(n.x);
        rgb += read(t, scaled(-s * c.z, -c.y), scaled(dx.z, dx.y), scaled(dy.z, dy.y)) * w.x;
    }
    if w.y > 0.0 {
        let s = side(n.y);
        rgb += read(t, scaled(c.x, s * c.z), scaled(dx.x, dx.z), scaled(dy.x, dy.z)) * w.y;
    }
    if w.z > 0.0 {
        let s = side(n.z);
        rgb += read(t, scaled(s * c.x, -c.y), scaled(dx.x, dx.y), scaled(dy.x, dy.y)) * w.z;
    }
    rgb
}

/// The missing-image checker: magenta and black squares on the side the
/// normal points to most (or in UV space), whatever the material's color.
fn missing(c: Vec3, n: Vec3, uv: bool) -> Vec3 {
    let (a, b) = if uv {
        (c.x * MISSING_PER_UV, c.y * MISSING_PER_UV)
    } else {
        let m = Vec3::new(n.x.abs(), n.y.abs(), n.z.abs());
        let (a, b) = if m.x >= m.y && m.x >= m.z {
            (c.z, c.y)
        } else if m.y >= m.z {
            (c.x, c.z)
        } else {
            (c.x, c.y)
        };
        (a * MISSING_PER_METRE, b * MISSING_PER_METRE)
    };
    let cell = a.floor() as i64 + b.floor() as i64;
    if cell.rem_euclid(2) == 1 {
        MAGENTA
    } else {
        Vec3::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::sample::tests::{flat, texture};
    use crate::scene::{MeshId, TextureUse};

    fn lane(world: Vec3, normal: Vec3) -> TexLane {
        TexLane { world, normal, dx: Vec3::new(0.001, 0.0, 0.0), dy: Vec3::new(0.0, -0.001, 0.0), ..TexLane::default() }
    }

    fn object(material: Material) -> Object {
        let mesh: MeshId = crate::scene::Scene::default().add_mesh(crate::mesh::Mesh::cube(1.0));
        Object::new(mesh, material)
    }

    #[test]
    fn the_frame_undoes_turn_and_place_but_keeps_size() {
        let o = object(Material::matte(Vec3::ONE)).at(3.0, 1.0, -2.0).scaled(2.0, 4.0, -1.0).rotated(0.4, 1.1, -0.3);
        let f = LocalFrame::of(&o, 0.0);
        let model = o.model_matrix(0.0);
        let p = Vec3::new(0.25, -0.5, 0.4);
        let back = f.point(model.transform_point(p));
        assert!((back - Vec3::new(0.5, -2.0, 0.4)).length() < 1e-5, "position times |size|: {back:?}");
        // Normals come back along the object's own normal divided by |size|.
        let n = f.direction(model.normal_matrix().mul_vec(Vec3::new(1.0, 0.0, 0.0)));
        assert!((n - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5, "{n:?}");
    }

    #[test]
    fn a_texture_sticks_to_a_spinning_object() {
        let mut texels = vec![[0, 0, 0, 255]; 16];
        texels[6] = [255, 255, 255, 255];
        let textures = vec![std::sync::Arc::new(texture(4, 4, texels))];
        let pattern = Pattern::Texture(TextureUse { index: 0, tile: [1.0, 1.0] });
        let o = object(Material { pattern, ..Material::matte(Vec3::ONE) }).at(1.0, 2.0, 3.0).spinning(0.3, 1.0, 0.2);
        // On the -X side of the cube, between the white texel and its neighbours.
        let p = Vec3::new(-0.5, -0.4, -0.35);
        let colors: Vec<Vec3> = [0.0, 1.7, 5.0]
            .iter()
            .map(|&time| {
                let model = o.model_matrix(time);
                let surface = Surface::new(&o, &textures, false, time);
                let normal = model.normal_matrix().mul_vec(Vec3::new(-1.0, 0.0, 0.0));
                let mut l = lane(model.transform_point(p), normal);
                l.dx = model.normal_matrix().mul_vec(Vec3::new(0.0, 0.0, 0.001));
                textured(&surface, &l)
            })
            .collect();
        assert!(colors[0].x > 0.05, "it reads near the white texel: {colors:?}");
        assert!(colors.windows(2).all(|w| (w[0] - w[1]).length() < 1e-4), "{colors:?}");
    }

    #[test]
    fn each_side_shows_the_image_upright_and_the_tile_repeats_it() {
        // Top half white, bottom half black.
        let mut texels = vec![[255, 255, 255, 255]; 8];
        texels.extend([[0, 0, 0, 255]; 8]);
        let tex = texture(4, 4, texels);
        let up = |n: Vec3, c_high: Vec3, c_low: Vec3| {
            let tile = [1.0, 1.0];
            let d = Vec3::splat(0.0);
            let high = triplanar(&tex, tile, c_high, n, d, d).x;
            let low = triplanar(&tex, tile, c_low, n, d, d).x;
            (high, low)
        };
        // On the sides, a point higher up (larger y) reads nearer the image's top.
        for n in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)] {
            let (high, low) = up(n, Vec3::new(0.1, -0.2, 0.1), Vec3::new(0.1, -0.7, 0.1));
            assert!(high > 0.9 && low < 0.1, "{n:?}: {high} {low}");
        }
        // tile 2: the same place one half-metre further reads the same.
        let a =
            triplanar(&tex, [2.0, 2.0], Vec3::new(0.1, -0.2, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::ZERO, Vec3::ZERO);
        let b =
            triplanar(&tex, [2.0, 2.0], Vec3::new(0.6, -0.7, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::ZERO, Vec3::ZERO);
        assert!((a - b).length() < 1e-6);
    }

    #[test]
    fn color_multiplies_and_far_pixels_read_smaller_levels() {
        let mut tex = flat(8, 8, [255, 255, 255, 255]);
        tex.mips[3].texels = vec![[0, 0, 0, 255]];
        let textures = vec![std::sync::Arc::new(tex)];
        let pattern = Pattern::Texture(TextureUse { index: 0, tile: [1.0, 1.0] });
        let o = object(Material { pattern, ..Material::matte(Vec3::new(0.5, 0.25, 1.0)) });
        let s = Surface::new(&o, &textures, false, 0.0);
        let mut near = lane(Vec3::new(0.1, 0.5, 0.2), Vec3::UP);
        near.dx = Vec3::new(0.01, 0.0, 0.0);
        assert_eq!(textured(&s, &near), Vec3::new(0.5, 0.25, 1.0), "white times the color");
        let mut far = near;
        far.dx = Vec3::new(4.0, 0.0, 0.0); // 32 texels a pixel: past the 1x1 level
        assert_eq!(textured(&s, &far), Vec3::ZERO);
    }

    #[test]
    fn a_missing_or_broken_image_draws_the_magenta_checker() {
        let pattern = Pattern::Texture(TextureUse { index: 3, tile: [1.0, 1.0] });
        let o = object(Material { pattern, ..Material::matte(Vec3::ONE) });
        let textures = vec![std::sync::Arc::new(Texture { mips: vec![] })];
        for textures in [&textures[..], &[]] {
            let s = Surface::new(&o, textures, false, 0.0);
            let at = |x: f32| textured(&s, &lane(Vec3::new(x, 0.5, 0.1), Vec3::UP));
            assert_eq!((at(0.1), at(0.3)), (Vec3::ZERO, MAGENTA));
        }
        let m = object(Material { pattern: Pattern::Missing, ..Material::matte(Vec3::ONE) });
        let s = Surface::new(&m, &textures, true, 0.0);
        let mut l = lane(Vec3::ZERO, Vec3::UP);
        l.uv = [0.2, 0.01];
        assert_eq!(textured(&s, &l), MAGENTA, "in UV space on a model");
    }
}
