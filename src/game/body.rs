//! The player's body as cameras show it: in a scene with `camera` lines the
//! player is drawn, an upright stretched ball the size of the walking
//! capsule (`player-height`, `player-radius`), in `player-color`, standing
//! where the eyes are (`player-eye-height` above its feet). It is the last
//! object of the drawn scene, named "player", never solid and never touched.
//! It is hidden while the live camera is within its `fade-near` (a
//! see-through fade would need blending, which neither renderer has; hiding
//! is exact on both).

use super::Game;
use crate::control::walk::WalkSettings;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, Object, Scene};

/// The body's color: warm, so it stands out from grey floors and blue sky (`player-color`'s default).
pub(super) const COLOR: Vec3 = Vec3::new(0.95, 0.5, 0.2);

pub(super) struct Body {
    pub(super) object: Object,
    pub(super) hidden: bool,
}

impl Body {
    pub(super) fn new(scene: &mut Scene, feel: &WalkSettings, color: Vec3) -> Body {
        let mesh = scene.add_mesh(Mesh::uv_sphere(1.0, 16, 32));
        let mut object = Object::new(mesh, Material::matte(color)).named("player");
        object.scale = Body::scale(feel);
        Body { object, hidden: true }
    }

    fn scale(feel: &WalkSettings) -> Vec3 {
        Vec3::new(feel.radius, feel.height * 0.5, feel.radius)
    }

    /// Where its centre is for eyes at `eyes`.
    fn center(eyes: Vec3, feel: &WalkSettings) -> Vec3 {
        eyes - Vec3::new(0.0, feel.eye_height - feel.height * 0.5, 0.0)
    }
}

impl Game {
    /// Stands the player's body with its eyes at `eyes` (the window does this
    /// for every frame, between steps). Nothing happens in a scene without cameras.
    pub fn place_body(&mut self, eyes: Vec3) {
        let Some(body) = &mut self.body else { return };
        body.object.position = Body::center(eyes, &self.scene_props.feel);
        if !body.hidden {
            let last = self.scene.objects.last_mut().expect("a shown body is the last object");
            last.position = body.object.position;
        }
    }

    /// Shows or hides the body, standing at `eyes`, in the size and color the scene now says.
    pub(super) fn show_body(&mut self, eyes: Vec3, hidden: bool) {
        let (feel, color) = (&self.scene_props.feel, self.scene_props.player_color);
        let Some(body) = &mut self.body else { return };
        let scale = Body::scale(feel);
        let looks = body.object.scale != scale || body.object.material.color != color;
        if body.hidden != hidden || looks {
            (body.hidden, body.object.scale, body.object.material.color) = (hidden, scale, color);
            self.dirty = true;
            self.sync();
        }
        self.place_body(eyes);
    }
}
