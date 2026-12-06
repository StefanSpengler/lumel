//! Wavefront .obj loader: reads positions (`v`), normals (`vn`) and faces
//! (`f`). Faces with more than three corners are split into triangles;
//! corners without a normal get the face's flat normal. Other lines are ignored.

use super::{Mesh, Vertex};
use crate::math::Vec3;

impl Mesh {
    pub fn load_obj(path: &str) -> Result<Mesh, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
        Mesh::from_obj(&text).map_err(|e| format!("{path}: {e}"))
    }

    pub fn from_obj(text: &str) -> Result<Mesh, String> {
        let mut positions: Vec<Vec3> = Vec::new();
        let mut normals: Vec<Vec3> = Vec::new();
        let mut mesh = Mesh::default();
        // Some editors start the file with a byte order mark; it would hide the first line.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (i, line) in text.lines().enumerate() {
            let line_no = i + 1;
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("v") => positions.push(parse_vec3(&mut parts, line_no)?),
                Some("vn") => normals.push(parse_vec3(&mut parts, line_no)?.normalize()),
                Some("f") => {
                    let corners = parts
                        .map(|c| parse_corner(c, positions.len(), normals.len(), line_no))
                        .collect::<Result<Vec<_>, _>>()?;
                    if corners.len() < 3 {
                        return Err(format!("line {line_no}: a face needs at least 3 corners"));
                    }
                    for k in 1..corners.len() - 1 {
                        let tri = [corners[0], corners[k], corners[k + 1]];
                        let p = tri.map(|(pi, _)| positions[pi]);
                        let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
                        let base = mesh.vertices.len() as u32;
                        for ((_, normal), pos) in tri.into_iter().zip(p) {
                            mesh.vertices.push(Vertex { pos, normal: normal.map_or(flat, |ni| normals[ni]) });
                        }
                        mesh.triangles.push([base, base + 1, base + 2]);
                    }
                }
                _ => {}
            }
        }
        if mesh.triangles.is_empty() {
            return Err("no faces found".into());
        }
        Ok(mesh)
    }
}

fn parse_vec3<'a>(parts: &mut impl Iterator<Item = &'a str>, line_no: usize) -> Result<Vec3, String> {
    let mut next = || -> Result<f32, String> {
        let raw = parts.next().ok_or(format!("line {line_no}: expected 3 numbers"))?;
        // NaN, inf and numbers too big for f32 would poison every pixel they touch.
        raw.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("line {line_no}: bad number '{raw}'"))
    };
    Ok(Vec3::new(next()?, next()?, next()?))
}

/// One face corner like `7`, `7/2`, `7//3` or `7/2/3`. Returns (position, normal) indices.
fn parse_corner(c: &str, n_pos: usize, n_norm: usize, line_no: usize) -> Result<(usize, Option<usize>), String> {
    let mut fields = c.split('/');
    let pos = resolve_index(fields.next().unwrap_or(""), n_pos, line_no)?;
    let _texture = fields.next();
    let normal = match fields.next() {
        Some(s) if !s.is_empty() => Some(resolve_index(s, n_norm, line_no)?),
        _ => None,
    };
    Ok((pos, normal))
}

/// .obj indices start at 1; negative ones count back from the last one read.
fn resolve_index(raw: &str, count: usize, line_no: usize) -> Result<usize, String> {
    let i: i64 = raw.parse().map_err(|_| format!("line {line_no}: bad index '{raw}'"))?;
    let idx = match i {
        0 => -1,
        i if i > 0 => i - 1,
        i => count as i64 + i,
    };
    if idx < 0 || idx as usize >= count {
        return Err(format!("line {line_no}: index {i} is out of range"));
    }
    Ok(idx as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_with_negative_indices_becomes_two_triangles() {
        let mesh = Mesh::from_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf -4 -3 -2 -1\n").unwrap();
        assert_eq!(mesh.triangles.len(), 2);
        assert!(mesh.inward_triangles().is_empty());
        assert!((mesh.vertices[0].normal - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-6);
    }

    #[test]
    fn reads_normals_and_skips_texture_indices() {
        let mesh = Mesh::from_obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nvn 0 0 2\nvt 0 0\nf 1/1/1 2/1/1 3/1/1\n").unwrap();
        assert_eq!(mesh.vertices[1].normal, Vec3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn rejects_broken_files() {
        assert!(Mesh::from_obj("v 0 0 0\nf 1 2 3\n").is_err(), "index out of range");
        assert!(Mesh::from_obj("v 0 0 0\n").is_err(), "no faces");
        assert!(Mesh::from_obj("v 0 zero 0\n").is_err(), "bad number");
        assert!(Mesh::from_obj("v 0 0 0\nv 1 0 0\nf 1 2\n").is_err(), "too few corners");
        for bad in ["nan", "inf", "1e40"] {
            assert!(Mesh::from_obj(&format!("v 0 {bad} 0\n")).is_err(), "{bad} is not a usable number");
        }
    }

    #[test]
    fn byte_order_mark_at_the_start_is_skipped() {
        let mesh = Mesh::from_obj("\u{feff}v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        assert_eq!(mesh.triangles.len(), 1);
    }
}
