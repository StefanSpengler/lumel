//! The cache's plan: the budget, what a moved map draws again, the pages a
//! change marks, and what starts a layer over.

use super::*;
use crate::camera::Camera;
use crate::scene::Environment;

fn zones(env: &Environment, at: Vec3) -> Zones {
    Zones::plan(env, &Camera::new(at), 16.0 / 9.0)
}

#[test]
fn zones_keep_a_layer_nearest_first_while_they_fit() {
    let env = Environment::default();
    let z = zones(&env, Vec3::ZERO);
    assert_eq!(layer_bytes(2048), 16 << 20, "16 MiB at 2048");
    assert_eq!(cached(&z, 64.0), [true; 4]);
    assert_eq!(cached(&z, 40.0), [true, true, false, false]);
    assert_eq!(cached(&z, 0.0), [false; 4]);
    let scaled = Environment { shadow_zone_scale: [1.0, 0.5, 0.5, 0.5], ..env };
    assert_eq!(cached(&zones(&scaled, Vec3::ZERO), 28.0), [true, true, true, true], "16 + 3 x 4 MiB");
}

#[test]
fn a_moved_map_draws_only_the_strips_it_moved_onto() {
    let env = Environment { shadow_resolution: 512, ..Environment::default() };
    let sun_view = zones(&env, Vec3::ZERO).sun_view;
    let mut cache = ZoneCache::default();
    let a = zones(&env, Vec3::ZERO).cascades[0];
    assert!(cache.plan(&a, &sun_view, 1), "new");
    assert_eq!(cache.rects, [[0, 0, 512, 512]]);
    assert!(!cache.plan(&a, &sun_view, 1), "the same place");
    assert!(cache.rects.is_empty());
    // A few metres on: the map moves by whole blocks; the strips it moved onto are drawn.
    let b = zones(&env, Vec3::new(0.7, 0.5, -0.4)).cascades[0];
    let (dx, dy) = (b.grid.origin[0] - a.grid.origin[0], b.grid.origin[1] - a.grid.origin[1]);
    assert!((dx, dy) != (0, 0) && dx % 3 == 0 && dy % 3 == 0, "{dx} {dy}");
    assert!(cache.plan(&b, &sun_view, 1));
    let area: usize = cache.rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
    assert_eq!(area, 512 * (dx.unsigned_abs() + dy.unsigned_abs()) as usize);
    // Another scene's meshes, or far away: whole.
    assert!(cache.plan(&b, &sun_view, 2) && cache.rects == [[0, 0, 512, 512]]);
    let far = zones(&env, Vec3::new(500.0, 0.0, 0.0)).cascades[0];
    assert!(cache.plan(&far, &sun_view, 2) && cache.rects == [[0, 0, 512, 512]]);
}

#[test]
fn a_change_marks_the_pages_under_its_sphere_and_too_many_draw_it_whole() {
    let env = Environment { shadow_resolution: 1024, ..Environment::default() };
    let z = zones(&env, Vec3::ZERO);
    let c = z.cascades[1];
    let mut cache = ZoneCache::default();
    cache.plan(&c, &z.sun_view, 1);
    let mut still = Still::default();
    still.changed.push((Vec3::new(1.0, 0.0, -20.0), 0.5));
    cache.note(&still);
    assert!(!cache.plan(&c, &z.sun_view, 1));
    // A small sphere: one page, or the few it straddles, cut to the map.
    let area: usize = cache.rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
    assert!(!cache.rects.is_empty() && area <= 4 * 128 * 128, "{:?}", cache.rects);
    let r = c.grid.footprint(&z.sun_view, Vec3::new(1.0, 0.0, -20.0), 0.5);
    assert!(cache.touches(&r, c.grid.origin));
    let away = c.grid.footprint(&z.sun_view, Vec3::new(-60.0, 0.0, -20.0), 0.5);
    assert!(!cache.touches(&away, c.grid.origin));
    // Too many changes before the zone draws again: it draws whole.
    still.changed = vec![(Vec3::ZERO, 1.0); MOST_PENDING + 1];
    cache.note(&still);
    cache.plan(&c, &z.sun_view, 1);
    assert_eq!(cache.rects, [[0, 0, 1024, 1024]]);
    // A big change: most pages, so all of them once.
    still.changed = vec![(Vec3::new(0.0, 0.0, -20.0), 200.0)];
    cache.note(&still);
    cache.plan(&c, &z.sun_view, 1);
    assert_eq!(cache.rects, [[0, 0, 1024, 1024]]);
}
