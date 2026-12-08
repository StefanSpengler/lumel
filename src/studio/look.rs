//! The scene view: flying its camera while editing (and while the game plays in a separate window) (hold the right button
//! over the view: the mouse turns, W A S D move, Q and E go down and up,
//! Shift is faster; the wheel moves forward and back), framing the
//! selection (F) and picking what a click in the view hits. The marks
//! drawn over the view are `marks.rs`.
//!
//! Picking tests the ray under the mouse against each object's box as
//! drawn, and a 0.4 m box around objects without a shape (lights), and
//! takes the nearest. Boxes are exact for boxes and close for the rest.

use super::input::{self, Input};
use super::Studio;
use lumel::camera::Camera;
use lumel::math::{Aabb, Vec3};

/// Metres a second the view flies, and how much faster with Shift.
const SPEED: f32 = 5.0;
const FAST: f32 = 4.0;
/// Radians the view turns per mouse count, and metres per wheel notch.
const TURN: f32 = 0.004;
const WHEEL: f32 = 0.75;
/// The box around an object that has no shape.
const BARE: f32 = 0.2;

/// The camera the view shows now: the game's while it plays in the view.
pub fn view_camera(s: &Studio) -> Camera {
    match &s.playing {
        Some(p) if !s.separate() => s.game.view(&p.player),
        _ => s.camera,
    }
}

/// The view's box in picture pixels (x0, y0, x1, y1), as the UI lays it out now.
pub fn view_rect(s: &Studio) -> Option<[i32; 4]> {
    let values = lumel::ui::Values::of(&s.store);
    let laid = lumel::ui::layout(&s.ui, &s.state, s.size, &values);
    lumel::ui::view::view_box(&s.ui, &laid)
}

pub(super) fn aspect(rect: [i32; 4]) -> f32 {
    (rect[2] - rect[0]).max(1) as f32 / (rect[3] - rect[1]).max(1) as f32
}

/// The right button flies the view while editing.
pub fn fly(s: &mut Studio, input: &Input, typing: bool) {
    let over_view = |s: &Studio| match (s.state.pointer, view_rect(s)) {
        (Some([x, y]), Some([x0, y0, x1, y1])) => (x0..x1).contains(&(x as i32)) && (y0..y1).contains(&(y as i32)),
        _ => false,
    };
    if input.right_down && over_view(s) {
        s.flying = true;
    }
    if input.right_up {
        s.flying = false;
    }
    // While the game plays in the view the keys are its; in a separate window the view still flies.
    if s.playing.is_some() && !s.separate() {
        return;
    }
    let step = 1.0 / lumel::control::STEPS_PER_SECOND as f32;
    if s.flying {
        s.camera.rotate(input.look[0] as f32 * TURN, -input.look[1] as f32 * TURN);
        let held = |bit: u8| input.held & bit != 0;
        let speed = SPEED * step * if held(input::FAST) { FAST } else { 1.0 };
        let (f, r) = (s.camera.forward(), s.camera.right());
        let mut by = Vec3::ZERO;
        let moves = [(input::W, f), (input::S, -f), (input::D, r), (input::A, -r), (input::UP, Vec3::UP)];
        for (bit, dir) in moves.into_iter().chain([(input::DOWN, -Vec3::UP)]) {
            if held(bit) {
                by += dir;
            }
        }
        s.camera.position += by * speed;
    } else if input.wheel != 0 && !typing && over_view(s) {
        s.camera.position += s.camera.forward() * (input.wheel as f32 * WHEEL);
    }
}

/// What the game gets while it plays: the fly keys as its keys, and the mouse turns while the right button is down.
pub fn game_input(input: &Input, typing: bool, flying: bool, sensitivity: f32) -> lumel::control::Input {
    use lumel::control::Key;
    let mut out = lumel::control::Input::default();
    if typing {
        return out;
    }
    let keys = [
        (input::W, Key::W),
        (input::A, Key::A),
        (input::S, Key::S),
        (input::D, Key::D),
        (input::UP, Key::Space),
        (input::DOWN, Key::Q),
        (input::FAST, Key::Shift),
    ];
    for (bit, key) in keys {
        if input.held & bit != 0 {
            out = out.hold(key);
        }
    }
    if flying {
        // Thousandths of a degree, as the window's mouse turns.
        let per = sensitivity * 1000.0;
        out.turn = [(input.look[0] as f32 * per) as i32, (-input.look[1] as f32 * per) as i32];
    }
    out
}

