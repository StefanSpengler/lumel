//! The sun's shadows for one camera: a [`ShadowMap`] per zone, drawn from
//! the matrices `cascades::Zones::plan` works out, and the lookup that picks
//! a point's zone, blends into the next one in its band and fades out at
//! the distance (the module doc of `cascades` says why each step is stable).
//!
//! A zone draws only the casters that can shade a point the camera sees in
//! it (`Zones::casts`, `casters`), which changes no lookup, so this only
//! saves time. Maps are kept between frames and made again only when a
//! zone's size changes; a zone with `shadow-zone-refresh` above 1 keeps
//! its drawn map for later steps (`zone_keep`). Zones within
//! `shadow-cache` keep their still casters' depth in a layer and draw only
//! what moves over it (`still_plan`, `still_layer`): the same bits.
//! Files: `sun_shadows_tests.rs`, `still_tests.rs` (the cache against fresh maps).

use super::cascades::Zones;
use super::casters::sphere;
use super::lanes::{Vec3x4, F4};
use super::shadow::ShadowMap;
use super::still_layer::{self, Layer};
use super::still_plan::{self, Cache, Draw, Kind};
use super::zone_keep::Kept;
use crate::camera::Camera;
use crate::math::{Mat4, Vec3};
use crate::scene::Scene;

pub struct SunShadows {
    maps: Vec<ShadowMap>,
    zones: Zones,
    /// Per object, its bounding sphere this frame (centre, radius), or a
    /// negative radius when it casts no shadow.
    spheres: Vec<(Vec3, f32)>,
    /// What each zone's map was drawn as, for zones that keep it (`zone_keep`).
    kept: Kept,
    /// The still casters and each zone's layer plan, and the CPU's layers.
    cache: Cache,
    layers: Vec<Option<Layer>>,
    /// The next build is one of several cameras' ([`SunShadows::forget`]): no layers.
    several: bool,
}

impl Default for SunShadows {
    fn default() -> Self {
        let none = Zones::plan(&Default::default(), &Camera::new(Vec3::ZERO), 1.0);
        // Nothing is drawn yet: every point is past the distance, so lit.
        let zones = Zones { distance: f32::NEG_INFINITY, ..none };
        let (cache, layers) = (Cache::default(), Vec::new());
        SunShadows {
            maps: Vec::new(),
            zones,
            spheres: Vec::new(),
            kept: Kept::default(),
            cache,
            layers,
            several: false,
        }
    }
}

impl SunShadows {
    /// Draws every zone of `camera`'s view (a picture `aspect` wide) of
    /// `scene` at `time`; `models` holds each object's model matrix then, in `scene.objects` order.
    pub fn build(
        &mut self,
        scene: &Scene,
        models: &[Mat4],
        (camera, aspect): (&Camera, f32),
        time: f32,
        threads: usize,
    ) {
        self.draw(scene, models, (camera, aspect), time, threads, Zones::casts);
    }

    /// [`SunShadows::build`], each zone drawing the casters `keeps` (zones,
    /// zone, sphere centre, radius) accepts.
    pub(super) fn draw(
        &mut self,
        scene: &Scene,
        models: &[Mat4],
        (camera, aspect): (&Camera, f32),
        time: f32,
        threads: usize,
        keeps: impl Fn(&Zones, usize, Vec3, f32) -> bool,
    ) {
        let mut zones = Zones::plan(&scene.env, camera, aspect);
        let count = zones.count;
        self.maps.truncate(count);
        self.layers.resize_with(count, || None);
        for (i, c) in zones.cascades[..count].iter().enumerate() {
            if !matches!(self.maps.get(i), Some(m) if m.size() == c.size) {
                // A new map holds nothing: no zone is kept from before it.
                self.kept.forget();
                self.maps.truncate(i);
                self.maps.push(ShadowMap::new(c.size));
                self.cache.new_map(i);
            }
        }
        let redraw = self.kept.plan(&mut zones, scene.env.step);
        self.zones = zones;
        self.cache.update(scene, models);
        self.spheres.clear();
        self.spheres.extend((0..scene.objects.len()).map(|i| sphere(scene, i, time).unwrap_or((Vec3::ZERO, -1.0))));
        // Several cameras' zones lie apart: a layer would be drawn whole for each.
        let budget = if std::mem::take(&mut self.several) { 0.0 } else { scene.env.shadow_cache };
        let on = still_plan::cached(&self.zones, budget);
        let cuts = super::surface::cuts(scene);
        let cells = |o: usize| (scene.objects[o].shadow_cells(), cuts.get(o).copied().flatten());
        let (zones, spheres) = (&self.zones, &self.spheres);
        for (i, map) in self.maps.iter_mut().enumerate().filter(|(i, _)| redraw[*i]) {
            let reaches = |o: usize| spheres[o].1 >= 0.0 && keeps(zones, i, spheres[o].0, spheres[o].1);
            let c = &zones.cascades[i];
            match self.cache.draw(i, zones, on[i], scene.meshes_id()) {
                Draw::Whole { clear } => {
                    self.layers[i] = None;
                    if clear {
                        map.touch_all();
                    }
                    let add = |g: &mut super::geometry::TriangleList| g.add_where(scene, models, reaches);
                    map.draw_grid(c.light_vp, (c.grid.drawing(&zones.sun_view), c.grid.offset()), threads, add, cells);
                }
                Draw::Layer { restore } => {
                    let cache = &self.cache;
                    let layer = match &mut self.layers[i] {
                        Some(l) if l.size() == c.size => l,
                        slot => slot.insert(Layer::new(c.size)),
                    };
                    let kept = |o: usize| spheres[o].1 >= 0.0 && zones.big_enough(i, spheres[o].1);
                    let still = |o: usize| kept(o) && cache.kind(i, o, zones) == Kind::Kept(true);
                    let moving = |o: usize| reaches(o) && cache.kind(i, o, zones) == Kind::Moving;
                    let add_still = |g: &mut super::geometry::TriangleList| g.add_where(scene, models, still);
                    let add_moving = |g: &mut super::geometry::TriangleList| g.add_where(scene, models, moving);
                    let plan = (&cache.zones[i], restore);
                    still_layer::draw(map, layer, plan, (c, &zones.sun_view), threads, add_still, add_moving, cells);
                }
            }
        }
    }

