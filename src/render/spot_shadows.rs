//! Spotlight shadows. The first [`MAX_SHADOWED_SPOTS`] spots (in scene
//! order) with `light-shadows on` each get a tile: a 512x512 depth map of
//! the shadow casters inside the spot's range, seen from the spot through a
//! square perspective view a degree wider than its cone, out to its range.
//! A lit pixel looks its tile up with the sun's soft filter (4x4 texels
//! weighted like a 3x3 box, `ShadowMap::lit_at`), so both kinds of shadow
//! have the same soft edge for their resolution.
//!
//! A tile is drawn again only when what it shows can have changed: its
//! [`Tile::key`] holds the spot's view and every caster's number, mesh,
//! shadow cells (`shadow-opacity`, as in the sun's map) and placement, and the scene's meshes; a frame where none of that moved
//! draws nothing. The card (`gpu/spot_shadows.rs`) uses the same tiles,
//! matrices and keys.
//!
//! A spot inside the object it is on (a lamp inside its shade) would be
//! shadowed by that object everywhere, so its shadows start just past the
//! object: the view's near plane is the object's farthest corner. Against
//! shadow acne, the looked-up point moves 1.5 texels (at its distance from
//! the spot) off the surface and 1.5 towards the spot.

use super::lights::Lamp;
use super::shadow::ShadowMap;
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::{LightKind, Scene, MAX_SHADOWED_SPOTS};

/// Side length of a spot's tile in pixels.
pub const TILE_SIZE: usize = 512;
/// How far a lookup moves off the surface and towards the spot, in texels.
pub const NORMAL_TEXELS: f32 = 1.5;
pub const TOWARD_TEXELS: f32 = 1.5;
/// The nearest a spot's shadow view starts.
const MIN_NEAR: f32 = 0.05;

/// One shadowed spot's tile this frame.
#[derive(Clone, Debug, Default)]
pub struct Tile {
    /// World to the tile's clip space.
    pub light_vp: Mat4,
    /// A texel's width in world units, per unit of distance from the spot.
    pub texel: f32,
    /// The view's near and far planes (an area light's soft shadow turns a stored depth back into metres).
    pub near: f32,
    pub far: f32,
    /// The objects drawn into it (indices into `scene.objects`, in scene order).
    pub casters: Vec<usize>,
    /// Everything the tile's picture depends on; drawn again when it changes.
    pub key: Vec<u32>,
}

/// Gives the first [`MAX_SHADOWED_SPOTS`] spots of `lamps` with shadows on
/// a tile (`Lamp::shadow`) and works out each tile, in tile order. Other
/// lamps get none.
pub fn plan(scene: &Scene, time: f32, lamps: &mut [Lamp], tiles: &mut Vec<Tile>) {
    let mut used = 0;
    for lamp in lamps.iter_mut() {
        lamp.shadow = None;
        let light = &scene.lights[lamp.index as usize];
        if light.kind != LightKind::Spot || !light.shadows || used == MAX_SHADOWED_SPOTS {
            continue;
        }
        if tiles.len() == used {
            tiles.push(Tile::default());
        }
        plan_tile(scene, time, lamp, light.on, light.cone[1], &mut tiles[used]);
        lamp.shadow = Some(used as u8);
        used += 1;
    }
    tiles.truncate(used);
}

impl Tile {
    /// The distance from the spot (along its aim) of a stored depth `0..1`.
    pub fn linear(&self, depth: f32) -> f32 {
        self.near * self.far / (self.far - depth * (self.far - self.near))
    }
}

fn bits(m: &Mat4) -> impl Iterator<Item = u32> + '_ {
    m.m.iter().flatten().map(|v| v.to_bits())
}

