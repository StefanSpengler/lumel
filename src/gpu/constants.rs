//! What the shaders read each frame and each object: Rust mirrors of the
//! `Frame` constant buffer and the per-object `Instance` input in
//! `shaders.hlsl`, byte for byte (16-byte rows: a vec3 is followed by one
//! float to fill its row).

use crate::camera::Camera;
use crate::math::{Mat4, Vec3};
use crate::render::ambient::SkyLight;
use crate::render::clusters::LightGrid;
use crate::render::debug::object_color;
use crate::render::View;
use crate::scene::{Environment, Object, Pattern};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameConstants {
    pub view_proj: [f32; 16],
    /// What `vs_shadow` draws through: a sun zone's or a spot tile's matrix.
    pub light_vp: [f32; 16],
    pub eye: [f32; 3],
    /// 1: the lit pass reads the sun's share from the shadow mask (`shadow_mask.rs`), else 0.
    pub mask_on: f32,
    pub sun_dir: [f32; 3],
    /// What the light is times before it is stored (`Film::pre_scale`, a power of two).
    pub pre_exposure: f32,
    pub sun_color: [f32; 3],
    pub fog_density: f32,
    pub zenith: [f32; 3],
    pub shadows_on: f32,
    pub horizon: [f32; 3],
    pub view_mode: f32,
    pub ground_bounce: [f32; 3],
    pub ground_pad: f32,
    pub ray_forward: [f32; 3],
    pub width: f32,
    pub ray_right: [f32; 3],
    pub height: f32,
    pub ray_up: [f32; 3],
    /// 1 for an orthographic camera (the view direction is `ray_forward` everywhere), else 0.
    pub parallel: f32,
    /// The camera's viewport's top-left pixel in the window (`width` and `height` are its size).
    pub origin: [f32; 2],
    pub pad: [f32; 2],
    /// A world point's depth along the view (`LightGrid::depth_row`).
    pub depth_row: [f32; 4],
    /// The view's clusters: near, slice scale, how many lights (0: none), unused.
    pub clusters: [f32; 4],
    /// The fill light per channel (`Environment::ambient`), then unused.
    pub ambient: [f32; 4],
    /// What mirrored sky is times (`Environment::sky_reflect`), then unused.
    pub sky_reflect: [f32; 4],
    /// The sky's light as nine harmonics (`render::ambient::SkyLight::sh`), each then unused.
    pub sky_light: [[f32; 4]; 9],
    /// The fog's medium and light volume (`gpu/fog.rs`, [`fog_rows`]).
    pub fog: [[f32; 4]; 5],
}

/// The `fog_*` rows of the `Frame` constants: the camera's forward and the
/// volume's reach (0 when no volume is built: `volume` false), the
/// scattered light's colour and anisotropy, the albedo and falloff, height,
/// noise, its size and samples per slice, the grid.
pub fn fog_rows(env: &Environment, camera: &Camera, size: (usize, usize), volume: bool) -> [[f32; 4]; 5] {
    let fog = &env.fog;
    let (cols, rows, slices, samples) = crate::render::fog_volume::grid(env, size);
    let (f, s, a) = (camera.forward(), crate::render::fog::scatter(fog), fog.albedo);
    let far = if volume { fog.distance } else { 0.0 };
    [
        [f.x, f.y, f.z, far],
        [s.x, s.y, s.z, fog.anisotropy],
        [a.x, a.y, a.z, fog.falloff],
        [fog.height, fog.noise, fog.noise_size, samples as f32],
        [cols as f32, rows as f32, slices as f32, camera.far],
    ]
}

/// Whether a view builds the fog's light volume: the fog scatters light, a
/// perspective camera, the lit view (as `render::fog_volume::FogVolume::build`).
pub fn fog_volume_on(env: &Environment, camera: &Camera, view: View) -> bool {
    env.fog.volume(env.fog_density) && camera.parallel().is_none() && view == View::Lit
}

