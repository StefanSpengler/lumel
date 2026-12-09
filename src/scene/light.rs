//! Point lights and spotlights in the draw list: what each shines like and
//! where it is. A light is placed in the frame of a drawn object (it moves,
//! turns and scales with it at the frame's time) or in the world. The
//! renderers work out where each one is per frame (`render::lights`).
//!
//! Brightness is the light at 1 m (candela-like): how bright a surface 1 m
//! away facing it gets, so narrowing a spot's cone doesn't make it brighter.
//! It falls off with the square of the distance and fades smoothly to 0 at
//! `range` (no hard edge).

use crate::math::Vec3;

/// The most lights one camera's view shades: the first ones in scene order
/// (see `render::clusters`, "When there are too many").
pub const MAX_VIEW_LIGHTS: usize = 256;
/// The most lights one cluster (a piece of the view) shades, the first in scene order.
pub const MAX_CLUSTER_LIGHTS: usize = 64;
/// The most spotlights that cast shadows at once, the first in scene order.
pub const MAX_SHADOWED_SPOTS: usize = 8;
/// The widest a shadowed spot's cone may be, in degrees from its aim
/// (its shadow is drawn through one picture, which can't see 180 degrees).
pub const MAX_SHADOW_CONE: f32 = 89.0;

/// How a light shines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightKind {
    /// The same all round.
    Point,
    /// Along its aim, inside its cone.
    Spot,
}

impl LightKind {
    pub fn name(self) -> &'static str {
        match self {
            LightKind::Point => "point",
            LightKind::Spot => "spot",
        }
    }
}

/// The shape a light with a size gives light from (`render::area`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LightShape {
    /// A ball: the same all round.
    #[default]
    Sphere,
    /// A flat disk shining along the light's aim.
    Disk,
    /// A flat rectangle shining along the light's aim.
    Rect,
    /// A strip along the light's sideways direction, the same all round it.
    Tube,
}

impl LightShape {
    pub fn name(self) -> &'static str {
        match self {
            LightShape::Sphere => "sphere",
            LightShape::Disk => "disk",
            LightShape::Rect => "rect",
            LightShape::Tube => "tube",
        }
    }

    pub fn from_name(word: &str) -> Option<LightShape> {
        [LightShape::Sphere, LightShape::Disk, LightShape::Rect, LightShape::Tube]
            .into_iter()
            .find(|s| s.name() == word)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// What reports call it (the object's name).
    pub name: Box<str>,
    pub kind: LightKind,
    /// Linear RGB, 0 to 1.
    pub color: Vec3,
    /// The light at 1 m (candela-like).
    pub brightness: f32,
    /// Metres; it fades to nothing there.
    pub range: f32,
    /// A spot's full-strength cone and its edge, degrees from its aim (inner, outer).
    pub cone: [f32; 2],
    /// A spot casts shadows (`render::spot_shadows`).
    pub shadows: bool,
    /// Where it is, in `on`'s frame (or the world's).
    pub at: Vec3,
    /// Where a spot points, in the same frame (any length).
    pub aim: Vec3,
    /// The drawn object (index in `Scene::objects`) it moves with, if any.
    pub on: Option<u32>,
    /// How strongly it lights the fog's light volume (`render::fog_volume`), 0: not at all.
    pub volumetric: f32,
    /// What it gives light from once it has a size.
    pub shape: LightShape,
    /// Metres: radius (sphere, disk), width and height (rect), length and radius (tube);
    /// 0 0 is a point or spot, drawn exactly as without these fields.
    pub size: [f32; 2],
    /// A disk or rect shines out of both faces.
    pub two_sided: bool,
    /// Degrees a rect or tube is turned round its aim.
    pub roll: f32,
}

impl Light {
    /// A white point light at `at` in the world: brightness 10, range 10.
    pub fn point(at: Vec3) -> Light {
        Light {
            name: "".into(),
            kind: LightKind::Point,
            color: Vec3::ONE,
            brightness: 10.0,
            range: 10.0,
            cone: [30.0, 45.0],
            shadows: false,
            at,
            aim: Vec3::new(0.0, -1.0, 0.0),
            on: None,
            volumetric: 1.0,
            shape: LightShape::Sphere,
            size: [0.0; 2],
            two_sided: false,
            roll: 0.0,
        }
    }

    /// A white spot at `at` shining along `aim` with the default cone (30, 45).
    pub fn spot(at: Vec3, aim: Vec3) -> Light {
        Light { kind: LightKind::Spot, aim, ..Light::point(at) }
    }
}