/// The box each named object is drawn in (a small box for one without a shape).
pub(super) fn bounds(s: &Studio, name: &str) -> Option<Aabb> {
    let scene = s.game.scene();
    let time = s.playing.as_ref().map_or(0.0, |p| p.player.time());
    if let Some(i) = scene.objects.iter().position(|o| &*o.name == name) {
        return scene.object_bounds(i, time);
    }
    let (_, thing) = s.game.things().find(|(_, t)| t.name == name)?;
    let r = Vec3::new(BARE, BARE, BARE);
    Some(Aabb { min: thing.at - r, max: thing.at + r })
}

/// F: the view camera moves back along its direction until the selection fits.
pub fn frame_selected(s: &mut Studio) {
    if s.playing.is_some() {
        return;
    }
    let boxes: Vec<Aabb> = s.selected.iter().filter_map(|n| bounds(s, n)).collect();
    let Some(all) = Aabb::around(boxes.iter().flat_map(|b| [b.min, b.max])) else { return };
    let rect = view_rect(s).unwrap_or([0, 0, s.size.0 as i32, s.size.1 as i32]);
    let framed = Camera::framing(all.center(), all.radius(), -s.camera.forward(), aspect(rect));
    (s.camera.position, s.camera.yaw, s.camera.pitch) = (framed.position, framed.yaw, framed.pitch);
}

/// A click in the view selects the nearest object under the mouse (Ctrl adds it; nothing hit clears).
pub fn pick(s: &mut Studio, ctrl: bool) {
    if over_a_control(s) {
        return;
    }
    let Some((_, best)) = under_mouse(s) else { return };
    match best {
        Some(name) => s.select(&name, ctrl, false),
        None if !ctrl => s.selected.clear(),
        None => {}
    }
}

/// The ray under the mouse in the view (from, direction) and the nearest object it hits;
/// `None` when the mouse is not over the view.
pub fn under_mouse(s: &Studio) -> Option<((Vec3, Vec3), Option<String>)> {
    let (Some([x, y]), Some(rect)) = (s.state.pointer, view_rect(s)) else { return None };
    let [x0, y0, x1, y1] = rect;
    if !((x0..x1).contains(&(x as i32)) && (y0..y1).contains(&(y as i32))) {
        return None;
    }
    let ndc_x = ((x as f32 + 0.5 - x0 as f32) / (x1 - x0).max(1) as f32) * 2.0 - 1.0;
    let ndc_y = 1.0 - ((y as f32 + 0.5 - y0 as f32) / (y1 - y0).max(1) as f32) * 2.0;
    let (from, dir) = view_camera(s).ray(aspect(rect), ndc_x, ndc_y);
    let mut best: Option<(f32, String)> = None;
    for o in &s.doc.file.objects {
        let Some(b) = bounds(s, &o.name) else { continue };
        if let Some(t) = hit(from, dir, &b) {
            if !best.as_ref().is_some_and(|(d, _)| t >= *d) {
                best = Some((t, o.name.clone()));
            }
        }
    }
    Some(((from, dir), best.map(|(_, n)| n)))
}

/// The mouse is on something drawn over the view (a floating bar, a button): a click there isn't a pick.
fn over_a_control(s: &Studio) -> bool {
    let mut at = s.state.under;
    while let Some(n) = at {
        let node = &s.ui.nodes[n];
        if node.view {
            return false;
        }
        if node.color.is_some_and(|c| c[3] > 0.0) || node.kind == lumel::ui::Kind::Button {
            return true;
        }
        at = node.parent;
    }
    false
}

/// Where a ray first enters a box (not counting a box it starts inside).
fn hit(from: Vec3, dir: Vec3, b: &Aabb) -> Option<f32> {
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for (o, d, lo, hi) in
        [(from.x, dir.x, b.min.x, b.max.x), (from.y, dir.y, b.min.y, b.max.y), (from.z, dir.z, b.min.z, b.max.z)]
    {
        if d.abs() < 1e-9 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (a, c) = ((lo - o) / d, (hi - o) / d);
        near = near.max(a.min(c));
        far = far.min(a.max(c));
    }
    (near <= far && near > 0.0).then_some(near)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_enters_the_nearest_face_and_misses_beside_it() {
        let b = Aabb { min: Vec3::new(-1.0, -1.0, -6.0), max: Vec3::new(1.0, 1.0, -4.0) };
        let forward = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(hit(Vec3::ZERO, forward, &b), Some(4.0));
        assert_eq!(hit(Vec3::new(3.0, 0.0, 0.0), forward, &b), None);
        assert_eq!(hit(Vec3::new(0.0, 0.0, -5.0), forward, &b), None, "inside it: not a hit");
    }
}