/// One drawn object, as the instanced vertex shaders read it (the `Instance`
/// input in `shaders.hlsl`, every field a float4).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Instance {
    /// The top three rows of the model matrix (the fourth is always 0, 0, 0, 1).
    pub model: [[f32; 4]; 3],
    /// The normal matrix's rows in xyz; the first w is the object's number
    /// (its row in the material table, `materials.rs`), the others 0.
    pub normal: [[f32; 4]; 3],
    /// Base color, then the pattern: the checker tile size (above 0), 0 for
    /// plain, [`MISSING`] or [`IMAGE`].
    pub albedo: [f32; 4],
    /// A checker's second color, then 0; or an image's tile U and V, its
    /// layer and its group (the texture array it is in).
    pub checker: [f32; 4],
    /// The `objects` debug view's color for this object, then 1 if images
    /// go by the mesh's UVs (0: projected from the object's sides).
    pub object_color: [f32; 4],
}

/// [`Instance::albedo`]'s w for the missing-image checker.
pub const MISSING: f32 = -1.0;
/// [`Instance::albedo`]'s w for an image.
pub const IMAGE: f32 = -2.0;

/// Where an object's image is on the card: its texture array (group) and
/// layer, or `None` when the image is missing or unusable.
pub type Slot = Option<(u32, u32)>;

pub struct FrameInputs<'a> {
    pub env: &'a Environment,
    pub camera: &'a Camera,
    pub view_proj: Mat4,
    /// Whether the sun's zones are drawn (their numbers are in `sun_shadows.rs`'s buffer).
    pub shadow: bool,
    pub view: View,
    /// The camera's picture: its size, and its top-left pixel in the window.
    pub size: (usize, usize),
    pub origin: (usize, usize),
    /// The view's point lights and spotlights, if the scene has any.
    pub lights: Option<&'a LightGrid>,
    /// The sky's light, up to date with `env`.
    pub sky: &'a SkyLight,
}

impl FrameConstants {
    pub fn new(f: &FrameInputs) -> Self {
        let (width, height) = f.size;
        let rays = f.camera.ray_basis(width as f32 / height as f32);
        let env = f.env;
        FrameConstants {
            view_proj: flat(&f.view_proj),
            light_vp: [0.0; 16],
            eye: v3(f.camera.position),
            mask_on: 0.0,
            sun_dir: v3(env.sun_dir),
            pre_exposure: f.camera.film.pre_scale(),
            sun_color: v3(env.sun_color),
            fog_density: env.fog_density,
            zenith: v3(env.zenith),
            shadows_on: if f.shadow { 1.0 } else { 0.0 },
            horizon: v3(env.horizon),
            view_mode: view_mode(f.view),
            ground_bounce: v3(env.ground_bounce),
            ground_pad: 0.0,
            ray_forward: v3(rays.forward),
            width: width as f32,
            ray_right: v3(rays.right),
            height: height as f32,
            ray_up: v3(rays.up),
            parallel: if f.camera.parallel().is_some() { 1.0 } else { 0.0 },
            origin: [f.origin.0 as f32, f.origin.1 as f32],
            pad: [0.0; 2],
            depth_row: f.lights.map_or([0.0; 4], |g| g.depth_row),
            clusters: f.lights.map_or([1.0, 1.0, 0.0, 0.0], |g| [g.near, g.slice_scale, g.lamps.len() as f32, 0.0]),
            ambient: [env.ambient.x, env.ambient.y, env.ambient.z, 0.0],
            sky_reflect: [env.sky_reflect.x, env.sky_reflect.y, env.sky_reflect.z, 0.0],
            sky_light: f.sky.sh.map(|c| [c.x, c.y, c.z, 0.0]),
            fog: fog_rows(env, f.camera, f.size, fog_volume_on(env, f.camera, f.view)),
        }
    }
}

