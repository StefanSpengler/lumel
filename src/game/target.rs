//! Where a camera's target is: its feet (the middle of its box's bottom, or
//! the player's feet) and its heading (the yaw its front faces), so cameras
//! can follow any object and turn with it (`turn-with`). Pure reads of the
//! world at a step's time; the found object is kept by ID so a camera looks
//! it up by name only once.

use super::{Game, ObjectId};
use crate::collision::EYE_HEIGHT;
use crate::control::Player;
use crate::math::{Aabb, Vec3, Vec4};

/// A target's feet and heading (radians, like a camera's yaw: 0 faces -Z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub feet: Vec3,
    pub heading: f32,
}

/// The target called `name` (`None`: the player) at `time`. A missing or
/// removed object falls back to the player's eyes, facing -Z.
pub fn anchor(game: &Game, player: &Player, name: Option<&str>, id: &mut Option<ObjectId>, time: f32) -> Anchor {
    let eyes = player.camera;
    let Some(name) = name else {
        return Anchor { feet: eyes.position - Vec3::new(0.0, EYE_HEIGHT, 0.0), heading: eyes.yaw };
    };
    let Some((b, heading)) = placed(game, name, id, time) else { return Anchor { feet: eyes.position, heading: 0.0 } };
    Anchor { feet: Vec3::new((b.min.x + b.max.x) * 0.5, b.min.y, (b.min.z + b.max.z) * 0.5), heading }
}

/// The box of the object called `name` at `time`, found once and kept in `id`.
pub fn box_of(game: &Game, name: &str, id: &mut Option<ObjectId>, time: f32) -> Option<Aabb> {
    placed(game, name, id, time).map(|(b, _)| b)
}

fn placed(game: &Game, name: &str, id: &mut Option<ObjectId>, time: f32) -> Option<(Aabb, f32)> {
    if !matches!(*id, Some(alive) if game.get(alive).is_some()) {
        *id = game.find(name);
    }
    let thing = game.get((*id)?)?;
    let m = thing.object.as_ref()?.model_matrix(time);
    let front = m.transform(Vec4::new(0.0, 0.0, -1.0, 0.0));
    // Facing straight up or down has no heading: keep 0.
    let heading = if front.x == 0.0 && front.z == 0.0 { 0.0 } else { front.x.atan2(-front.z) };
    Some((thing.local_box?.transformed(&m), heading))
}

/// `offset` (right, up, back) turned by `yaw` into the world.
pub fn turned(yaw: f32, offset: Vec3) -> Vec3 {
    let (s, c) = yaw.sin_cos();
    Vec3::new(c * offset.x - s * offset.z, offset.y, s * offset.x + c * offset.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offset_turns_with_the_heading() {
        let back = Vec3::new(0.0, 0.0, 2.0);
        assert_eq!(turned(0.0, back), back, "no heading: right, up, back are x, y, z");
        let right = turned(std::f32::consts::FRAC_PI_2, Vec3::new(1.0, 0.5, 0.0));
        // Facing +x (a quarter turn right), its right is +z.
        assert!((right - Vec3::new(0.0, 0.5, 1.0)).length() < 1e-6, "{right:?}");
    }
}
