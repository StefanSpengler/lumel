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

use super::lanes::{Vec3x4, F4};
use super::materials::MaterialRow;
use super::raster::TexLane;
use super::sample::{level_of_detail, sample, sample_data, usable};
use super::shading::Surf4;
use crate::math::Vec3;
use crate::scene::{Material, Object, Pattern, Scene};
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

    /// A direction in the object's axes back in the world ([`LocalFrame::direction`] undone).
    pub fn world_direction(&self, d: Vec3) -> Vec3 {
        self.rows[0] * d.x + self.rows[1] * d.y + self.rows[2] * d.z
    }
}

/// What a textured, missing-image or mapped pixel needs to know about its object.
pub struct Surface<'a> {
    pub material: &'a Material,
    /// The image, or `None` when it is missing or unusable.
    pub texture: Option<&'a Texture>,
    /// The finish maps that can be read (normal, occlusion, metal-rough,
    /// emissive); one missing or unusable is left out.
    pub maps: [Option<&'a Texture>; 4],
    pub frame: LocalFrame,
    /// The mesh has UVs: use them instead of projecting.
    pub uv: bool,
}

impl<'a> Surface<'a> {
    /// The surface of `object` (whose mesh has UVs if `uv`) at `time`.
    pub fn new(object: &'a Object, textures: &'a [std::sync::Arc<Texture>], uv: bool, time: f32) -> Self {
        let image = |i: Option<u32>| textures.get(i? as usize).map(|t| &**t).filter(|t| usable(t));
        let texture = match object.material.pattern {
            Pattern::Texture(t) => image(Some(t.index)),
            _ => None,
        };
        let m = object.material.finish().maps;
        let maps = [image(m.normal), image(m.occlusion), image(m.metal_rough), image(m.emissive)];
        Surface { material: &object.material, texture, maps, frame: LocalFrame::of(object, time), uv }
    }
}

/// What a cutout tests (`scene::Material::cutout`): its image, how often it
/// repeats, whether it goes by UVs, and the alpha below which it isn't there.
#[derive(Clone, Copy)]
pub struct Cut<'a> {
    pub texture: &'a Texture,
    pub tile: [f32; 2],
    pub uv: bool,
    pub threshold: f32,
}

impl Cut<'_> {
    /// Whether the point at `c` (the UV, or the object-frame position) with
    /// object-frame normal `n` is there, read at the image's full size: the
    /// shadow passes' test, which have no screen steps (the card's
    /// `ps_shadow_cut`, the traced shadow's `ray_shadows.hlsl`).
    pub fn keeps_at(&self, c: Vec3, n: Vec3) -> bool {
        let n = if self.uv { Vec3::new(0.0, 0.0, 1.0) } else { n };
        alpha(self, At { c, n, dx: Vec3::ZERO, dy: Vec3::ZERO }) >= self.threshold
    }
}

/// Each object's [`Cut`] for the shadow passes (`None`: whole), empty when
/// no object is a cutout (nothing allocated). An image the card has no
/// array for draws as missing, so whole, on both ([`super::sample::arrays`]).
pub fn cuts(scene: &Scene) -> Vec<Option<Cut<'_>>> {
    if !scene.objects.iter().any(|o| o.material.cutout().is_some()) {
        return Vec::new();
    }
    let (places, _) = super::sample::arrays(scene.textures.iter().map(|t| &**t));
    let cut = |o: &Object| {
        let (Pattern::Texture(t), Some(threshold)) = (o.material.pattern, o.material.cutout()) else { return None };
        places.get(t.index as usize)?.as_ref()?;
        let texture = scene.textures.get(t.index as usize).map(|t| &**t).filter(|t| usable(t))?;
        Some(Cut { texture, tile: t.tile, uv: scene.mesh(o.mesh).has_uvs(), threshold })
    };
    scene.objects.iter().map(cut).collect()
}