    /// The still casters as this renderer last saw them.
    #[cfg(test)]
    pub(super) fn cache(&self) -> &Cache {
        &self.cache
    }

    /// A renderer that has drawn nothing yet but sees the still casters as `other` does.
    #[cfg(test)]
    pub(super) fn fresh_like(other: &SunShadows) -> SunShadows {
        let mut fresh = SunShadows::default();
        fresh.cache.still = other.cache.still.clone();
        fresh
    }

    /// The zones last drawn.
    pub fn zones(&self) -> &Zones {
        &self.zones
    }

    /// Forgets the maps kept for later steps: the next build draws every
    /// zone (another camera's zones are about to be drawn), and without
    /// layers of still casters.
    pub fn forget(&mut self) {
        self.kept.forget();
        self.several = true;
    }

    /// Every texel of every zone's map, as bits.
    #[cfg(test)]
    pub(super) fn map_bits(&self) -> Vec<Vec<u32>> {
        self.maps.iter().take(self.zones.count).map(|m| m.depth_bits()).collect()
    }

    /// Zone `i`'s lookup at `world` with unit normal `n`: 0 shadowed to 1 lit.
    fn lookup(&self, i: usize, world: Vec3, n: Vec3) -> f32 {
        let c = &self.zones.cascades[i];
        let offsets = (c.normal_offset, c.bias);
        if c.widen == 0.0 {
            self.maps[i].sample(world, n, offsets)
        } else {
            self.maps[i].sample_wide(world, n, offsets, c.widen)
        }
    }

    /// How much sun reaches `world` (0 = fully shadowed, 1 = fully lit);
    /// `normal` is the surface's unit normal. Past the distance, lit.
    pub fn sample(&self, world: Vec3, normal: Vec3) -> f32 {
        let depth = self.zones.depth(world);
        let Some((i, next)) = self.zones.pick(depth) else { return 1.0 };
        let mut lit = self.lookup(i, world, normal);
        if next > 0.0 {
            lit = lit + (self.lookup(i + 1, world, normal) - lit) * next;
        }
        self.zones.faded(lit, depth)
    }

    /// [`SunShadows::sample`] for four points at once, bit for bit the same
    /// per lane: four lanes in one zone, outside its band and its fade, with
    /// the 3x3 box take the map's four-lane lookup; any others go one by one.
    pub fn sample4(&self, world: Vec3x4, normal: Vec3x4) -> F4 {
        let z = &self.zones;
        let depths: [f32; 4] = std::array::from_fn(|k| z.depth(world.lane(k)));
        if let Some((i, next)) = z.pick(depths[0]) {
            let c = &z.cascades[i];
            let same = depths.iter().all(|&d| z.pick(d) == Some((i, 0.0)) && d <= z.fade_from);
            if next == 0.0 && same && c.widen == 0.0 {
                return self.maps[i].sample4(world, normal, (c.normal_offset, c.bias));
            }
        }
        F4::new(std::array::from_fn(|k| self.sample(world.lane(k), normal.lane(k))))
    }
}

#[cfg(test)]
#[path = "sun_shadows_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "still_tests.rs"]
mod still_tests;