/// Where an object is at `time`: the rows of [`Instance::model`] and
/// [`Instance::normal`] (normal w left 0). The same matrices as
/// `Object::model_matrix` and `Mat4::normal_matrix`, worked out straight from
/// the turn angles: several times quicker, which counts when thousands of
/// objects spin.
pub fn placement(object: &Object, time: f32) -> [[f32; 4]; 6] {
    let (r, s, p) = (object.rotation + object.spin * time, object.scale, object.position_at(time));
    if s.x == 0.0 || s.y == 0.0 || s.z == 0.0 || object.turns_by_slide() {
        // Flat: the normal matrix has no inverse; the general path gives it as zeros.
        // Turned by its slide (a physics body): no turn angles to work from.
        let model = object.model_matrix(time);
        let (m, n) = (model.m, model.normal_matrix().m);
        return [
            m[0],
            m[1],
            m[2],
            [n[0][0], n[0][1], n[0][2], 0.0],
            [n[1][0], n[1][1], n[1][2], 0.0],
            [n[2][0], n[2][1], n[2][2], 0.0],
        ];
    }
    let ((sx, cx), (sy, cy), (sz, cz)) = (r.x.sin_cos(), r.y.sin_cos(), r.z.sin_cos());
    // rotation_y * rotation_x * rotation_z, multiplied out.
    let turn = [
        [cy * cz + sy * sx * sz, -cy * sz + sy * sx * cz, sy * cx],
        [cx * sz, cx * cz, -sx],
        [-sy * cz + cy * sx * sz, sy * sz + cy * sx * cz, cy * cx],
    ];
    // Model = turn * scale (columns times s); normals = turn / scale (the inverse transpose).
    let model = |i: usize, t: f32| [turn[i][0] * s.x, turn[i][1] * s.y, turn[i][2] * s.z, t];
    let normal = |i: usize| [turn[i][0] / s.x, turn[i][1] / s.y, turn[i][2] / s.z, 0.0];
    [model(0, p.x), model(1, p.y), model(2, p.z), normal(0), normal(1), normal(2)]
}

impl Instance {
    /// Object number `index` placed by `rows` (from [`placement`]); `slot` is
    /// where its image is (ignored without one), and `uv` says its mesh has UVs.
    pub fn new(object: &Object, index: usize, rows: &[[f32; 4]; 6], slot: Slot, uv: bool) -> Self {
        let m = &object.material;
        let rgb = object_color(index);
        let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
        let with_w = |row: [f32; 4], w: f32| [row[0], row[1], row[2], w];
        let (pattern, checker) = match (m.pattern, slot) {
            (Pattern::Plain, _) => (0.0, [0.0; 4]),
            (Pattern::Checker(c), _) => (c.tile, [c.color.x, c.color.y, c.color.z, 0.0]),
            (Pattern::Texture(t), Some((group, layer))) => (IMAGE, [t.tile[0], t.tile[1], layer as f32, group as f32]),
            (Pattern::Texture(_), None) | (Pattern::Missing, _) => (MISSING, [0.0; 4]),
        };
        Instance {
            model: [rows[0], rows[1], rows[2]],
            // Below 2^24 an object's number is exact as a float.
            normal: [with_w(rows[3], index as f32), with_w(rows[4], 0.0), with_w(rows[5], 0.0)],
            albedo: [m.color.x, m.color.y, m.color.z, pattern],
            checker,
            object_color: [channel(16), channel(8), channel(0), if uv { 1.0 } else { 0.0 }],
        }
    }
}

/// The view number `ps_debug` switches on.
fn view_mode(view: View) -> f32 {
    match view {
        View::Lit => 0.0,
        View::Depth => 1.0,
        View::Normals => 2.0,
        View::Shadow => 3.0,
        View::Objects => 4.0,
        View::Cascades => 5.0,
        View::Roughness => 6.0,
        View::Motion => 7.0,
        View::Ao => 8.0,
        View::Contact => 9.0,
    }
}

pub fn flat(m: &Mat4) -> [f32; 16] {
    let r = &m.m;
    [
        r[0][0], r[0][1], r[0][2], r[0][3], r[1][0], r[1][1], r[1][2], r[1][3], r[2][0], r[2][1], r[2][2], r[2][3],
        r[3][0], r[3][1], r[3][2], r[3][3],
    ]
}