impl<'a> Surface<'a> {
    /// Its cutout, if it is one and its image can be read (a missing image is whole, as on the card).
    pub fn cut(&self) -> Option<Cut<'a>> {
        let (Pattern::Texture(t), Some(texture)) = (self.material.pattern, self.texture) else { return None };
        let threshold = self.material.cutout()?;
        Some(Cut { texture, tile: t.tile, uv: self.uv, threshold })
    }
}

/// Whether a pixel of `s` is there: always, unless it is a cutout whose
/// image's alpha here (read at the same level of detail as its color) is
/// below its threshold. `shaders.hlsl`'s `cut_away` does the same.
pub fn keeps(s: &Surface, lane: &TexLane) -> bool {
    s.cut().map_or(true, |cut| alpha(&cut, at(s, lane)) >= cut.threshold)
}

/// The cutout image's alpha at `p`: by UV, or each side's blended by the normal.
fn alpha(cut: &Cut, p: At) -> f32 {
    let (t, tile) = (cut.texture, cut.tile);
    let read = |uv: [f32; 2], dx: [f32; 2], dy: [f32; 2]| {
        sample(t, uv[0], uv[1], level_of_detail((t.mips[0].width, t.mips[0].height), dx, dy))[3]
    };
    if cut.uv {
        let at = |v: Vec3| [v.x * tile[0], v.y * tile[1]];
        return read(at(p.c), at(p.dx), at(p.dy));
    }
    let mut a = 0.0;
    each_side(tile, p, |uv, dx, dy, w| a += read(uv, dx, dy) * w);
    a
}

/// Where one pixel is for reading images: `c` the object-frame position (or
/// the UV), `n` the object-frame normal, `dx`, `dy` how `c` changes.
#[derive(Clone, Copy)]
struct At {
    c: Vec3,
    n: Vec3,
    dx: Vec3,
    dy: Vec3,
}

fn at(s: &Surface, lane: &TexLane) -> At {
    if s.uv {
        let uv = |p: [f32; 2]| Vec3::new(p[0], p[1], 0.0);
        At { c: uv(lane.uv), n: Vec3::new(0.0, 0.0, 1.0), dx: uv(lane.uv_dx), dy: uv(lane.uv_dy) }
    } else {
        let f = &s.frame;
        At { c: f.point(lane.world), n: f.direction(lane.normal), dx: f.direction(lane.dx), dy: f.direction(lane.dy) }
    }
}

/// Four pixels of a textured (or missing-image, or mapped) surface: their
/// base colors and the finish their material `row` and maps give them.
/// `inside`: the back of a see-through object, lit as seen from inside.
/// `shaders.hlsl`'s `surface_of` does the same per pixel.
pub fn textured4(s: &Surface, row: &MaterialRow, lanes: &[TexLane; 4], inside: bool) -> Surf4 {
    let albedo = Vec3x4::new(lanes.each_ref().map(|l| textured(s, l)));
    let mut out = Surf4::plain(row, albedo);
    if s.maps.iter().all(Option::is_none) {
        return out;
    }
    let tile = row.tile();
    let (mut metallic, mut roughness, mut occlusion) =
        (out.metallic.to_array(), out.roughness.to_array(), out.occlusion.to_array());
    let mut glow = [row.glow(); 4];
    let mut normals = [Vec3::ZERO; 4];
    for (k, lane) in lanes.iter().enumerate() {
        let p = at(s, lane);
        if let Some(t) = s.maps[2] {
            let mr = read_at(s, t, tile, p, true);
            (metallic[k], roughness[k]) = (metallic[k] * mr[2], roughness[k] * mr[1]);
        }
        if let Some(t) = s.maps[1] {
            let ao = read_at(s, t, tile, p, true)[0];
            occlusion[k] = 1.0 + row.occlusion_strength() * (ao - 1.0);
        }
        if let Some(t) = s.maps[3] {
            let e = read_at(s, t, tile, p, false);
            glow[k] = Vec3::new(glow[k].x * e[0], glow[k].y * e[1], glow[k].z * e[2]);
        }
        let geo = lane.normal.normalize();
        normals[k] = match s.maps[0] {
            Some(t) => {
                let (n, length) = bent_normal(s, t, tile, row.normal_scale(), p, lane);
                roughness[k] = toksvig(roughness[k], length, row.normal_scale());
                n
            }
            None => geo,
        };
        if inside {
            normals[k] = -normals[k];
        }
    }
    (out.metallic, out.roughness, out.occlusion) = (F4::new(metallic), F4::new(roughness), F4::new(occlusion));
    out.glow = Vec3x4::new(glow);
    if s.maps[0].is_some() {
        out.normal = Some(Vec3x4::new(normals));
    }
    out
}

