//! The point lights and spotlights on the card: each camera's
//! [`LightGrid`] (`render::clusters`), uploaded as three typed buffers the
//! scene shaders read (t21 lamps, t22 each cluster's start and count, t23
//! the lists), so the card loops the same lights in the same order as the
//! CPU. A scene without any binds nothing and the shaders skip the loop
//! (`light_count` is 0). The renderers keep the buffers; here: the lamps,
//! each view's grid and the rows the shaders read.

use crate::render::clusters::LightGrid;
use crate::render::lights::Lamp;
use crate::render::spot_shadows::Tile;

/// Float4s per lamp: place and 1/range², aim and cone scale, color and
/// cone offset, shadow tile (-1: none) and how strongly it lights the fog.
const ROWS: usize = 4;

/// A lamp as the shaders read it.
pub fn rows(l: &Lamp) -> [[f32; 4]; ROWS] {
    let tile = l.shadow.map_or(-1.0, f32::from);
    [
        [l.at.x, l.at.y, l.at.z, l.inv_range2],
        [l.dir.x, l.dir.y, l.dir.z, l.scale],
        [l.color.x, l.color.y, l.color.z, l.offset],
        [tile, l.volume, 0.0, 0.0],
    ]
}

/// A frame's lights: where they are and each view's grid.
#[derive(Default)]
pub struct ViewLights {
    lamps: Vec<Lamp>,
    grid: LightGrid,
    /// The shadowed spots' tiles (`render::spot_shadows::plan`).
    tiles: Vec<Tile>,
}

impl ViewLights {
    /// Puts the scene's lights where they are at `time` and, with
    /// `shadows` on, plans the shadowed spots' tiles (once a frame).
    pub fn place(&mut self, scene: &crate::scene::Scene, time: f32, shadows: bool) {
        crate::render::lights::place(scene, time, &mut self.lamps);
        self.tiles.clear();
        if shadows && !self.lamps.is_empty() {
            crate::render::spot_shadows::plan(scene, time, &mut self.lamps, &mut self.tiles);
        }
    }

    /// This frame's shadowed spot tiles, in tile order.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// Where each shadowed spot is and how far it reaches.
    pub fn shadowed_spheres(&self) -> Vec<(crate::math::Vec3, f32)> {
        self.lamps.iter().filter(|l| l.shadow.is_some()).map(|l| (l.at, l.range)).collect()
    }

    /// Lists the lights of one camera's view (`aspect`: its width over
    /// height) for the card's upload; `None` when the frame has none.
    pub fn grid(&mut self, camera: &crate::camera::Camera, aspect: f32) -> Option<&LightGrid> {
        if self.lamps.is_empty() {
            return None;
        }
        self.grid.build(&self.lamps, camera, aspect);
        Some(&self.grid)
    }
}
