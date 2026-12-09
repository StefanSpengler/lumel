//! Contact shadows: the small sharp sun shadows the shadow maps miss (a
//! lantern on a step, a bench leg on grass), from the depth of what shows
//! (`scene::Contact`). The card does the same in `ps_contact` (`gpu/ao.rs`),
//! multiplying the sun's shadow mask.
//!
//! # The method, and why
//!
//! Screen-space shadows as Days Gone first shipped them for the sun (Bend
//! Studio, 2019; Unreal's and Unity HDRP's contact shadows are the same
//! idea): from each pixel's point, `steps` samples along a short straight
//! line towards the sun (`length` metres), each projected to the screen
//! and checked against the depth there: a surface in front of the line
//! point by more than a small bias and less than `thickness` hides the sun.
//! The march starts where the fixed 4x4 pattern says (`screen_space::noise`),
//! so the steps' bands break up without a clock. The first hit counts in
//! full near the pixel and fades over the last half of the march, so a
//! shadow never ends at a hard line where the march stops. Off screen,
//! nothing is known: the march stops there.
//!
//! The shadow maps stay as they are; this only darkens. With ray traced sun
//! shadows (Direct3D 12) the triangles themselves are tested, small ones
//! included, so the pass is not drawn there.

use super::screen_space::{noise, ScreenSpace};
use crate::math::Vec3;
use crate::scene::Contact;

/// The sun's share pixel `(x, y)` of a pane's `depth` keeps, 0 to 1: lower
/// where the depth shows something between it and the sun. `sun` is the
/// unit way towards the sun in view space.
pub fn share(space: &ScreenSpace, depth: &[f32], (x, y): (usize, usize), contact: &Contact, sun: Vec3) -> f32 {
    let w = space.width();
    let d = depth[y * w + x];
    if d >= 1.0 {
        return 1.0;
    }
    let p = space.point(x, y, d);
    if space.normal(depth, x, y, p).dot(sun) <= 0.0 {
        return 1.0;
    }
    let (start, _) = noise(x, y);
    let steps = contact.steps.max(1);
    let (width, height) = (space.p2[2], space.p2[3]);
    for j in 0..steps {
        let t = (j as f32 + start) / steps as f32;
        let q = p + sun * (contact.length * t);
        let (fx, fy, cw) = space.pixel(q);
        if cw <= 0.0 || fx < 0.0 || fy < 0.0 || fx >= width || fy >= height {
            break;
        }
        let (qx, qy) = (fx as usize, fy as usize);
        let dq = depth[qy * w + qx];
        if (qx, qy) == (x, y) || dq >= 1.0 {
            continue;
        }
        // How far in front of the line's point the surface there is, along the view.
        let ahead = space.z_of(dq) - q.z;
        let bias = 0.01 + 0.002 * q.z.abs();
        if ahead > bias && ahead < contact.thickness {
            let fade = (2.0 - 2.0 * t).min(1.0);
            return 1.0 - contact.intensity * fade;
        }
    }
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    /// A camera looking down at a floor at y = 0 with a 0.2 m block on it; depth by ray casting.
    fn floor_with_block(block: bool) -> (ScreenSpace, Vec<f32>, Camera) {
        let (w, h) = (80, 60);
        let cam = Camera::new(Vec3::new(0.0, 3.0, 3.0)).looking_at(Vec3::ZERO);
        let proj = cam.projection(w as f32 / h as f32);
        let basis = cam.ray_basis(w as f32 / h as f32);
        let mut depth = vec![f32::INFINITY; w * h];
        for y in 0..h {
            for x in 0..w {
                let nx = (x as f32 + 0.5) * 2.0 / w as f32 - 1.0;
                let ny = 1.0 - (y as f32 + 0.5) * 2.0 / h as f32;
                let ray = basis.forward + basis.right * nx + basis.up * ny;
                let mut t = -cam.position.y / ray.y;
                if block {
                    // The block's top, 0.2 m up over -0.1..0.1 in x and z.
                    let tt = (0.2 - cam.position.y) / ray.y;
                    let hit = cam.position + ray * tt;
                    if hit.x.abs() <= 0.1 && hit.z.abs() <= 0.1 {
                        t = tt;
                    }
                }
                let c = proj.transform(cam.view().transform(crate::math::Vec4::point(cam.position + ray * t)));
                depth[y * w + x] = c.z / c.w * 0.5 + 0.5;
            }
        }
        (ScreenSpace::new(&proj, (w, h)), depth, cam)
    }

    #[test]
    fn open_floor_keeps_the_sun_and_the_floor_beside_a_block_loses_it() {
        let contact = Contact { on: true, length: 1.0, thickness: 0.5, ..Contact::default() };
        // The sun low along +x: the block's shadow falls towards -x.
        let (space, open, cam) = floor_with_block(false);
        let sun = cam.view().transform(crate::math::Vec4::new(1.0, 0.5, 0.0, 0.0)).xyz().normalize();
        let lit = (0..space.height()).flat_map(|y| (0..space.width()).map(move |x| (x, y)));
        assert!(lit.clone().all(|at| share(&space, &open, at, &contact, sun) == 1.0), "no shadow on an open floor");
        let (space, blocked, _) = floor_with_block(true);
        // The floor at x = -0.2, z = 0 lies in the block's shadow.
        let (fx, fy, _) = space.pixel(cam.view().transform_point(Vec3::new(-0.2, 0.0, 0.0)));
        let at = (fx as usize, fy as usize);
        assert!(share(&space, &blocked, at, &contact, sun) < 0.5, "the block shades the floor beside it");
    }
}