fn v3(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The bytes of a `#[repr(C)]` value made only of `f32`s, for uploading.
pub fn bytes_of<T: Copy>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_hlsl_constant_buffers() {
        // shaders.hlsl: Frame is 2 matrices + 28 rows of 16 bytes (the last 5 the fog's); Instance is 9 float4s.
        assert_eq!(std::mem::size_of::<FrameConstants>(), 128 + 28 * 16);
        assert_eq!(std::mem::size_of::<Instance>(), 9 * 16);
    }

    #[test]
    fn an_instance_carries_the_model_matrix_normals_and_material() {
        use crate::scene::{Material, MeshId, Scene};
        let mut scene = Scene::default();
        let mesh: MeshId = scene.add_mesh(crate::mesh::Mesh::cube(1.0));
        let material = Material::checker(Vec3::new(0.1, 0.2, 0.3), Vec3::new(0.4, 0.5, 0.6), 2.0).reflective(0.25);
        let object = Object::new(mesh, material).at(1.0, 2.0, 3.0).scaled(2.0, 2.0, 2.0);
        let i = Instance::new(&object, 0, &placement(&object, 0.0), None, false);
        assert_eq!(i.model[0], [2.0, 0.0, 0.0, 1.0]);
        assert_eq!(i.model[2], [0.0, 0.0, 2.0, 3.0]);
        assert_eq!([i.normal[0][3], i.normal[1][3], i.normal[2][3]], [0.0, 0.0, 0.0], "object 0's row");
        let later = Instance::new(&object, 70_000, &placement(&object, 0.0), None, false);
        assert_eq!(later.normal[0][3], 70_000.0, "its row in the material table, exact");
        assert_eq!((i.albedo, i.checker), ([0.1, 0.2, 0.3, 2.0], [0.4, 0.5, 0.6, 0.0]));
        assert_eq!(i.object_color[3], 0.0);
        // An image: its tile, layer and group, and whether the mesh's UVs place it.
        let textured = Object::new(mesh, Material::matte(Vec3::ONE).textured(4, [2.0, 3.0]));
        let i = Instance::new(&textured, 1, &placement(&textured, 0.0), Some((5, 7)), true);
        assert_eq!((i.albedo[3], i.checker, i.object_color[3]), (IMAGE, [2.0, 3.0, 7.0, 5.0], 1.0));
        let i = Instance::new(&textured, 1, &placement(&textured, 0.0), None, false);
        assert_eq!(i.albedo[3], MISSING, "an image that isn't on the card draws as missing");
    }

    #[test]
    fn placement_matches_the_model_and_normal_matrices() {
        use crate::scene::{Material, Scene};
        let mut scene = Scene::default();
        let mesh = scene.add_mesh(crate::mesh::Mesh::cube(1.0));
        let base = Object::new(mesh, Material::matte(Vec3::ONE)).at(-3.0, 0.5, 7.0);
        let mut sliding = base.clone().spinning(0.0, 0.3, 0.0);
        let slide = crate::scene::Slide {
            to: Vec3::new(2.0, 4.0, -1.0),
            seconds: 3.0,
            repeat: true,
            done: 0.5,
            since: Some(0.2),
            turn: None,
        };
        let mut turning = sliding.clone();
        turning.slide = Some(Box::new(crate::scene::Slide {
            turn: Some([[0.0, 0.0, 0.0, 1.0], [0.48, -0.6, 0.0, 0.64]]),
            repeat: false,
            ..slide
        }));
        sliding.slide = Some(Box::new(slide));
        let objects = [
            base.clone().rotated(0.3, -1.2, 2.0).scaled(0.5, 3.0, -1.5).spinning(0.7, 0.4, -0.9),
            base.clone().rotated(0.0, 2.5, 0.0).scaled(1.0, 1.0, 1.0),
            base.clone().scaled(2.0, 0.0, 1.0).spinning(0.0, 1.0, 0.0),
            sliding,
            turning,
        ];
        for (k, object) in objects.iter().enumerate() {
            for time in [0.0, 1.0, 37.5] {
                let model = object.model_matrix(time);
                let n = model.normal_matrix().m;
                let wanted = [
                    model.m[0],
                    model.m[1],
                    model.m[2],
                    [n[0][0], n[0][1], n[0][2], 0.0],
                    [n[1][0], n[1][1], n[1][2], 0.0],
                    [n[2][0], n[2][1], n[2][2], 0.0],
                ];
                let got = placement(object, time);
                for (a, b) in got.iter().flatten().zip(wanted.iter().flatten()) {
                    assert!((a - b).abs() < 1e-5, "object {k} at {time}: {got:?} vs {wanted:?}");
                }
            }
        }
    }
}
