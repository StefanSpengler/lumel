use super::*;
use crate::render::lights::{placed, shine as point_shine};
use crate::scene::Scene;

fn spec(r: f32) -> Spec {
    Spec { f0: Vec3::splat(0.04), a: r * r, a2: r * r * r * r, nov: 1.0 }
}

fn lamp_of(mut light: Light) -> Lamp {
    light.range = 1000.0;
    let mut scene = Scene::default();
    scene.lights.push(light);
    placed(&scene, 0.0)[0]
}

fn down(at: Vec3) -> Light {
    Light { brightness: 10.0, ..Light::point(at) }
}

/// What a lamp adds to the floor point under `x` metres to the side, looking straight down.
fn floor(lamp: &Lamp, x: f32, r: f32) -> Option<(Vec3, Vec3)> {
    point_shine(lamp, Vec3::new(x, 0.0, 0.0), Vec3::UP, Vec3::UP, &spec(r), &SpotShadows::default())
}

#[test]
fn a_size_of_zero_is_a_plain_light() {
    for shape in [LightShape::Sphere, LightShape::Disk, LightShape::Rect, LightShape::Tube] {
        let light = Light { shape, ..down(Vec3::new(0.0, 3.0, 0.0)) };
        assert!(Area::of(&light, Vec3::new(0.0, -1.0, 0.0)).is_none(), "{shape:?}");
        assert!(lamp_of(light).area.is_none());
    }
    // A rect or tube needs both numbers.
    let flat = Light { shape: LightShape::Rect, size: [1.0, 0.0], ..down(Vec3::ZERO) };
    assert!(Area::of(&flat, Vec3::UP).is_none());
}

#[test]
fn far_away_every_shape_is_the_point_light_it_replaces() {
    let point = lamp_of(Light { kind: crate::scene::LightKind::Point, ..down(Vec3::new(0.0, 20.0, 0.0)) });
    let (want_light, _) = floor(&point, 0.0, 0.5).unwrap();
    for (shape, size) in [
        (LightShape::Sphere, [0.2, 0.0]),
        (LightShape::Disk, [0.2, 0.0]),
        (LightShape::Rect, [0.4, 0.4]),
        (LightShape::Tube, [0.4, 0.2]),
    ] {
        let lamp = lamp_of(Light { shape, size, ..down(Vec3::new(0.0, 20.0, 0.0)) });
        let (got, _) = floor(&lamp, 0.0, 0.5).unwrap();
        assert!((got.x / want_light.x - 1.0).abs() < 0.03, "{shape:?}: {} vs {}", got.x, want_light.x);
    }
}

#[test]
fn a_huge_panel_sends_back_the_light_a_white_matte_surface_would() {
    // Radiance is pi * brightness / area; filling the sky above the surface gives exactly that.
    let lamp = lamp_of(Light { shape: LightShape::Rect, size: [2000.0, 2000.0], ..down(Vec3::new(0.0, 1.0, 0.0)) });
    let (light, _) = floor(&lamp, 0.0, 0.5).unwrap();
    let want = std::f32::consts::PI * 10.0 / (2000.0 * 2000.0);
    assert!((light.x / want - 1.0).abs() < 0.02, "{} vs {want}", light.x);
}

#[test]
fn a_panel_shines_one_way_unless_it_is_two_sided() {
    let above = Light { shape: LightShape::Rect, size: [1.0, 1.0], ..down(Vec3::new(0.0, 3.0, 0.0)) };
    assert!(floor(&lamp_of(above.clone()), 0.0, 0.5).is_some());
    // Facing up, the floor is behind it.
    let behind = Light { aim: Vec3::UP, ..above.clone() };
    assert!(floor(&lamp_of(behind.clone()), 0.0, 0.5).is_none(), "its back is dark");
    let both = Light { two_sided: true, ..behind };
    assert!(floor(&lamp_of(both), 0.0, 0.5).is_some(), "two-sided shines on both");
    // A ball or tube has no back.
    for shape in [LightShape::Sphere, LightShape::Tube] {
        let all = Light { shape, size: [0.5, 0.2], aim: Vec3::UP, ..above.clone() };
        assert!(floor(&lamp_of(all), 0.0, 0.5).is_some(), "{shape:?}");
    }
}

#[test]
fn a_bigger_panel_lights_more_of_the_floor_than_a_point() {
    let rect = lamp_of(Light { shape: LightShape::Rect, size: [4.0, 4.0], ..down(Vec3::new(0.0, 1.0, 0.0)) });
    let point = lamp_of(Light { kind: crate::scene::LightKind::Point, ..down(Vec3::new(0.0, 1.0, 0.0)) });
    let (r, _) = floor(&rect, 1.5, 0.5).unwrap();
    let (p, _) = floor(&point, 1.5, 0.5).unwrap();
    assert!(r.x > 0.0 && p.x > 0.0);
    // Under the panel's centre the panel is wide enough to be dimmer than the point's glare.
    let (rc, _) = floor(&rect, 0.0, 0.5).unwrap();
    let (pc, _) = floor(&point, 0.0, 0.5).unwrap();
    assert!(rc.x < pc.x, "{} vs {}", rc.x, pc.x);
}

