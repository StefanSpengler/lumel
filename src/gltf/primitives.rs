//! Mesh primitives (glTF 2.0 §3.7.2) into Lumel meshes, one per material
//! (and per "has UVs"), with each node's transform baked into the vertices.
//! Triangles, strips and fans are read by §3.7.2.1's vertex order; points
//! and lines are an error. Normals turn with the inverse transpose; a node
//! whose transform has a negative determinant mirrors, so its triangles'
//! winding is reversed (§3.7.4); a primitive without normals gets flat ones
//! (§3.7.2.1 asks for exactly that). Only vertices some triangle uses are
//! kept, so they alone make the model's box. [`MAX_TRIANGLES`] caps the whole
//! model before anything is allocated for it.

use super::accessor::{indices, Allow, Reads};
use super::fields::{index, list, object, uint, Notes};
use super::json::Json;
use super::looks::Look;
use super::nodes::Placed;
use super::rig::Skin;
use super::skin::Binding;
use super::Data;
use crate::math::{Mat4, Vec3};
use crate::mesh::{Mesh, Vertex};

/// The most triangles one model may have (instances and double sides counted).
pub const MAX_TRIANGLES: usize = 4_000_000;

/// One part: a mesh drawn with one look (an index into the model's looks).
#[derive(Clone, Debug)]
pub struct Part {
    pub mesh: Mesh,
    pub look: usize,
    /// In a model that moves (`skin.rs`): the mesh's vertices in bind space
    /// with their palette entries and weights; `mesh` is then its rest pose.
    pub skin: Option<Skin>,
}

/// A moving model's bindings, by node (`skin::rig`), and each node's rest global.
pub type Rigging<'a> = (&'a [Option<Binding>], &'a [Mat4]);