/// Perceptual roughness widened by how much the normals under a texel
/// disagree (`length`: their average's length, 1 when they all agree):
/// the spread of a von Mises-Fisher lobe with that mean length, `(1 - r²) /
/// (r (3 - r²))`, added twice (times the normal scale squared) to `α²`
/// (Neubelt and Pettineo 2013, after Toksvig 2005).
pub fn toksvig(roughness: f32, length: f32, scale: f32) -> f32 {
    if length >= 1.0 {
        return roughness;
    }
    let r = length.max(1e-3);
    let spread = (1.0 - r * r) / (r * (3.0 - r * r));
    let a = roughness * roughness;
    let a2 = (a * a + 2.0 * spread * (scale * scale)).min(1.0);
    a2.sqrt().sqrt()
}

/// The normal map's normal in world space (unit) and the length of its
/// texel's average normal. Tangent space is OpenGL style (+Y up the image),
/// the map's XY times `scale`. With UVs the tangents come from how the
/// position and the UV change across the pixel (Schüler's cotangent frame:
/// no stored tangents); projected, each side's axes are known.
fn bent_normal(s: &Surface, t: &Texture, tile: [f32; 2], scale: f32, p: At, lane: &TexLane) -> (Vec3, f32) {
    let geo = lane.normal.normalize();
    let decode = |v: [f32; 4]| {
        let n = Vec3::new((v[0] * 2.0 - 1.0) * scale, (v[1] * 2.0 - 1.0) * scale, v[2] * 2.0 - 1.0);
        let len = n.length();
        (if len > 0.0 { n * (1.0 / len) } else { Vec3::new(0.0, 0.0, 1.0) }, v[3])
    };
    if s.uv {
        let at = |v: Vec3| [v.x * tile[0], v.y * tile[1]];
        let v = read_data(t, at(p.c), at(p.dx), at(p.dy));
        let (m, length) = decode(v);
        let (du, dv) = (at(p.dx), at(p.dy));
        let (dp2perp, dp1perp) = (lane.dy.cross(geo), geo.cross(lane.dx));
        let tangent = dp2perp * du[0] + dp1perp * dv[0];
        let down = dp2perp * du[1] + dp1perp * dv[1];
        let most = tangent.dot(tangent).max(down.dot(down));
        if most <= 0.0 {
            return (geo, length);
        }
        // The frame is the UV gradients times the screen steps' signed area,
        // which is negative when the screen's down step turns against the
        // normal (as on the D3D screen): undo that sign.
        let inv = if lane.dx.dot(dp2perp) < 0.0 { -1.0 } else { 1.0 } / most.sqrt();
        // UV v runs down the image; the map's +Y is up.
        let n = tangent * (inv * m.x) - down * (inv * m.y) + geo * m.z;
        return (n.normalize(), length);
    }
    let w = weights(p.n);
    let side = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let scaled = |u: f32, v: f32| [u * tile[0], v * tile[1]];
    let (c, dx, dy, n) = (p.c, p.dx, p.dy, p.n);
    let (mut local, mut length) = (Vec3::ZERO, 0.0);
    // Each side's image axes (right, up) and outward normal in the object's frame.
    if w.x > 0.0 {
        let s = side(n.x);
        let (m, l) = decode(read_data(t, scaled(-s * c.z, -c.y), scaled(dx.z, dx.y), scaled(dy.z, dy.y)));
        local += (Vec3::new(0.0, 0.0, -s) * m.x + Vec3::new(0.0, m.y, 0.0) + Vec3::new(s * m.z, 0.0, 0.0)) * w.x;
        length += l * w.x;
    }
    if w.y > 0.0 {
        let s = side(n.y);
        let (m, l) = decode(read_data(t, scaled(c.x, s * c.z), scaled(dx.x, dx.z), scaled(dy.x, dy.z)));
        local += (Vec3::new(m.x, 0.0, 0.0) + Vec3::new(0.0, 0.0, -s * m.y) + Vec3::new(0.0, s * m.z, 0.0)) * w.y;
        length += l * w.y;
    }
    if w.z > 0.0 {
        let s = side(n.z);
        let (m, l) = decode(read_data(t, scaled(s * c.x, -c.y), scaled(dx.x, dx.y), scaled(dy.x, dy.y)));
        local += (Vec3::new(s * m.x, 0.0, 0.0) + Vec3::new(0.0, m.y, 0.0) + Vec3::new(0.0, 0.0, s * m.z)) * w.z;
        length += l * w.z;
    }
    let world = s.frame.world_direction(local);
    let len = world.length();
    (if len > 0.0 { world * (1.0 / len) } else { geo }, length)
}

