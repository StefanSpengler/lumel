//! Models written in code (`writer.rs`) read back: a textured cube from a
//! .glb and a .gltf, a node tree with turns and sizes, several materials,
//! interleaved and normalized data, missing normals, sparse accessors,
//! strips and fans, mirroring, both sides, and the errors that name where.

use super::writer::{cube, f32_bytes, Writer};
use super::*;
use crate::math::Vec3;

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-5
}

/// One triangle facing +Z, as a primitive with `material`.
fn triangle(w: &mut Writer, material: Option<usize>) -> String {
    let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let material = material.map_or(String::new(), |m| format!(r#","material":{m}"#));
    format!(r#"{{"attributes":{{"POSITION":{pos}}}{material}}}"#)
}

/// A textured cube: positions, normals, UVs, u16 indices, a PNG in the buffer.
pub fn textured_cube() -> Writer {
    let mut w = Writer::default();
    let (p, n, uv, idx) = cube();
    let (p, n, uv, idx) = (w.floats(&p, "VEC3"), w.floats(&n, "VEC3"), w.floats(&uv, "VEC2"), w.indices(&idx));
    let texels: Vec<[u8; 4]> =
        (0..16).map(|i| if (i % 4 + i / 4) % 2 == 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
    let texture = w.png_texture(&crate::png::encode_rgba(4, 4, &texels));
    let material = w.material(&format!(
        r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":{texture}}},"metallicFactor":0}}"#
    ));
    let prim = format!(
        r#"{{"attributes":{{"POSITION":{p},"NORMAL":{n},"TEXCOORD_0":{uv}}},"indices":{idx},"material":{material}}}"#
    );
    let mesh = w.mesh(&[prim]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    w
}

#[test]
fn a_textured_cube_reads_the_same_from_glb_and_gltf() {
    let w = textured_cube();
    let (a, b) = (read(&w.glb(), None).unwrap(), read(&w.gltf_embedded(), None).unwrap());
    for model in [&a, &b] {
        assert_eq!(model.parts.len(), 1);
        let mesh = &model.parts[0].mesh;
        assert_eq!((mesh.vertices.len(), mesh.triangles.len(), mesh.uvs.len()), (24, 12, 24));
        assert!(mesh.inward_triangles().is_empty(), "faces stay counter-clockwise from outside");
        let b = mesh.bounds().unwrap();
        assert!(close(b.min, Vec3::splat(-0.5)) && close(b.max, Vec3::splat(0.5)), "real size: 1 m, not refitted");
        let look = model.looks[model.parts[0].look];
        assert_eq!(look.image, Some((0, 0)));
        assert_eq!(model.images[0].texture.as_ref().unwrap().mips[0].texels[0], [255, 0, 0, 255]);
        assert!(model.notes.is_empty(), "{:?}", model.notes);
    }
    assert_eq!(a.parts[0].mesh.vertices, b.parts[0].mesh.vertices);
}

#[test]
fn node_trees_place_turn_and_size_their_meshes() {
    let mut w = Writer::default();
    let tri = triangle(&mut w, None);
    let mesh = w.mesh(&[tri]);
    // Child: moved 1 along x, inside a parent turned 90 degrees about y and doubled.
    let child = w.node(&format!(r#""mesh":{mesh},"translation":[1,0,0]"#));
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let parent = w.node(&format!(r#""children":[{child}],"rotation":[0,{h},0,{h}],"scale":[2,2,2]"#));
    // The same mesh again under a column-major matrix moving it 5 up.
    let moved = w.node(&format!(r#""mesh":{mesh},"matrix":[1,0,0,0, 0,1,0,0, 0,0,1,0, 0,5,0,1]"#));
    w.roots = vec![parent, moved];
    let model = read(&w.glb(), None).unwrap();
    let v = &model.parts[0].mesh.vertices;
    assert_eq!(v.len(), 6, "two instances of three corners");
    // (0,0,0) -> moved to (1,0,0), doubled to (2,0,0), turned +90 about y: x goes to -z.
    assert!(close(v[0].pos, Vec3::new(0.0, 0.0, -2.0)), "{:?}", v[0].pos);
    assert!(close(v[1].pos, Vec3::new(0.0, 0.0, -4.0)), "{:?}", v[1].pos);
    assert!(close(v[0].normal, Vec3::new(1.0, 0.0, 0.0)), "the +z face turned to +x: {:?}", v[0].normal);
    assert!(close(v[5].pos, Vec3::new(0.0, 6.0, 0.0)), "{:?}", v[5].pos);
}

#[test]
fn materials_become_parts_and_map_to_lumel_highlights() {
    let mut w = Writer::default();
    let red =
        w.material(r#""pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1],"metallicFactor":0,"roughnessFactor":0.2}"#);
    let blue =
        w.material(r#""pbrMetallicRoughness":{"baseColorFactor":[0,0,1,1],"roughnessFactor":1},"doubleSided":true"#);
    let prims = [
        triangle(&mut w, Some(red)),
        triangle(&mut w, Some(blue)),
        triangle(&mut w, Some(red)),
        triangle(&mut w, None),
    ];
    let mesh = w.mesh(&prims);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    let model = read(&w.glb(), None).unwrap();
    let looks: Vec<usize> = model.parts.iter().map(|p| p.look).collect();
    assert_eq!(looks, [0, 1, 2], "red, blue, then the default material; red's two primitives share a part");
    assert_eq!(model.parts[0].mesh.triangles.len(), 2);
    assert_eq!(model.parts[1].mesh.triangles.len(), 2, "double-sided: a back copy");
    assert!(model.parts[1].mesh.inward_triangles().is_empty(), "the back copy's normals face its way");
    assert_eq!(model.looks[2], looks::DEFAULT_LOOK);
    let red = model.looks[0];
    assert_eq!((red.color, red.metallic, red.roughness), ([1.0, 0.0, 0.0], 0.0, 0.2), "factors map one to one");
    assert_eq!((red.reflectance, red.emissive, red.emissive_strength), (0.5, [0.0; 3], 1.0));
}

#[test]
fn emissive_strength_and_ior_extensions_are_read() {
    let mut w = Writer::default();
    let sign = w.material(
        r#""emissiveFactor":[1,0.5,0],"extensions":{"KHR_materials_emissive_strength":{"emissiveStrength":40},"KHR_materials_ior":{"ior":1.33}}"#,
    );
    let tri = triangle(&mut w, Some(sign));
    let mesh = w.mesh(&[tri]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    w.extra.push(r#""extensionsRequired":["KHR_materials_emissive_strength","KHR_materials_ior"]"#.into());
    let model = read(&w.glb(), None).unwrap();
    let look = model.looks[0];
    assert_eq!((look.emissive, look.emissive_strength), ([1.0, 0.5, 0.0], 40.0));
    // Water: F0 = (0.33 / 2.33)^2 = 0.02006, reflectance sqrt(F0 / 0.16) = 0.3541.
    assert!((look.reflectance - 0.3541).abs() < 1e-3, "{}", look.reflectance);
    assert!(!model.notes.iter().any(|n| n.contains("KHR_materials")), "followed, not noted: {:?}", model.notes);
    assert_eq!(looks::reflectance_of_ior(1.5), 0.5, "glTF's default ior is Lumel's default reflectance");
    assert_eq!((looks::reflectance_of_ior(1.0), looks::reflectance_of_ior(0.0)), (0.0, 1.0));
    let mut w = Writer::default();
    let hot = w.material(r#""extensions":{"KHR_materials_emissive_strength":{"emissiveStrength":-1}}"#);
    let tri = triangle(&mut w, Some(hot));
    let mesh = w.mesh(&[tri]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    assert!(read(&w.glb(), None).unwrap_err().contains("emissiveStrength"));
}

#[test]
fn every_texture_of_a_material_is_read_each_image_once_per_kind() {
    let mut w = textured_cube();
    // The cube's image as all five: color twice (base and emissive), numbers twice, normals once.
    w.materials[0] = r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":0},"roughnessFactor":0.5},
        "normalTexture":{"index":0,"scale":-0.5},"occlusionTexture":{"index":0,"strength":0.25},"emissiveTexture":{"index":0},"emissiveFactor":[1,1,1]}"#
        .into();
    let model = read(&w.glb(), None).unwrap();
    let look = model.looks[model.parts[0].look];
    assert_eq!(look.image, Some((0, 0)));
    // Normal, occlusion, metal/roughness, emissive: the numbers image shared, the color one shared.
    assert_eq!(look.maps, [Some((2, 0)), Some((1, 0)), Some((1, 0)), Some((0, 0))]);
    assert_eq!((look.normal_scale, look.occlusion_strength, look.roughness), (-0.5, 0.25, 0.5));
    assert_eq!(model.images.len(), 3, "decoded once per kind");
    let texel = |i: usize| model.images[i].texture.as_ref().unwrap().mips[0].texels[0];
    assert_eq!((texel(0), texel(1)), ([255, 0, 0, 255], [255, 0, 0, 255]), "level 0 is the bytes as they are");
    // Level 1 of red and blue checks: colors average in linear light, numbers as bytes.
    let level1 = |i: usize| model.images[i].texture.as_ref().unwrap().mips[1].texels[0];
    assert_eq!((level1(0)[0], level1(1)[0]), (188, 128));
    assert!(model.notes.is_empty(), "nothing read past: {:?}", model.notes);
    // Into a scene: the maps are scene images after the scene's own.
    let m = crate::scene_file::models::material(&look, 7);
    let f = m.finish();
    assert_eq!(
        (f.maps.normal, f.maps.occlusion, f.maps.metal_rough, f.maps.emissive),
        (Some(9), Some(8), Some(8), Some(7))
    );
    assert_eq!((f.normal_scale, f.occlusion_strength, f.emissive), (-0.5, 0.25, Vec3::ONE));
    // A part with maps but no base color image still keeps its UVs.
    let mut w = textured_cube();
    w.materials[0] = r#"{"normalTexture":{"index":0}}"#.into();
    let model = read(&w.glb(), None).unwrap();
    assert_eq!(model.parts[0].mesh.uvs.len(), 24);
    w.materials[0] = r#"{"normalTexture":{"index":0,"scale":1e30}}"#.into();
    assert!(read(&w.glb(), None).unwrap_err().contains("materials[0].normalTexture.scale"));
}

#[test]
fn interleaved_views_and_normalized_uvs_read_right() {
    let mut w = Writer::default();
    // Position (12 bytes), normal (12), UV as two normalized u16 (4) and padding (4): stride 32.
    let mut bytes = Vec::new();
    for (p, uv) in [([0.0f32, 0.0, 0.0], [0u16, 65535]), ([1.0, 0.0, 0.0], [65535, 65535]), ([0.0, 1.0, 0.0], [0, 0])] {
        bytes.extend(f32_bytes(&p));
        bytes.extend(f32_bytes(&[0.0, 0.0, 1.0]));
        bytes.extend(uv.iter().flat_map(|v| v.to_le_bytes()));
        bytes.extend([0; 4]);
    }
    let view = w.view(&bytes, Some(32));
    let pos = w.accessor(&format!(r#""bufferView":{view},"componentType":5126,"count":3,"type":"VEC3""#));
    let nrm =
        w.accessor(&format!(r#""bufferView":{view},"byteOffset":12,"componentType":5126,"count":3,"type":"VEC3""#));
    let uv = w.accessor(&format!(
        r#""bufferView":{view},"byteOffset":24,"componentType":5123,"normalized":true,"count":3,"type":"VEC2""#
    ));
    let png = crate::png::encode_rgba(1, 1, &[[9, 9, 9, 255]]);
    let texture = w.png_texture(&png);
    let material = w.material(&format!(r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":{texture}}}}}"#));
    let mesh = w.mesh(&[format!(
        r#"{{"attributes":{{"POSITION":{pos},"NORMAL":{nrm},"TEXCOORD_0":{uv}}},"material":{material}}}"#
    )]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    let mesh = &read(&w.glb(), None).unwrap().parts[0].mesh;
    assert_eq!(mesh.uvs, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    assert!(
        close(mesh.vertices[1].pos, Vec3::new(1.0, 0.0, 0.0))
            && close(mesh.vertices[2].normal, Vec3::new(0.0, 0.0, 1.0))
    );
}

#[test]
fn missing_normals_become_flat_ones() {
    let mut w = Writer::default();
    let tri = triangle(&mut w, None);
    let mesh = w.mesh(&[tri]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    let model = read(&w.glb(), None).unwrap();
    assert_eq!(model.flat_normals, 1);
    assert!(model.parts[0].mesh.vertices.iter().all(|v| close(v.normal, Vec3::new(0.0, 0.0, 1.0))));
}

#[test]
fn sparse_accessors_replace_their_listed_elements() {
    let mut w = Writer::default();
    let base = w.view(&f32_bytes(&[0.0, 0.0, 0.0, 9.0, 9.0, 9.0, 0.0, 1.0, 0.0]), None);
    let which = w.view(&1u16.to_le_bytes(), None);
    let values = w.view(&f32_bytes(&[1.0, 0.0, 0.0]), None);
    let sparse = format!(
        r#""bufferView":{base},"componentType":5126,"count":3,"type":"VEC3","sparse":{{"count":1,"indices":{{"bufferView":{which},"componentType":5123}},"values":{{"bufferView":{values}}}}}"#
    );
    let pos = w.accessor(&sparse);
    let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos}}}}}"#)]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    let mesh = &read(&w.glb(), None).unwrap().parts[0].mesh;
    assert!(close(mesh.vertices[1].pos, Vec3::new(1.0, 0.0, 0.0)), "{:?}", mesh.vertices[1].pos);
}

#[test]
fn strips_fans_and_mirrors_keep_faces_outward() {
    for mode in [5, 6] {
        let mut w = Writer::default();
        let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0], "VEC3");
        let corners: Vec<u16> = if mode == 5 { vec![0, 1, 2, 3] } else { vec![0, 1, 3, 2] };
        let idx = w.indices(&corners);
        let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos}}},"indices":{idx},"mode":{mode}}}"#)]);
        w.roots = vec![w.node(&format!(r#""mesh":{mesh},"scale":[-1,1,1]"#))];
        let mesh = &read(&w.glb(), None).unwrap().parts[0].mesh;
        assert_eq!(mesh.triangles.len(), 2, "mode {mode}");
        for t in &mesh.triangles {
            let p = t.map(|i| mesh.vertices[i as usize].pos);
            let facing = (p[1] - p[0]).cross(p[2] - p[0]);
            assert!(facing.z > 0.0, "mode {mode}: mirrored in x, still facing +z (winding reversed)");
        }
    }
}

#[test]
fn notes_say_what_was_read_past() {
    let mut w = textured_cube();
    w.materials[0] =
        r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}},"normalTexture":{"index":0,"texCoord":1},"alphaMode":"BLEND"}"#
            .into();
    w.samplers.push(r#"{"wrapS":33071}"#.into());
    w.textures[0] = r#"{"source":0,"sampler":0}"#.into();
    w.extra.push(r#""animations":[{"channels":[],"samplers":[]}],"extensionsUsed":["KHR_materials_clearcoat"]"#.into());
    let model = read(&w.glb(), None).unwrap();
    for wanted in ["more than one UV set", "see-through", "extension KHR_materials_clearcoat"] {
        assert!(model.notes.iter().any(|n| n.contains(wanted)), "{wanted} in {:?}", model.notes);
    }
    // Animations are read, not read past: the model gets a rig with its (empty) clip.
    assert_eq!(model.rig.map(|r| r.clips.len()), Some(1));
    let mut w = textured_cube();
    w.materials[0] = r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}"#.into();
    w.samplers.push(r#"{"wrapS":33071}"#.into());
    w.textures[0] = r#"{"source":0,"sampler":0}"#.into();
    assert!(read(&w.glb(), None).unwrap().notes[0].contains("samplers"));
}

#[test]
fn mask_becomes_a_cutout_and_its_cutoff_must_be_a_share() {
    let base = r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}"#;
    for (extra, want) in [("", 0.0), (r#","alphaMode":"MASK""#, 0.5), (r#","alphaMode":"MASK","alphaCutoff":0.3"#, 0.3)]
    {
        let mut w = textured_cube();
        w.materials[0] = format!("{base}{extra}}}");
        let model = read(&w.glb(), None).unwrap();
        assert_eq!(model.looks[model.parts[0].look].cutout, want, "{extra}");
        assert!(model.notes.is_empty(), "{extra}: {:?}", model.notes);
    }
    let mut w = textured_cube();
    w.materials[0] = format!(r#"{base},"alphaMode":"MASK","alphaCutoff":1.5}}"#);
    let error = read(&w.glb(), None).err().unwrap();
    assert!(error.contains("alphaCutoff: 1.5 must be from 0 to 1"), "{error}");
}

#[test]
fn mask_multiplies_the_base_color_factors_alpha_in() {
    // (texture, factor alpha, cutoff) -> the part kept, and its cutout.
    let cases = [
        (true, 0.6, 0.3, Some(0.5)),  // texture x 0.6 >= 0.3 <=> texture >= 0.5
        (true, 0.2, 0.5, None),       // at most 0.2 anywhere: all of it cut
        (false, 0.2, 0.5, None),      // no texture: alpha 0.2 everywhere, under the cutoff
        (false, 0.8, 0.5, Some(0.0)), // no texture, over the cutoff: whole
        (false, 0.0, 0.0, Some(0.0)), // a cutoff of 0 keeps everything
    ];
    for (texture, alpha, cutoff, want) in cases {
        let mut w = textured_cube();
        let image = if texture { r#","baseColorTexture":{"index":0}"# } else { "" };
        w.materials[0] = format!(
            r#"{{"pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,{alpha}]{image}}},"alphaMode":"MASK","alphaCutoff":{cutoff}}}"#
        );
        let case = format!("texture {texture}, alpha {alpha}, cutoff {cutoff}");
        match (read(&w.glb(), None), want) {
            (Ok(model), Some(want)) => {
                let got = model.looks[model.parts[0].look].cutout;
                assert!((got - want).abs() < 1e-6 && model.notes.is_empty(), "{case}: {got}, {:?}", model.notes);
            }
            // Its only part is cut everywhere: an error, never an invisible model.
            (Err(e), None) => assert!(e.contains("all of it is cut"), "{case}: {e}"),
            (got, _) => panic!("{case}: {:?}", got.map(|m| m.parts.len())),
        }
    }
    // Two parts, one cut everywhere: the other stays, and the note says one was left out.
    let mut w = Writer::default();
    let (p, n, uv, idx) = cube();
    let (p, n, uv, idx) = (w.floats(&p, "VEC3"), w.floats(&n, "VEC3"), w.floats(&uv, "VEC2"), w.indices(&idx));
    let gone = w.material(r#""pbrMetallicRoughness":{"baseColorFactor":[1,1,1,0.1]},"alphaMode":"MASK""#);
    let kept = w.material(r#""pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1]},"alphaMode":"MASK""#);
    let prim = |m| {
        format!(r#"{{"attributes":{{"POSITION":{p},"NORMAL":{n},"TEXCOORD_0":{uv}}},"indices":{idx},"material":{m}}}"#)
    };
    let mesh = w.mesh(&[prim(gone), prim(kept)]);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    let model = read(&w.glb(), None).unwrap();
    assert_eq!(model.parts.len(), 1);
    assert_eq!(model.looks[model.parts[0].look].color, [1.0, 0.0, 0.0], "the red part stays");
    assert!(model.notes.iter().any(|n| n.contains("1 part(s) cut everywhere")), "{:?}", model.notes);
}

#[test]
fn errors_name_the_json_path() {
    let cases: [(&str, &str, &str); 7] = [
        (
            "accessors",
            r#"{"bufferView":0,"componentType":5126,"count":99,"type":"VEC3"}"#,
            "accessors[0]: 99 elements from byte 0 don't fit",
        ),
        (
            "accessors",
            r#"{"bufferView":0,"componentType":5125,"normalized":true,"count":1,"type":"VEC3"}"#,
            "normalized: can't be true",
        ),
        (
            "accessors",
            r#"{"bufferView":0,"componentType":5126,"count":1,"type":"MAT4"}"#,
            "type: is MAT4, here it must be VEC3",
        ),
        ("accessors", r#"{"bufferView":0,"componentType":5126,"count":0,"type":"VEC3"}"#, "count: 0 must be from 1"),
        (
            "meshes",
            r#"{"primitives":[{"attributes":{"POSITION":0},"mode":1}]}"#,
            "primitives[0].mode: 1 draws points or lines",
        ),
        (
            "meshes",
            r#"{"primitives":[{"attributes":{"POSITION":0},"indices":0}]}"#,
            "type: is VEC3, here it must be SCALAR",
        ),
        ("nodes", r#"{"mesh":0,"rotation":[0,0,0,2]}"#, "rotation: must be a unit quaternion"),
    ];
    for (list, item, wanted) in cases {
        let mut w = Writer::default();
        let tri = triangle(&mut w, None);
        let mesh = w.mesh(&[tri]);
        w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
        match list {
            "accessors" => w.accessors[0] = item.into(),
            "meshes" => w.meshes[0] = item.into(),
            _ => w.nodes[0] = item.into(),
        }
        let err = read(&w.glb(), None).unwrap_err();
        assert!(err.contains(wanted), "{err} (wanted {wanted})");
    }
}

#[test]
fn node_graphs_must_be_trees() {
    for (nodes, wanted) in [
        (r#"{"children":[1]},{"children":[0]}"#, "node 0 is a child of another node"),
        (r#"{"children":[0]}"#, "already has a parent or is this node"),
        (r#"{"children":[1,1]},{}"#, "node 1 is listed twice"),
        (r#"{"children":[1]},{}"#, "node 1 is a child of another node"),
    ] {
        let json =
            format!(r#"{{"asset":{{"version":"2.0"}},"nodes":[{nodes}],"scene":0,"scenes":[{{"nodes":[0,1]}}]}}"#);
        let json = if nodes.contains("[0]}") && !nodes.contains("},{") { json.replace("[0,1]", "[0]") } else { json };
        let err = read(json.as_bytes(), None).unwrap_err();
        assert!(err.contains(wanted), "{err} (wanted {wanted})");
    }
    let required = r#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
    assert!(read(required.as_bytes(), None).unwrap_err().contains("needs KHR_draco_mesh_compression"));
    assert!(read(br#"{"asset":{"version":"1.0"}}"#, None).unwrap_err().contains("only glTF 2"));
    assert!(read(br#"{"asset":{"version":"2.0"}}"#, None).unwrap_err().contains("nothing to draw"));
}

#[test]
fn a_model_far_past_the_triangle_cap_is_refused_before_it_is_built() {
    // 2000 nodes each showing a mesh of 3000 triangles is 6 million: over the cap.
    let mut w = Writer::default();
    let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let idx = w.view(&vec![0u8; 9000 * 2], None);
    let idx = w.accessor(&format!(r#""bufferView":{idx},"componentType":5123,"count":9000,"type":"SCALAR""#));
    let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos}}},"indices":{idx}}}"#)]);
    w.roots = (0..2000).map(|_| w.node(&format!(r#""mesh":{mesh}"#))).collect();
    let started = std::time::Instant::now();
    let err = read(&w.glb(), None).unwrap_err();
    assert!(err.contains("has 6000000 triangles, more than the 4000000"), "{err}");
    assert!(started.elapsed().as_secs_f32() < 5.0);
}
