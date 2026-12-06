//! What the shaders read each frame and each object: Rust mirrors of the
//! `Frame` and `Object` constant buffers in `shaders.hlsl`, byte for byte
//! (16-byte rows: a vec3 is followed by one float to fill its row).

use crate::camera::Camera;
use crate::math::{Mat4, Vec3};
use crate::render::debug::object_color;
use crate::render::View;
use crate::scene::{Environment, Object};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameConstants {
    pub view_proj: [f32; 16],
    pub light_vp: [f32; 16],
    pub eye: [f32; 3],
    pub shadow_bias: f32,
    pub sun_dir: [f32; 3],
    pub ambient: f32,
    pub sun_color: [f32; 3],
    pub fog_density: f32,
    pub zenith: [f32; 3],
    pub shadows_on: f32,
    pub horizon: [f32; 3],
    pub view_mode: f32,
    pub ground_bounce: [f32; 3],
    pub shadow_size: f32,
    pub ray_forward: [f32; 3],
    pub width: f32,
    pub ray_right: [f32; 3],
    pub height: f32,
    pub ray_up: [f32; 3],
    pub pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ObjectConstants {
    pub model: [f32; 16],
    pub normal_mat: [f32; 16],
    pub albedo: [f32; 3],
    pub specular: f32,
    pub checker_color: [f32; 3],
    pub checker_tile: f32,
    pub object_color: [f32; 3],
    pub shininess: f32,
    pub reflectivity: f32,
    pub pad: [f32; 3],
}

/// Where the sun's shadow map is and how deep its bias is (from `render::shadow`).
pub struct ShadowSetup {
    pub light_vp: Mat4,
    pub bias: f32,
    pub size: usize,
}

pub struct FrameInputs<'a> {
    pub env: &'a Environment,
    pub camera: &'a Camera,
    pub view_proj: Mat4,
    pub shadow: Option<&'a ShadowSetup>,
    pub view: View,
    pub size: (usize, usize),
}

impl FrameConstants {
    pub fn new(f: &FrameInputs) -> Self {
        let (width, height) = f.size;
        let rays = f.camera.ray_basis(width as f32 / height as f32);
        let env = f.env;
        FrameConstants {
            view_proj: flat(&f.view_proj),
            light_vp: f.shadow.map_or([0.0; 16], |s| flat(&s.light_vp)),
            eye: v3(f.camera.position),
            shadow_bias: f.shadow.map_or(0.0, |s| s.bias),
            sun_dir: v3(env.sun_dir),
            ambient: env.ambient,
            sun_color: v3(env.sun_color),
            fog_density: env.fog_density,
            zenith: v3(env.zenith),
            shadows_on: if f.shadow.is_some() { 1.0 } else { 0.0 },
            horizon: v3(env.horizon),
            view_mode: view_mode(f.view),
            ground_bounce: v3(env.ground_bounce),
            shadow_size: f.shadow.map_or(1.0, |s| s.size as f32),
            ray_forward: v3(rays.forward),
            width: width as f32,
            ray_right: v3(rays.right),
            height: height as f32,
            ray_up: v3(rays.up),
            pad: 0.0,
        }
    }
}

impl ObjectConstants {
    pub fn new(object: &Object, index: usize, model: &Mat4) -> Self {
        let n = model.normal_matrix().m;
        let m = &object.material;
        let rgb = object_color(index);
        let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
        ObjectConstants {
            model: flat(model),
            normal_mat: [
                n[0][0], n[0][1], n[0][2], 0.0, n[1][0], n[1][1], n[1][2], 0.0, n[2][0], n[2][1], n[2][2], 0.0, 0.0,
                0.0, 0.0, 1.0,
            ],
            albedo: v3(m.color),
            specular: m.specular,
            checker_color: m.checker.map_or([0.0; 3], |c| v3(c.color)),
            checker_tile: m.checker.map_or(0.0, |c| c.tile),
            object_color: [channel(16), channel(8), channel(0)],
            shininess: m.shininess,
            reflectivity: m.reflectivity,
            pad: [0.0; 3],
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
    }
}

fn flat(m: &Mat4) -> [f32; 16] {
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
        // shaders.hlsl: Frame is 2 matrices + 9 rows of 16 bytes, Object 2 matrices + 4 rows.
        assert_eq!(std::mem::size_of::<FrameConstants>(), 128 + 9 * 16);
        assert_eq!(std::mem::size_of::<ObjectConstants>(), 128 + 4 * 16);
    }
}