/// A map's value at `p`: data (`UNORM`) or color (sRGB) as `data` says.
fn read_at(s: &Surface, t: &Texture, tile: [f32; 2], p: At, data: bool) -> [f32; 4] {
    let read_one = |uv: [f32; 2], dx: [f32; 2], dy: [f32; 2]| {
        let lod = level_of_detail((t.mips[0].width, t.mips[0].height), dx, dy);
        if data {
            sample_data(t, uv[0], uv[1], lod)
        } else {
            sample(t, uv[0], uv[1], lod)
        }
    };
    if s.uv {
        let at = |v: Vec3| [v.x * tile[0], v.y * tile[1]];
        return read_one(at(p.c), at(p.dx), at(p.dy));
    }
    let mut out = [0.0f32; 4];
    each_side(tile, p, |uv, dx, dy, w| {
        let v = read_one(uv, dx, dy);
        for i in 0..4 {
            out[i] += v[i] * w;
        }
    });
    out
}

/// The three sides' weights: the object-frame normal to the 4th power, summing to 1.
fn weights(n: Vec3) -> Vec3 {
    let w = Vec3::new(n.x * n.x, n.y * n.y, n.z * n.z);
    let w = w * w;
    let sum = w.x + w.y + w.z;
    if sum > 0.0 {
        Vec3::new(w.x / sum, w.y / sum, w.z / sum)
    } else {
        Vec3::splat(1.0 / 3.0)
    }
}

/// Calls `read` with each side's coordinates, steps and weight (sides of weight 0 skipped).
fn each_side(tile: [f32; 2], p: At, mut read: impl FnMut([f32; 2], [f32; 2], [f32; 2], f32)) {
    let w = weights(p.n);
    let side = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let scaled = |u: f32, v: f32| [u * tile[0], v * tile[1]];
    let (c, n, dx, dy) = (p.c, p.n, p.dx, p.dy);
    // Each side faces the image upright and unmirrored from outside.
    if w.x > 0.0 {
        let s = side(n.x);
        read(scaled(-s * c.z, -c.y), scaled(dx.z, dx.y), scaled(dy.z, dy.y), w.x);
    }
    if w.y > 0.0 {
        let s = side(n.y);
        read(scaled(c.x, s * c.z), scaled(dx.x, dx.z), scaled(dy.x, dy.z), w.y);
    }
    if w.z > 0.0 {
        let s = side(n.z);
        read(scaled(s * c.x, -c.y), scaled(dx.x, dx.y), scaled(dy.x, dy.y), w.z);
    }
}

fn read_data(t: &Texture, uv: [f32; 2], dx: [f32; 2], dy: [f32; 2]) -> [f32; 4] {
    let lod = level_of_detail((t.mips[0].width, t.mips[0].height), dx, dy);
    sample_data(t, uv[0], uv[1], lod)
}

