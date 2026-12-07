//! The player's body as cameras show it: in a level with `camera` lines the
//! player is drawn, an upright stretched ball the size of the walking
//! capsule, standing where the eyes are. It is the last object of the drawn
//! scene, named "player", never solid and never touched. It is hidden while
//! the live camera is within its `fade-near` (a see-through fade would need
//! blending, which neither renderer has; hiding is exact on both).

use super::Game;
use crate::collision::{BODY_HEIGHT, BODY_RADIUS, EYE_HEIGHT};
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, Object, Scene};

/// The body's color: warm, so it stands out from grey floors and blue sky.
const COLOR: Vec3 = Vec3::new(0.95, 0.5, 0.2);

pub(super) struct Body {
    pub(super) object: Object,
    pub(super) hidden: bool,
}

impl Body {
    pub(super) fn new(scene: &mut Scene) -> Body {
        let mesh = scene.add_mesh(Mesh::uv_sphere(1.0, 16, 32));
        let mut object = Object::new(mesh, Material::matte(COLOR)).named("player");
        object.scale = Vec3::new(BODY_RADIUS, BODY_HEIGHT * 0.5, BODY_RADIUS);
        Body { object, hidden: true }
    }

    /// Where its centre is for eyes at `eyes`.
    fn center(eyes: Vec3) -> Vec3 {
        eyes - Vec3::new(0.0, EYE_HEIGHT - BODY_HEIGHT * 0.5, 0.0)
    }
}

impl Game {
    /// Stands the player's body with its eyes at `eyes` (the window does this
    /// for every frame, between steps). Nothing happens in a level without cameras.
    pub fn place_body(&mut self, eyes: Vec3) {
        let Some(body) = &mut self.body else { return };
        body.object.position = Body::center(eyes);
        if !body.hidden {
            let last = self.scene.objects.last_mut().expect("a shown body is the last object");
            last.position = body.object.position;
        }
    }

    /// Shows or hides the body, standing at `eyes`.
    pub(super) fn show_body(&mut self, eyes: Vec3, hidden: bool) {
        let Some(body) = &mut self.body else { return };
        if body.hidden != hidden {
            body.hidden = hidden;
            self.dirty = true;
            self.sync();
        }
        self.place_body(eyes);
    }
}
