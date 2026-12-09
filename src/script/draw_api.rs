//! The drawing built-ins for seeing what a script does: `draw_line`,
//! `draw_box` and `draw_text` put lines and labels in the world, drawn over
//! the picture (through walls, like the boxes overlay) for the step they
//! were drawn in. Draw them every step (`on_step`) to keep them up. Each is
//! one or more [`Ask::Line`] / [`Ask::Label`]; [`DRAW`] is their table
//! (after `input_api::INPUT` in `builtins::all`), [`HELP`] their help.

use super::builtins::{text, vec3, Builtin, Ctx};
use super::host::{Ask, Type};
use super::value::Value;
use crate::help::{line, Section};

/// The longest text `draw_text` draws.
pub const MAX_LABEL: usize = 100;

/// The optional COLOR at `i`: white when left out, else each part from 0 to 1.
fn color(a: &[Value], i: usize, f: &str) -> Result<[f64; 3], String> {
    if matches!(a.get(i), None | Some(Value::Nil)) {
        return Ok([1.0; 3]);
    }
    let c = vec3(a, i, f)?;
    if c.iter().any(|x| !(0.0..=1.0).contains(x)) {
        return Err(format!("{f}'s COLOR needs each part from 0 to 1, got vec({}, {}, {})", c[0], c[1], c[2]));
    }
    Ok(c)
}

fn draw(c: &mut Ctx, from: [f64; 3], to: [f64; 3], color: [f64; 3]) -> Result<(), String> {
    c.host.act(Ask::Line { from, to, color })
}

use Type::Nil;

/// The drawing built-ins, in help order.
pub const DRAW: [Builtin; 3] = [
    Builtin {
        name: "draw_line",
        params: "vvv?",
        ret: Nil,
        run: |c, a| {
            let (from, to) = (vec3(a, 0, "draw_line")?, vec3(a, 1, "draw_line")?);
            draw(c, from, to, color(a, 2, "draw_line")?).map(|_| Value::Nil)
        },
    },
    Builtin {
        name: "draw_box",
        params: "vvv?",
        ret: Nil,
        run: |c, a| {
            let (centre, size) = (vec3(a, 0, "draw_box")?, vec3(a, 1, "draw_box")?);
            if size.iter().any(|s| *s < 0.0) {
                return Err(format!(
                    "draw_box needs a SIZE of 0 or more, got vec({}, {}, {})",
                    size[0], size[1], size[2]
                ));
            }
            let rgb = color(a, 2, "draw_box")?;
            // Corner k has bit 0 for x, bit 1 for y, bit 2 for z (1 = the high side).
            let corner = |k: usize| {
                [0, 1, 2].map(|axis| centre[axis] + size[axis] * if k >> axis & 1 == 1 { 0.5 } else { -0.5 })
            };
            // The 12 edges: each pair of corners one bit apart.
            for k in 0..8 {
                for axis in 0..3 {
                    if k >> axis & 1 == 0 {
                        draw(c, corner(k), corner(k | 1 << axis), rgb)?;
                    }
                }
            }
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "draw_text",
        params: "vs",
        ret: Nil,
        run: |c, a| {
            let at = vec3(a, 0, "draw_text")?;
            let words = text(a, 1, "draw_text")?;
            if words.chars().count() > MAX_LABEL {
                return Err(format!("draw_text draws at most {MAX_LABEL} characters, got {}", words.chars().count()));
            }
            c.host.act(Ask::Label { at, text: words }).map(|_| Value::Nil)
        },
    },
];

/// Their help lines.
pub const HELP: Section = Section {
    title: "Drawing to see what a script does (over the picture, through walls, for the step drawn in; \
            COLOR is vec(R, G, B) from 0 to 1, white when left out)",
    lines: &[
        line(
            "draw_line",
            "draw_line(FROM, TO[, COLOR])",
            "a line from FROM to TO in the world",
            "draw_line(vec(0, 1, 0), vec(0, 3, 0), vec(1, 0, 0))",
        ),
        line(
            "draw_box",
            "draw_box(CENTRE, SIZE[, COLOR])",
            "the edges of a box around CENTRE, SIZE across (as an object's at and size)",
            "draw_box(vec(0, 1, 0), vec(1, 2, 1))",
        ),
        line(
            "draw_text",
            "draw_text(AT, TEXT)",
            "TEXT on a label at AT, in capitals (letters, digits, - . : % ! / + = ( ) , ' < > _; at most 100 characters)",
            "draw_text(vec(0, 2, 0), \"spawn\")",
        ),
    ],
};