/// The base color of one pixel of a textured, missing-image or mapped surface.
pub fn textured(s: &Surface, lane: &TexLane) -> Vec3 {
    let p = at(s, lane);
    let (use_, texture) = match (s.material.pattern, s.texture) {
        (Pattern::Texture(use_), Some(texture)) => (use_, texture),
        (Pattern::Plain | Pattern::Checker(_), _) => return s.material.albedo_at(lane.world),
        _ => return missing(p.c, p.n, s.uv),
    };
    let tile = use_.tile;
    let rgb = if s.uv {
        let at = |p: Vec3| [p.x * tile[0], p.y * tile[1]];
        read(texture, at(p.c), at(p.dx), at(p.dy))
    } else {
        triplanar(texture, tile, p.c, p.n, p.dx, p.dy)
    };
    s.material.color * rgb
}

/// The image seen from three sides of the object's frame, blended by the normal `n`.
fn triplanar(t: &Texture, tile: [f32; 2], c: Vec3, n: Vec3, dx: Vec3, dy: Vec3) -> Vec3 {
    let mut rgb = Vec3::ZERO;
    each_side(tile, At { c, n, dx, dy }, |uv, dx, dy, w| rgb += read(t, uv, dx, dy) * w);
    rgb
}

/// Linear RGB of `t` at `uv`, with the level of detail from the steps `dx`, `dy`.
fn read(t: &Texture, uv: [f32; 2], dx: [f32; 2], dy: [f32; 2]) -> Vec3 {
    let lod = level_of_detail((t.mips[0].width, t.mips[0].height), dx, dy);
    let c = sample(t, uv[0], uv[1], lod);
    Vec3::new(c[0], c[1], c[2])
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

    /// Four copies of one pixel of `o`'s surface, finished by its maps.
    fn finished(o: &Object, textures: &[std::sync::Arc<Texture>], lane: TexLane) -> Surf4 {
        let s = Surface::new(o, textures, false, 0.0);
        textured4(&s, &MaterialRow::of(&o.material), &[lane; 4], false)
    }

    #[test]
    fn a_normal_map_bends_the_normal_its_way_and_turns_with_the_object() {
        // Every texel leans 45 degrees toward the image's right (+X up the side seen from above).
        let textures = vec![std::sync::Arc::new(flat(4, 4, [218, 128, 218, 255]))];
        let mapped = Material::matte(Vec3::ONE).with(|f| f.maps.normal = Some(0));
        let top = lane(Vec3::new(0.1, 0.5, 0.2), Vec3::UP);
        let n = finished(&object(mapped.clone()), &textures, top).normal.expect("a mapped normal").lane(0);
        assert!((n - Vec3::new(1.0, 1.0, 0.0).normalize()).length() < 0.01, "{n:?}");
        // Turned a quarter around Y, the lean turns with it.
        let turned = object(mapped.clone()).rotated(0.0, std::f32::consts::FRAC_PI_2, 0.0);
        let along = turned.model_matrix(0.0).normal_matrix().mul_vec(Vec3::new(1.0, 1.0, 0.0)).normalize();
        let n = finished(&turned, &textures, top).normal.unwrap().lane(0);
        assert!((n - along).length() < 0.01, "{n:?} against {along:?}");
        // Scale 0 flattens it; without a map the normal is left to the mesh.
        let flat_scale = object(mapped.with(|f| f.normal_scale = 0.0));
        assert!((finished(&flat_scale, &textures, top).normal.unwrap().lane(0) - Vec3::UP).length() < 1e-5);
        assert!(finished(&object(Material::matte(Vec3::ONE)), &textures, top).normal.is_none());
    }

    #[test]
    fn on_a_uv_mesh_the_normal_map_leans_along_the_images_right_and_up() {
        // A face toward the camera (+Z), screen right +X and down -Y, as both
        // renderers step them; u runs right, v down the image.
        let mut l = lane(Vec3::new(0.1, 0.2, 0.5), Vec3::new(0.0, 0.0, 1.0));
        (l.uv, l.uv_dx, l.uv_dy) = ([0.3, 0.3], [0.001, 0.0], [0.0, 0.001]);
        let o = object(Material::matte(Vec3::ONE).with(|f| f.maps.normal = Some(0)));
        let lean = |l: TexLane, texel: [u8; 4]| {
            let textures = vec![std::sync::Arc::new(flat(4, 4, texel))];
            let s = Surface::new(&o, &textures, true, 0.0);
            textured4(&s, &MaterialRow::of(&o.material), &[l; 4], false).normal.unwrap().lane(0)
        };
        let right = lean(l, [218, 128, 218, 255]);
        assert!((right - Vec3::new(1.0, 0.0, 1.0).normalize()).length() < 0.01, "toward the image's right: {right:?}");
        let up = lean(l, [128, 218, 218, 255]);
        assert!((up - Vec3::new(0.0, 1.0, 1.0).normalize()).length() < 0.01, "toward the image's top: {up:?}");
        // Seen mirrored (the screen's steps the other way round) the answer is the same.
        (l.dx, l.uv_dx) = (-l.dx, [-0.001, 0.0]);
        assert!((lean(l, [218, 128, 218, 255]) - right).length() < 0.01);
    }

    #[test]
    fn toksvig_widens_roughness_by_how_much_the_normals_under_a_texel_disagree() {
        assert_eq!(toksvig(0.3, 1.0, 1.0), 0.3, "agreeing normals change nothing");
        // r = 0.9: spread 0.19 / 1.971; alpha² 0.0081 + 2 spread = 0.2009; its fourth root.
        assert!((toksvig(0.3, 0.9, 1.0) - 0.669_5).abs() < 1e-3, "{}", toksvig(0.3, 0.9, 1.0));
        assert!(toksvig(0.3, 0.5, 1.0) > toksvig(0.3, 0.9, 1.0), "more spread, rougher");
        assert!((toksvig(0.3, 0.5, 0.0) - 0.3).abs() < 1e-6, "a flattened map adds none");
        assert_eq!(toksvig(0.8, 0.0, 2.0), 1.0, "never past fully rough");
        // Through a map: a texel whose average normal is 0.9 long (alpha) roughens the pixel.
        let textures = vec![std::sync::Arc::new(flat(4, 4, [128, 128, 255, 230]))];
        let o = object(Material::matte(Vec3::ONE).with(|f| (f.roughness, f.maps.normal) = (0.3, Some(0))));
        let r = finished(&o, &textures, lane(Vec3::new(0.1, 0.5, 0.2), Vec3::UP)).roughness.to_array()[0];
        assert!((r - toksvig(0.3, 230.0 / 255.0, 1.0)).abs() < 1e-5 && r > 0.6, "{r}");
    }

    #[test]
    fn occlusion_and_metal_rough_maps_scale_the_finish_as_numbers() {
        let textures = vec![
            std::sync::Arc::new(flat(4, 4, [64, 0, 0, 255])),    // occlusion in red
            std::sync::Arc::new(flat(4, 4, [0, 128, 255, 255])), // roughness green, metal blue
        ];
        let m = Material::matte(Vec3::ONE).with(|f| {
            (f.metallic, f.roughness, f.occlusion_strength) = (0.5, 0.8, 0.5);
            (f.maps.occlusion, f.maps.metal_rough) = (Some(0), Some(1));
        });
        let s = finished(&object(m), &textures, lane(Vec3::new(0.1, 0.5, 0.2), Vec3::UP));
        // Read as numbers, not sRGB: 64 is 0.251, half of it applied.
        let expect = |got: f32, want: f32| assert!((got - want).abs() < 1e-4, "{got} against {want}");
        expect(s.occlusion.to_array()[0], 1.0 + 0.5 * (64.0 / 255.0 - 1.0));
        expect(s.roughness.to_array()[0], 0.8 * 128.0 / 255.0);
        expect(s.metallic.to_array()[0], 0.5);
        assert!(s.normal.is_none(), "no normal map: the mesh's normal");
    }
}
