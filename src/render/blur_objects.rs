//! Motion blur's objects' motion on the processor (`blur.rs`, step 1): the
//! scene drawn once more from the same camera, each pixel keeping where its
//! surface was minus where it is as the camera of the frame before saw
//! both ([`super::blur::object_motion`]), from the frame before's placements
//! and posed vertices (`gbuffer::Before`, carried by the vertices as in the
//! motion view). The same triangles draw the same visible surfaces as the
//! lit pass, so the picture lines up with it. A cutout covers what is behind
//! it and has no motion of its own.

use super::blur::{object_motion, Plan};
use super::gbuffer::{pack_motion, Before};
use super::geometry::{Cull, TriangleList};
use super::target::Framebuffer;
use super::{parallel, raster, surface, surfaces};
use crate::math::{Mat4, Vec3};
use crate::scene::{Layers, Scene};
use std::sync::Arc;

/// Draws the objects' motion into `out` (two halves per pixel, zero where nothing was drawn) for the
/// view through `view_proj`, leaving `frame`'s light and depth to be drawn over.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    geometry: &mut TriangleList,
    frame: &mut Framebuffer,
    (scene, models, hide, time): (&Scene, &[Mat4], Layers, f32),
    (view_proj, plan): (&Mat4, &Plan),
    before: &Arc<Before>,
    threads: usize,
    out: &mut Vec<u32>,
) {
    let (width, height) = (frame.width, frame.height);
    geometry.threads = threads;
    geometry.begin(*view_proj, width, height, Cull::Back);
    geometry.before = Some(before.clone());
    geometry.add_scene(scene, models, |o| o.layers & hide == 0 && !o.translucent());
    geometry.before = None;
    let rows = parallel::rows_per_band(height, threads);
    geometry.sort(height, rows);
    let (geometry, surfaces) = (&*geometry, surfaces(scene, time));
    let (was, size) = (&plan.was, (width, height));
    parallel::run_each(frame.bands(threads), threads, |mut band| {
        band.depth.fill(f32::INFINITY);
        for (_, t, uvs) in geometry.in_band(band.y0) {
            let surface = surfaces.get(t.object).and_then(Option::as_ref);
            match surface.filter(|s| s.cut().is_some()) {
                Some(s) => {
                    let corner_uvs = if s.uv { uvs } else { None };
                    raster::fill_cutout(
                        &mut band,
                        t,
                        corner_uvs,
                        |l: &raster::TexLane| surface::keeps(s, l),
                        |l| l.map(|_| 0u64),
                    );
                }
                None => {
                    raster::fill(&mut band, t, |f| {
                        let (world, then): (Vec3, Vec3) = (f.world, f.normal);
                        pack_motion(object_motion(was, size, world, then)) as u64
                    });
                }
            }
        }
    });
    out.clear();
    out.extend(frame.hdr.iter().zip(&frame.depth).map(|(&p, d)| if d.is_finite() { p as u32 } else { 0 }));
}
