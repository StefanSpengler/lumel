//! The world's walk map (`nav` makes and searches it): built when a scene
//! with `walkmap` lines loads, from its solids as they are then. Walkers,
//! physics bodies and templates are left out (they move, or aren't there);
//! a floor's cost comes from its tags (`walkmap avoid`, `walkmap cost`).
//!
//! Solids tagged `blocker` are watched: at the end of every step, after
//! everything moved, each one whose box changed (moved, turned, sized,
//! made solid or not, spawned, removed, tagged or untagged) has the columns
//! under where it was and where it is now made again, so the next step's
//! routes go round it. Other solids that move later are not followed.
//!
//! Questions (`route`, `reachable`, `closest_walkable`; scripts ask them
//! through `script_host.rs`) are answered at once, in the step that asks.
//! `shot --view walkmap` draws the cells and a route over the picture
//! ([`Game::show_walkmap`]), on both renderers, since they are objects.

use super::Game;
use crate::collision::{boxes_meet, Shape};
use crate::math::{Aabb, Vec3};
use crate::mesh::{Mesh, Vertex};
use crate::nav::{Route, Settings, Source, WalkMap};
use crate::scene::{Material, Object};

/// The tag that makes a solid one the walk map follows.
pub const BLOCKER: &str = "blocker";

/// The walk map and what the game keeps with it.
pub(super) struct Walkmap {
    map: WalkMap,
    /// Tags routes never step on, and tags with their cost.
    avoid: Vec<String>,
    cost: Vec<(String, u8)>,
    /// The blockers and the box each had when the map last saw it, by slot.
    blockers: Vec<(u32, Aabb)>,
    /// What `show_walkmap` drew, added to the drawn scene after the objects.
    pub(super) drawing: Vec<Object>,
}

/// The world's solids as the map sees them.
struct Solids<'a> {
    game: &'a Game,
    avoid: Vec<u8>,
    cost: Vec<(u8, u8)>,
}

impl Game {
    /// The shape `slot` adds to the walk map now, if any: a live, solid,
    /// still thing (no walker, body or template) that a walker in the
    /// layer `default` collides with (one map serves every walker; one with
    /// its own collides-with still walks by its own mask).
    fn map_shape(&self, slot: u32) -> Option<Shape> {
        let t = self.slots.get(slot as usize)?.thing.as_ref()?;
        if t.walker > 0 || t.is_body() || t.template || !crate::collision::Filter::DEFAULT.meets(t.filter()) {
            return None;
        }
        t.shape(self.rules.time)
    }

