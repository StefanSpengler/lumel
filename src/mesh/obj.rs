//! Wavefront .obj loader: reads positions (`v`), normals (`vn`), texture
//! coordinates (`vt`) and faces (`f`). Faces with more than three corners
//! are split into triangles; corners without a normal get the face's flat
//! normal. Corners with the same position, UV and normal share one vertex
//! (triangles keep their order and corners, so the pixels are the same as
//! one vertex per corner). The mesh keeps UVs only if every corner has one
//! (.obj's `v` points up the image, the mesh's down, so it is flipped).
//! Other lines are ignored.

use super::{Mesh, Vertex};
use crate::math::Vec3;
use std::collections::HashMap;

impl Mesh {
    pub fn load_obj(path: &str) -> Result<Mesh, String> {
        let text = crate::assets::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
        Mesh::from_obj(&text).map_err(|e| format!("{path}: {e}"))
    }

    pub fn from_obj(text: &str) -> Result<Mesh, String> {
        let mut positions: Vec<Vec3> = Vec::new();
        let mut normals: Vec<Vec3> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        // The UV of every corner pushed so far, or None once one had none.
        let mut corner_uvs: Option<Vec<[f32; 2]>> = Some(Vec::new());
        let mut mesh = Mesh::default();
        // One face's corners, kept from face to face.
        let mut corners: Vec<Corner> = Vec::new();
        // The vertex made for each corner seen, so corners that are the same
        // (same position, UV and normal) share one; triangles keep their order.
        let mut made: HashMap<SameCorner, u32> = HashMap::new();
        // Some editors start the file with a byte order mark; it would hide the first line.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (i, line) in text.lines().enumerate() {
            let line_no = i + 1;
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("v") => positions.push(parse_vec3(&mut parts, line_no)?),
                Some("vn") => normals.push(parse_vec3(&mut parts, line_no)?.normalize()),
                Some("vt") => uvs.push(parse_uv(&mut parts, line_no)?),
                Some("f") => {
                    corners.clear();
                    for c in parts {
                        corners.push(parse_corner(c, (positions.len(), uvs.len(), normals.len()), line_no)?);
                    }
                    if corners.len() < 3 {
                        return Err(format!("line {line_no}: a face needs at least 3 corners"));
                    }
                    for k in 1..corners.len() - 1 {
                        let tri = [corners[0], corners[k], corners[k + 1]];
                        let p = tri.map(|c| positions[c.pos]);
                        let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
                        let mut triangle = [0u32; 3];
                        for ((c, pos), index) in tri.into_iter().zip(p).zip(&mut triangle) {
                            let normal = c.normal.ok_or([flat.x, flat.y, flat.z].map(f32::to_bits));
                            *index = *made.entry((c.pos, c.uv, normal)).or_insert_with(|| {
                                mesh.vertices.push(Vertex { pos, normal: c.normal.map_or(flat, |ni| normals[ni]) });
                                corner_uvs = corner_uvs.take().and_then(|mut all| {
                                    all.push(uvs[c.uv?]);
                                    Some(all)
                                });
                                mesh.vertices.len() as u32 - 1
                            });
                        }
                        mesh.triangles.push(triangle);
                    }
                }
                _ => {}
            }
        }
        if mesh.triangles.is_empty() {
            return Err("no faces found".into());
        }
        mesh.uvs = corner_uvs.unwrap_or_default();
        Ok(mesh)
    }
}

/// A `vt` line's u and v (a third number is allowed and ignored), with v flipped to point down the image.
fn parse_uv<'a>(parts: &mut impl Iterator<Item = &'a str>, line_no: usize) -> Result<[f32; 2], String> {
    // The messages are made only on an error (`ok_or_else`), not for every number read.
    let mut next = || -> Result<f32, String> {
        let raw = parts.next().ok_or_else(|| format!("line {line_no}: expected 2 numbers"))?;
        raw.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("line {line_no}: bad number '{raw}'"))
    };
    let (u, v) = (next()?, next()?);
    Ok([u, 1.0 - v])
}

/// What makes two corners one vertex: the position index, the UV index and
/// the normal's index (or, with none, the face's flat normal as bits).
type SameCorner = (usize, Option<usize>, Result<usize, [u32; 3]>);

/// One face corner's indices.
#[derive(Clone, Copy)]
struct Corner {
    pos: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

fn parse_vec3<'a>(parts: &mut impl Iterator<Item = &'a str>, line_no: usize) -> Result<Vec3, String> {
    let mut next = || -> Result<f32, String> {
        let raw = parts.next().ok_or_else(|| format!("line {line_no}: expected 3 numbers"))?;
        // NaN, inf and numbers too big for f32 would poison every pixel they touch.
        raw.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("line {line_no}: bad number '{raw}'"))
    };
    Ok(Vec3::new(next()?, next()?, next()?))
}