#[test]
fn a_glossy_floor_shows_the_panel_in_its_highlight() {
    // Viewed along the mirror direction of the panel's centre, a smooth floor shines brightly; far from it, little.
    let lamp = lamp_of(Light { shape: LightShape::Rect, size: [1.0, 1.0], ..down(Vec3::new(0.0, 2.0, 0.0)) });
    let point = Vec3::ZERO;
    let toward = Vec3::new(0.0, 2.0, 0.0).normalize();
    let eye = |x: f32| Vec3::new(x, 2.0, 0.0).normalize();
    let at = |v: Vec3| {
        let spec = Spec { f0: Vec3::splat(0.04), a: 0.04, a2: 0.0016, nov: v.y };
        point_shine(&lamp, point, Vec3::UP, v, &spec, &SpotShadows::default()).unwrap().1.x
    };
    let (head_on, off) = (at(toward), at(eye(3.0)));
    assert!(head_on > 4.0 * off, "{head_on} vs {off}");
}

/// The same light summed by brute force: points over the rect, each one a point light of its share.
fn brute(lamp: &Lamp, a: &Area, world: Vec3, n: Vec3, v: Vec3, s: &Spec) -> (f32, f32) {
    let up = lamp.dir.cross(a.right);
    let steps = 120;
    let (mut diffuse, mut shiny) = (0.0f64, 0.0f64);
    for j in 0..steps {
        for i in 0..steps {
            let (u, w) = ((i as f32 + 0.5) / steps as f32 * 2.0 - 1.0, (j as f32 + 0.5) / steps as f32 * 2.0 - 1.0);
            let p = lamp.at + a.right * (u * a.half[0]) + up * (w * a.half[1]);
            let to = p - world;
            let d2 = to.dot(to);
            let l = to * (1.0 / d2.sqrt());
            let (nl, cos_l) = (n.dot(l), -l.dot(lamp.dir));
            if nl <= 0.0 || cos_l <= 0.0 {
                continue;
            }
            // The share of the brightness this piece of the area carries, as a point light at it.
            let share = lamp.color.x / (steps * steps) as f32 * cos_l / d2 * (4.0 * a.half[0] * a.half[1] / a.area());
            let h = (l + v).normalize();
            let (noh, voh) = (n.dot(h).max(0.0), v.dot(h).max(0.0));
            let nxh = n.cross(h);
            let spec =
                crate::render::brdf::d_ggx_pi(noh, nxh.dot(nxh), s.a) * crate::render::brdf::v_smith(s.nov, nl, s.a2);
            let fresnel = s.f0.x + (1.0 - s.f0.x) * crate::render::brdf::schlick_weight(voh);
            diffuse += (share * nl) as f64;
            shiny += (share * nl * spec * fresnel) as f64;
        }
    }
    (diffuse as f32, shiny as f32)
}

#[test]
fn the_panels_light_and_highlight_match_a_sum_over_its_area() {
    let light = Light { shape: LightShape::Rect, size: [2.0, 1.0], ..down(Vec3::new(0.0, 2.0, 0.0)) };
    let lamp = lamp_of(light);
    let area = lamp.area.unwrap();
    let n = Vec3::UP;
    for (r, eye) in [(0.9f32, 0.0f32), (0.5, 1.0), (0.3, 2.5), (0.2, -2.0)] {
        for x in [0.0f32, 0.8, -1.5] {
            let world = Vec3::new(x, 0.0, 0.3);
            let v = (Vec3::new(eye, 2.5, -0.5) - world).normalize();
            let s = Spec { f0: Vec3::splat(0.04), a: r * r, a2: r * r * r * r, nov: v.y };
            let (d, h) = brute(&lamp, &area, world, n, v, &s);
            let (got_d, got_h) = point_shine(&lamp, world, n, v, &s, &SpotShadows::default()).unwrap();
            assert!((got_d.x / d - 1.0).abs() < 0.02, "light r{r} eye{eye} x{x}: {} vs {d}", got_d.x);
            // Within 12% where the highlight counts; in its faint tails (under 1% of the light) the fitted lobe runs a little wide.
            let close = (got_h.x - h).abs() <= 0.12 * h + 0.01 * d;
            assert!(close, "highlight r{r} eye{eye} x{x}: {} vs {h}, light {d}", got_h.x);
        }
    }
}