    fn map_source(&self, w: &Walkmap) -> Solids<'_> {
        let tags = &self.tags;
        let avoid = w.avoid.iter().filter_map(|t| tags.find(t)).collect();
        let cost = w.cost.iter().filter_map(|(t, n)| Some((tags.find(t)?, *n))).collect();
        Solids { game: self, avoid, cost }
    }

    /// Where every blocker is now, by slot.
    fn blockers_now(&self) -> Vec<(u32, Aabb)> {
        let Some(tag) = self.tags.find(BLOCKER) else { return Vec::new() };
        let slots = self.tags.slots(tag);
        slots.iter().filter_map(|&s| Some((s, self.map_shape(s)?.bounds()))).collect()
    }

    /// Makes the scene's walk map, if it asks for one.
    pub(super) fn load_walkmap(&mut self, ask: Option<crate::scene_file::walkmap::WalkmapAsk>) -> Result<(), String> {
        let Some(ask) = ask else { return Ok(()) };
        let mut area: Option<Aabb> = None;
        for slot in 0..self.slots.len() as u32 {
            let Some(b) = self.map_shape(slot).map(|s| s.bounds()) else { continue };
            area = Some(area.map_or(b, |a| Aabb::new(a.min.min(b.min), a.max.max(b.max))));
        }
        let area = area.unwrap_or(Aabb::new(Vec3::ZERO, Vec3::ZERO));
        let mut w = Walkmap {
            map: empty(ask.settings),
            avoid: ask.avoid,
            cost: ask.cost,
            blockers: Vec::new(),
            drawing: Vec::new(),
        };
        let source = self.map_source(&w);
        w.map = WalkMap::build(ask.settings, area, &source).map_err(|e| format!("walkmap: {e}"))?;
        w.blockers = self.blockers_now();
        self.walkmap = Some(Box::new(w));
        Ok(())
    }

    /// The end of a step: the columns around each blocker that changed are made again.
    pub(super) fn follow_blockers(&mut self) {
        let Some(mut w) = self.walkmap.take() else { return };
        let now = self.blockers_now();
        if now != w.blockers {
            // Tag lists are sorted by slot. Merge once, retaining old and
            // new footprints separately for long-distance teleports.
            let mut areas = Vec::new();
            let mut old = w.blockers.iter().copied().peekable();
            for &(slot, b) in &now {
                while old.peek().is_some_and(|&(i, _)| i < slot) {
                    areas.push(old.next().unwrap().1);
                }
                if old.peek().is_some_and(|&(i, _)| i == slot) {
                    let before = old.next().unwrap().1;
                    if before == b {
                        continue;
                    }
                    if crate::collision::boxes_meet(&before, &b) {
                        areas.push(Aabb::new(before.min.min(b.min), before.max.max(b.max)));
                        continue;
                    }
                    areas.push(before);
                }
                areas.push(b);
            }
            areas.extend(old.map(|(_, b)| b));
            let source = self.map_source(&w);
            for area in areas {
                w.map.rebuild(&area, &source);
            }
            w.blockers = now;
        }
        self.walkmap = Some(w);
    }

    fn walkmap_mut(&mut self) -> Result<&mut Walkmap, String> {
        self.walkmap.as_deref_mut().ok_or_else(|| "this scene has no walk map (add a walkmap line)".to_string())
    }

    /// The route from `from` to `to` for a walker that must also never step
    /// on objects with any tag in `avoid` (see `nav`): its points, empty
    /// when `from` is not on the map.
    pub fn route(&mut self, from: Vec3, to: Vec3, avoid: &[String]) -> Result<Route, String> {
        let tags: Vec<u8> = avoid.iter().filter_map(|t| self.tags.find(t)).collect();
        let w = self.walkmap.as_deref_mut().ok_or("this scene has no walk map (add a walkmap line)")?;
        let sets = &self.tags;
        Ok(w.map.route(from, to, &|owner| tags.iter().any(|&t| sets.set_of(owner).has(t))))
    }

    /// Whether a walker at `from` can walk to `to` at all.
    pub fn reachable(&mut self, from: Vec3, to: Vec3) -> Result<bool, String> {
        Ok(self.walkmap_mut()?.map.reachable(from, to))
    }

    /// The walkable point nearest `p` (within 8 m), if any.
    pub fn closest_walkable(&mut self, p: Vec3) -> Result<Option<Vec3>, String> {
        let map = &self.walkmap_mut()?.map;
        Ok(map.closest(p).map(|n| map.point(n)))
    }

    /// The walk map's settings and how many cells it has, if the scene has one.
    pub fn walkmap_info(&self) -> Option<(Settings, usize)> {
        self.walkmap.as_ref().map(|w| (w.map.settings, w.map.cell_count()))
    }

    /// Draws the walk map's cells over the scene (plain ground green-blue,
    /// dearer ground amber) and, if `route` asks, the route between its two
    /// points (orange): objects kept with the map and added to the drawn
    /// scene after the world's own every time it is made again, so any
    /// renderer draws them, in every later frame too. Returns the route.
    pub fn show_walkmap(&mut self, route: Option<(Vec3, Vec3)>) -> Result<Option<Route>, String> {
        let found = match route {
            Some((a, b)) => Some(self.route(a, b, &[])?),
            None => None,
        };
        let map = &self.walkmap_mut()?.map;
        let half = map.settings.cell * 0.5;
        let (mut plain, mut dear) = (Mesh::default(), Mesh::default());
        for (_, p, cost) in map.cells() {
            let mesh = if cost > 1 { &mut dear } else { &mut plain };
            quad(mesh, [p + Vec3::new(-half, 0.03, -half), p + Vec3::new(half, 0.03, -half)], 2.0 * half);
        }
        let mut path = Mesh::default();
        for pair in found.iter().flat_map(|r| r.points.windows(2)) {
            ribbon(&mut path, pair[0] + Vec3::new(0.0, 0.08, 0.0), pair[1] + Vec3::new(0.0, 0.08, 0.0), 0.15);
        }
        let colors =
            [(plain, Vec3::new(0.1, 0.75, 0.6)), (dear, Vec3::new(0.95, 0.65, 0.1)), (path, Vec3::new(1.0, 0.3, 0.05))];
        let mut drawing = Vec::new();
        for (mesh, color) in colors {
            if mesh.triangles.is_empty() {
                continue;
            }
            let id = self.scene.add_mesh(mesh);
            let mut o = Object::new(id, Material::matte(color));
            o.casts_shadow = false;
            o.name = "walkmap".into();
            drawing.push(o);
        }
        self.walkmap_mut()?.drawing = drawing;
        self.dirty = true;
        self.sync();
        Ok(found)
    }
}