/// Every primitive of every placed mesh, grouped into parts. `looks` has one
/// more entry than `materials`: the default material, for primitives without
/// one. With `rigging`, vertices stay in their bind space and each part gets
/// its [`Skin`] (joints and weights; the caller poses `mesh`).
pub fn parts(
    root: &Json,
    data: &Data,
    placed: &[Placed],
    looks: &[Look],
    notes: &mut Notes,
    rigging: Option<Rigging>,
) -> Result<(Vec<Part>, usize), String> {
    let meshes = list(root, "meshes")?;
    let quantized = root
        .get("extensionsUsed")
        .and_then(Json::items)
        .is_some_and(|used| used.iter().any(|e| *e == Json::Str("KHR_mesh_quantization".into())));
    let (exact, uvs) = match quantized {
        true => (Allow::Any, Allow::Any),
        false => (Allow::Float, Allow::FloatOrUnorm),
    };
    let total = planned_triangles(root, placed, looks)?;
    if total > MAX_TRIANGLES {
        return Err(format!("the model has {total} triangles, more than the {MAX_TRIANGLES} a model may have"));
    }
    let mut parts: Vec<(usize, bool, Part)> = Vec::new();
    let (mut triangles, mut flat) = (0usize, 0usize);
    let mut reads = Reads::new(root, data);
    let mut floats = |a: usize, widths: &[(&str, usize)], allow: Allow| reads.get(a, widths, allow);
    let mut sources = Vec::new();
    for p in placed {
        let binding = rigging.and_then(|(b, _)| b[p.node]);
        let (transform, flip) = match (binding, rigging) {
            (Some(Binding::Rigid(_)), Some((_, rest))) => (Mat4::IDENTITY, mirrors(&rest[p.node])),
            (Some(_), _) => (Mat4::IDENTITY, false),
            _ => (p.transform, mirrors(&p.transform)),
        };
        let mpath = format!("meshes[{}]", p.mesh);
        let prims = meshes[p.mesh].get("primitives").and_then(Json::items);
        let prims = prims.filter(|l| !l.is_empty()).ok_or(format!("{mpath}.primitives: must be a non-empty array"))?;
        for (k, prim) in prims.iter().enumerate() {
            let path = format!("{mpath}.primitives[{k}]");
            let attributes = object(prim, "attributes", &path)?.ok_or(format!("{path}.attributes: is missing"))?;
            let apath = format!("{path}.attributes");
            let accessors = list(root, "accessors")?.len();
            let attr = |name: &str| index(attributes, name, &apath, accessors, "accessor");
            let position = attr("POSITION")?.ok_or(format!("{apath}.POSITION: is missing"))?;
            let positions = floats(position, &[("VEC3", 3)], exact)?;
            let count = positions.len() / 3;
            let material = index(prim, "material", &path, looks.len() - 1, "material")?;
            let look_index = material.unwrap_or(looks.len() - 1);
            let set = looks[look_index].image.map(|(_, set)| set);
            let same = |what: &str, n: usize| match n == count {
                true => Ok(()),
                false => Err(format!("{apath}.{what}: has {n} elements but POSITION has {count}")),
            };
            let normals = match attr("NORMAL")? {
                Some(a) => Some(floats(a, &[("VEC3", 3)], exact)?),
                None => None,
            };
            if let Some(n) = &normals {
                same("NORMAL", n.len() / 3)?;
            }
            let uv_name = set.map(|s| format!("TEXCOORD_{s}"));
            let texcoords = match uv_name.as_deref().map(attr).transpose()?.flatten() {
                Some(a) => Some(floats(a, &[("VEC2", 2)], uvs)?),
                None => None,
            };
            if let (Some(t), Some(name)) = (&texcoords, &uv_name) {
                same(name, t.len() / 2)?;
            }
            if attributes.get("COLOR_0").is_some() {
                notes.add("vertex colors".into());
            }
            if prim.get("targets").is_some() {
                notes.add("morph targets".into());
            }
            let corners = match index_list(root, data, prim, &path, count)? {
                Some(list) => list,
                None => (0..count as u32).collect(),
            };
            let tris = assemble(&corners, uint(prim, "mode", &path)?.unwrap_or(4), &path)?;
            let sides = if looks[look_index].double_sided { 2 } else { 1 };
            triangles = triangles.saturating_add(tris.len() * sides);
            if triangles > MAX_TRIANGLES {
                return Err(format!("{path}: the model has more than {MAX_TRIANGLES} triangles"));
            }
            flat += normals.is_none() as usize;
            let has_uv = texcoords.is_some();
            let at = match parts.iter().position(|(l, u, _)| (*l, *u) == (look_index, has_uv)) {
                Some(at) => at,
                None => {
                    let skin = binding.map(|_| Skin::default());
                    parts.push((look_index, has_uv, Part { mesh: Mesh::default(), look: look_index, skin }));
                    parts.len() - 1
                }
            };
            let source = Source {
                positions: &positions,
                normals: normals.as_ref().map(|n| n.as_slice()),
                uvs: texcoords.as_ref().map(|t| t.as_slice()),
            };
            let (joints, weights) = match binding {
                None => (Vec::new(), Vec::new()),
                Some(Binding::Rigid(e)) => (vec![[e; 4]; count], vec![[1.0, 0.0, 0.0, 0.0]; count]),
                Some(Binding::Skinned { base, count: n }) => {
                    if super::skin::extra_sets(attributes) {
                        notes.add("more than four joints per vertex: the first four are used".into());
                    }
                    super::skin::weights(accessors, &mut floats, attributes, &apath, count, (base, n))?
                }
            };
            sources.clear();
            add(&mut parts[at].2.mesh, &source, &tris, &transform, flip, &mut sources)
                .map_err(|e| format!("nodes[{}]: {e} once its transform (and its parents') places {mpath}", p.node))?;
            if let Some(skin) = parts[at].2.skin.as_mut() {
                skin.joints.extend(sources.iter().map(|&i| joints[i as usize]));
                skin.weights.extend(sources.iter().map(|&i| weights[i as usize]));
            }
        }
    }
    let mut out: Vec<Part> = parts.into_iter().map(|(_, _, part)| part).collect();
    for part in out.iter_mut().filter(|p| looks[p.look].double_sided) {
        back_faces(&mut part.mesh);
        if let Some(skin) = part.skin.as_mut() {
            skin.joints.extend_from_within(..);
            skin.weights.extend_from_within(..);
        }
    }
    for part in out.iter_mut() {
        if let Some(skin) = part.skin.as_mut() {
            skin.bind.clone_from(&part.mesh.vertices);
        }
    }
    Ok((out, flat))
}

/// How many triangles the placed meshes will make, from the accessors'
/// `count` fields alone (nothing is read), so a model of a few bytes that
/// shows a big mesh many times is refused before it is built.
fn planned_triangles(root: &Json, placed: &[Placed], looks: &[Look]) -> Result<usize, String> {
    let (meshes, accessors) = (list(root, "meshes")?, list(root, "accessors")?);
    let count = |a: Option<&Json>| match a {
        Some(Json::Num(i)) if *i >= 0.0 && (*i as usize) < accessors.len() => {
            uint(&accessors[*i as usize], "count", "").ok().flatten().unwrap_or(0) as usize
        }
        _ => 0,
    };
    let mut total = 0usize;
    for p in placed {
        for prim in meshes[p.mesh].get("primitives").and_then(Json::items).unwrap_or(&[]) {
            let position = prim.get("attributes").and_then(|a| a.get("POSITION"));
            let corners = prim.get("indices").map_or_else(|| count(position), |i| count(Some(i)));
            let triangles = match prim.get("mode") {
                None => corners / 3,
                Some(Json::Num(m)) if *m == 4.0 => corners / 3,
                Some(_) => corners.saturating_sub(2),
            };
            let look = prim.get("material").and_then(|m| match m {
                Json::Num(m) => looks.get(*m as usize),
                _ => None,
            });
            let sides = if look.is_some_and(|l| l.double_sided) { 2 } else { 1 };
            total = total.saturating_add(triangles * sides);
        }
    }
    Ok(total)
}