fn plan_tile(scene: &Scene, time: f32, lamp: &Lamp, on: Option<u32>, outer: f32, tile: &mut Tile) {
    // Inside the object it is on: start past that object's farthest corner.
    let own = on.and_then(|i| scene.object_bounds(i as usize, time)).filter(|b| b.contains(lamp.at));
    let past_own = own.map_or(0.0, |b| b.corners().iter().map(|c| (*c - lamp.at).length()).fold(0.0, f32::max) + 0.01);
    let near = past_own.max(MIN_NEAR).min(lamp.range * 0.5);
    let half = (outer + 1.0).clamp(1.0, 89.5).to_radians();
    let up = if lamp.dir.y.abs() > 0.99 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::UP };
    let view = Mat4::look_at(lamp.at, lamp.at + lamp.dir, up);
    tile.light_vp = Mat4::perspective(2.0 * half, 1.0, near, lamp.range) * view;
    tile.texel = 2.0 * half.tan() / TILE_SIZE as f32;
    (tile.near, tile.far) = (near, lamp.range);
    tile.casters.clear();
    tile.key.clear();
    tile.key.extend(bits(&tile.light_vp));
    let id = scene.meshes_id();
    tile.key.extend([id as u32, (id >> 32) as u32]);
    let range2 = lamp.range * lamp.range;
    // Depth only: the order casters are drawn in changes nothing, so no draw-order list.
    for i in 0..scene.objects.len() {
        let o = &scene.objects[i];
        let cells = o.shadow_cells();
        let Some(b) = scene.object_bounds(i, time).filter(|_| cells > 0) else { continue };
        let gap = b.closest_point(lamp.at) - lamp.at;
        if gap.dot(gap) > range2 {
            continue;
        }
        tile.casters.push(i);
        let cutout = o.material.cutout().map_or(0, f32::to_bits);
        tile.key.extend([i as u32, o.mesh.index() as u32, cells as u32, cutout]);
        tile.key.extend(bits(&o.model_matrix(time)));
    }
}

/// The CPU's tiles: one depth map per shadowed spot, kept between frames.
#[derive(Default)]
pub struct SpotShadows {
    pub(super) tiles: Vec<Tile>,
    pub(super) maps: Vec<ShadowMap>,
    /// The key each map was last drawn with.
    drawn: Vec<Vec<u32>>,
    /// How many tiles the last update drew.
    pub redrawn: usize,
}

impl SpotShadows {
    /// Gives the shadowed spots of `lamps` their tiles and draws the tiles
    /// whose key changed. `models` holds each object's model matrix at `time`.
    pub fn update(&mut self, scene: &Scene, time: f32, models: &[Mat4], lamps: &mut [Lamp], threads: usize) {
        self.redrawn = 0;
        plan(scene, time, lamps, &mut self.tiles);
        for (t, tile) in self.tiles.iter().enumerate() {
            if self.maps.len() == t {
                self.maps.push(ShadowMap::new(TILE_SIZE));
                self.drawn.push(Vec::new());
            }
            if self.drawn[t] == tile.key {
                continue;
            }
            let add = |geometry: &mut super::geometry::TriangleList| {
                for &i in &tile.casters {
                    geometry.add_object(scene, &models[i], i);
                }
            };
            let cuts = super::surface::cuts(scene);
            let cast = |i: usize| (scene.objects[i].shadow_cells(), cuts.get(i).copied().flatten());
            self.maps[t].draw(tile.light_vp, threads, add, cast);
            self.drawn[t].clone_from(&tile.key);
            self.redrawn += 1;
        }
    }

    /// How much of the spot with tile `tile` reaches `world` (unit normal
    /// `n`; `l` the unit direction to the spot, `d` the distance): 0 to 1.
    pub fn lit(&self, tile: u8, world: Vec3, n: Vec3, l: Vec3, d: f32) -> f32 {
        let (t, map) = (&self.tiles[tile as usize], &self.maps[tile as usize]);
        let step = d * t.texel;
        let p = map.light_vp().transform(Vec4::point(world + n * (step * NORMAL_TEXELS) + l * (step * TOWARD_TEXELS)));
        if p.w <= 0.0 {
            return 1.0;
        }
        let size = map.size() as f32;
        let (x, y, z) = (p.x / p.w, p.y / p.w, p.z / p.w);
        map.lit_at((x + 1.0) * 0.5 * size, (1.0 - y) * 0.5 * size, z * 0.5 + 0.5)
    }
}

#[cfg(test)]
#[path = "spot_shadows_tests.rs"]
mod tests;