/// An empty map, held while the real one is built.
fn empty(settings: Settings) -> WalkMap {
    struct Nothing;
    impl Source for Nothing {
        fn near(&self, _: &Aabb, out: &mut Vec<(u32, Shape)>) {
            out.clear();
        }
        fn cost(&self, _: u32) -> Option<u8> {
            Some(1)
        }
    }
    WalkMap::build(settings, Aabb::new(Vec3::ZERO, Vec3::ZERO), &Nothing).expect("one column always builds")
}

/// A flat rectangle facing up: its near edge from `edge[0]` to `edge[1]`, `depth` deep along +z.
fn quad(mesh: &mut Mesh, edge: [Vec3; 2], depth: f32) {
    let d = Vec3::new(0.0, 0.0, depth);
    face(mesh, [edge[0], edge[0] + d, edge[1] + d, edge[1]]);
}

/// A flat strip `width` wide from `a` to `b`, facing up.
fn ribbon(mesh: &mut Mesh, a: Vec3, b: Vec3, width: f32) {
    let along = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
    if along.length() == 0.0 {
        return;
    }
    let side = Vec3::new(-along.z, 0.0, along.x).normalize() * (width * 0.5);
    face(mesh, [a - side, b - side, b + side, a + side]);
}

/// Four corners as two triangles, wound to face up.
fn face(mesh: &mut Mesh, corners: [Vec3; 4]) {
    let n = mesh.vertices.len() as u32;
    let facing_up = (corners[1] - corners[0]).cross(corners[2] - corners[0]).y >= 0.0;
    mesh.vertices.extend(corners.iter().map(|&pos| Vertex { pos, normal: Vec3::UP }));
    let order = if facing_up { [[0, 1, 2], [0, 2, 3]] } else { [[0, 2, 1], [0, 3, 2]] };
    mesh.triangles.extend(order.map(|t| t.map(|i| n + i)));
}

impl Source for Solids<'_> {
    fn near(&self, area: &Aabb, out: &mut Vec<(u32, Shape)>) {
        out.clear();
        let mut slots = Vec::new();
        self.game.solids.slots_near(area, false, &mut slots);
        out.extend(slots.into_iter().filter_map(|s| {
            let shape = self.game.map_shape(s)?;
            boxes_meet(&shape.bounds(), area).then_some((s, shape))
        }));
    }

    fn cost(&self, slot: u32) -> Option<u8> {
        let set = self.game.tags.set_of(slot);
        if self.avoid.iter().any(|&t| set.has(t)) {
            return None;
        }
        Some(self.cost.iter().filter(|(t, _)| set.has(*t)).map(|(_, n)| *n).max().unwrap_or(1))
    }
}
