//! The UI's shapes on the graphics card (`ui::shape`): each one a quad over
//! its pixels whose `ps_ui_shape` runs the CPU's whole-number maths, read
//! from 11 rows of numbers per shape (t28), the shared tables (t29), image
//! maps (t30) and the image atlas (t31). Groups: `save` copies the picture
//! under a group into a picture-sized texture per nesting depth, and the
//! restore reads it back (t32). Blended with the rectangles' blend state.

use crate::ui::shape::{Paint, Shape};

/// uint4 rows per shape (the layout in `shaders.hlsl`).
pub const ROWS: usize = 11;

fn pack(c: [u8; 4]) -> u32 {
    u32::from_le_bytes(c)
}

/// A shape's rows; image maps go on the end of `maps` (Direct3D 12 writes the same, `gpu12::ui_shapes`).
pub(crate) fn rows(s: &Shape, maps: &mut Vec<u32>, out: &mut Vec<u32>) {
    let i = |v: [i32; 4]| v.map(|x| x as u32);
    let paint = match s.paint {
        Paint::Solid(_) => 0,
        Paint::Gradient { .. } => 1,
        Paint::Image { .. } => 2,
    };
    let mut r = [[0u32; 4]; ROWS];
    r[0] = i(s.a.rect);
    r[1] = i(s.a.radii);
    r[2] = i(s.b.rect);
    r[3] = i(s.b.radii);
    r[4] = [s.kind as u32, s.sigma as u32, s.sides, paint];
    r[5] = i(s.widths);
    r[8] = [0, 0, s.opacity, s.clip_shape as u32];
    match &s.paint {
        Paint::Solid(c) => r[6][0] = pack(*c),
        Paint::Gradient { dir, stops } => {
            r[6] = [0, dir[0] as u32, dir[1] as u32, stops.len() as u32];
            for (k, (at, c)) in stops.iter().enumerate() {
                r[7 + k / 2][(k % 2) * 2] = *at as u32;
                r[7 + k / 2][(k % 2) * 2 + 1] = pack(*c);
            }
        }
        Paint::Image { at, columns, rows, tint } => {
            r[6][0] = pack(*tint);
            r[7] = *at;
            r[8][0] = (maps.len() as i32 - s.area[0]) as u32;
            maps.extend(columns.iter().map(|&u| u as u32));
            r[8][1] = (maps.len() as i32 - s.area[1]) as u32;
            maps.extend(rows.iter().map(|&v| v as u32));
        }
    }
    out.extend(r.iter().flatten());
}