/// One face corner like `7`, `7/2`, `7//3` or `7/2/3`, given how many
/// positions, UVs and normals were read so far.
fn parse_corner(c: &str, counts: (usize, usize, usize), line_no: usize) -> Result<Corner, String> {
    let mut fields = c.split('/');
    let pos = resolve_index(fields.next().unwrap_or(""), counts.0, line_no)?;
    let mut optional = |count: usize| match fields.next() {
        Some(s) if !s.is_empty() => resolve_index(s, count, line_no).map(Some),
        _ => Ok(None),
    };
    let uv = optional(counts.1)?;
    let normal = optional(counts.2)?;
    Ok(Corner { pos, uv, normal })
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
    fn reads_normals_and_texture_coordinates() {
        let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvn 0 0 2\nvt 0 0\nvt 1 0.25 0\nf 1/1/1 2/2/1 3/1/1\n";
        let mesh = Mesh::from_obj(text).unwrap();
        assert_eq!(mesh.vertices[1].normal, Vec3::new(0.0, 0.0, 1.0));
        assert!(mesh.has_uvs());
        assert_eq!(mesh.uvs, [[0.0, 1.0], [1.0, 0.75], [0.0, 1.0]], "v flipped to point down the image");
    }

    #[test]
    fn uvs_are_kept_only_when_every_corner_has_one() {
        let some = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nvt 0 0\nf 1/1 2/1 3/1\nf 2 4 3\n";
        let mesh = Mesh::from_obj(some).unwrap();
        assert!(!mesh.has_uvs() && mesh.uvs.is_empty(), "the second face has none");
        let quad = Mesh::from_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 1\nf 1/1 2/2 3/1 4/2\n").unwrap();
        assert_eq!((quad.vertices.len(), quad.uvs.len()), (4, 4), "one UV per vertex, the shared corners once");
        assert!(Mesh::from_obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/2 2 3\n").is_err(), "UV index out of range");
        assert!(Mesh::from_obj("vt 0 x\n").is_err(), "bad UV number");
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

    /// The loader as it was, one vertex per corner: the oracle.
    fn one_vertex_per_corner(text: &str) -> Mesh {
        let (mut positions, mut normals, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
        let (mut corner_uvs, mut mesh) = (Some(Vec::new()), Mesh::default());
        for (i, line) in text.lines().enumerate() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("v") => positions.push(parse_vec3(&mut parts, i).unwrap()),
                Some("vn") => normals.push(parse_vec3(&mut parts, i).unwrap().normalize()),
                Some("vt") => uvs.push(parse_uv(&mut parts, i).unwrap()),
                Some("f") => {
                    let counts = (positions.len(), uvs.len(), normals.len());
                    let corners: Vec<Corner> = parts.map(|c| parse_corner(c, counts, i).unwrap()).collect();
                    for k in 1..corners.len() - 1 {
                        let tri = [corners[0], corners[k], corners[k + 1]];
                        let p = tri.map(|c| positions[c.pos]);
                        let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
                        let base = mesh.vertices.len() as u32;
                        for (c, pos) in tri.into_iter().zip(p) {
                            mesh.vertices.push(Vertex { pos, normal: c.normal.map_or(flat, |ni| normals[ni]) });
                            corner_uvs = corner_uvs.and_then(|mut all: Vec<[f32; 2]>| {
                                all.push(uvs[c.uv?]);
                                Some(all)
                            });
                        }
                        mesh.triangles.push([base, base + 1, base + 2]);
                    }
                }
                _ => {}
            }
        }
        mesh.uvs = corner_uvs.unwrap_or_default();
        mesh
    }

    /// Every triangle's corners, in order, as bits.
    fn corners(m: &Mesh) -> Vec<[u32; 8]> {
        let bits = |v: f32| v.to_bits();
        let uv = |i: usize| if m.uvs.is_empty() { [0, 0] } else { m.uvs[i].map(bits) };
        (m.triangles.iter().flatten())
            .map(|&i| {
                let (v, [u, w]) = (m.vertices[i as usize], uv(i as usize));
                [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z]
                    .map(bits)
                    .into_iter()
                    .chain([u, w])
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn shared_corners_give_every_triangle_the_same_corners_as_before() {
        let urn = std::fs::read_to_string("scenes/showcase/urn.obj").unwrap();
        let cases = [
            urn.as_str(),
            "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf -4 -3 -2 -1\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nvt 0 0\nf 1/1 2/1 3/1\nf 2 4 3\nf 1/1 2/1 3/1\n",
            "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 1\nf 1/1 2/2 3/1 4/2\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvn 0 0 1\nf 1 2 3\nf 1 3 4\nf 1//1 2//1 3//1\n",
        ];
        for text in cases {
            let (new, old) = (Mesh::from_obj(text).unwrap(), one_vertex_per_corner(text));
            assert_eq!(corners(&new), corners(&old));
            assert_eq!(new.uvs.is_empty(), old.uvs.is_empty());
            assert!(new.vertices.len() <= old.vertices.len());
        }
        let (new, old) = (Mesh::from_obj(&urn).unwrap(), one_vertex_per_corner(&urn));
        println!("urn.obj: {} vertices, was {}", new.vertices.len(), old.vertices.len());
        assert!(new.vertices.len() * 4 < old.vertices.len(), "a smooth mesh shares most corners");
    }

    #[test]
    fn byte_order_mark_at_the_start_is_skipped() {
        let mesh = Mesh::from_obj("\u{feff}v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        assert_eq!(mesh.triangles.len(), 1);
    }
}