/// The primitive's `indices`, each checked below the vertex count.
fn index_list(root: &Json, data: &Data, prim: &Json, path: &str, count: usize) -> Result<Option<Vec<u32>>, String> {
    let accessors = list(root, "accessors")?.len();
    let Some(a) = index(prim, "indices", path, accessors, "accessor")? else { return Ok(None) };
    let list = indices(root, data, a)?;
    if let Some(bad) = list.iter().find(|&&i| i as usize >= count) {
        return Err(format!("{path}.indices: index {bad} is past the {count} vertices"));
    }
    Ok(Some(list))
}

/// Triangles from a primitive's corners by its `mode` (§3.7.2.1).
fn assemble(c: &[u32], mode: u64, path: &str) -> Result<Vec<[u32; 3]>, String> {
    Ok(match mode {
        4 => c.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
        // Strip: p_i = {v_i, v_(i + (1 + i % 2)), v_(i + (2 - i % 2))}.
        5 => (0..c.len().saturating_sub(2)).map(|i| [c[i], c[i + 1 + i % 2], c[i + 2 - i % 2]]).collect(),
        // Fan: p_i = {v_(i + 1), v_(i + 2), v_0}.
        6 => (0..c.len().saturating_sub(2)).map(|i| [c[i + 1], c[i + 2], c[0]]).collect(),
        0..=3 => {
            return Err(format!("{path}.mode: {mode} draws points or lines; Lumel draws only triangles (4, 5, 6)"))
        }
        _ => return Err(format!("{path}.mode: {mode} is not a glTF primitive mode")),
    })
}

/// One primitive's vertex data.
struct Source<'a> {
    positions: &'a [f32],
    normals: Option<&'a [f32]>,
    uvs: Option<&'a [f32]>,
}

/// Adds the triangles `tris` of `source` to `mesh`, placed by `m`. Each
/// node's numbers are finite, but their product or a placed vertex (or its
/// normal) can still overflow: that is an error, not an infinite vertex.
/// `flip` reverses the winding (a mirroring transform); each new vertex's
/// source index goes into `sources`.
fn add(
    mesh: &mut Mesh,
    s: &Source,
    tris: &[[u32; 3]],
    m: &Mat4,
    flip: bool,
    sources: &mut Vec<u32>,
) -> Result<(), String> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let normal_matrix = m.normal_matrix();
    let at = |i: u32| {
        let i = i as usize;
        m.transform_point(Vec3::new(s.positions[i * 3], s.positions[i * 3 + 1], s.positions[i * 3 + 2]))
    };
    let uv = |i: u32| s.uvs.map(|u| [u[i as usize * 2], u[i as usize * 2 + 1]]);
    let mut kept: Vec<u32> = match s.normals {
        Some(_) => vec![u32::MAX; s.positions.len() / 3],
        None => Vec::new(),
    };
    for t in tris {
        // A mirroring transform turns counter-clockwise faces clockwise: swap two corners back.
        let t = if flip { [t[0], t[2], t[1]] } else { *t };
        let corners = t.map(at);
        let face = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize();
        if !corners.iter().all(|&c| finite(c)) || !finite(face) {
            return Err("a vertex is not a finite number (too far or too big)".into());
        }
        let mut out = [0u32; 3];
        for (k, &i) in t.iter().enumerate() {
            let shared = s.normals.map(|_| kept[i as usize]).filter(|&v| v != u32::MAX);
            out[k] = match shared {
                Some(v) => v,
                None => {
                    let normal = match s.normals {
                        Some(n) => {
                            let n = Vec3::new(n[i as usize * 3], n[i as usize * 3 + 1], n[i as usize * 3 + 2]);
                            let turned = normal_matrix.mul_vec(n).normalize();
                            if turned == Vec3::ZERO || !finite(turned) {
                                face
                            } else {
                                turned
                            }
                        }
                        None => face,
                    };
                    let v = mesh.vertices.len() as u32;
                    mesh.vertices.push(Vertex { pos: corners[k], normal });
                    sources.push(i);
                    if let Some(uv) = uv(i) {
                        mesh.uvs.push(uv);
                    }
                    if s.normals.is_some() {
                        kept[i as usize] = v;
                    }
                    v
                }
            };
        }
        mesh.triangles.push(out);
    }
    Ok(())
}

/// Whether `m` mirrors (its 3x3 part has a negative determinant).
fn mirrors(m: &Mat4) -> bool {
    let a = &m.m;
    let determinant = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    determinant < 0.0
}

/// Adds a back copy of every triangle (reversed, normals flipped) for a double-sided material.
fn back_faces(mesh: &mut Mesh) {
    let (vertices, triangles) = (mesh.vertices.len() as u32, mesh.triangles.len());
    let flipped: Vec<Vertex> = mesh.vertices.iter().map(|v| Vertex { pos: v.pos, normal: -v.normal }).collect();
    mesh.vertices.extend(flipped);
    mesh.uvs.extend_from_within(..);
    for i in 0..triangles {
        let [a, b, c] = mesh.triangles[i];
        mesh.triangles.push([a + vertices, c + vertices, b + vertices]);
    }
}
