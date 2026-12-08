//! The example models in `scenes/models/`, made here with the test writer
//! and pinned: a test fails when a file differs from what this code writes
//! (`UPDATE_PICTURES=1` writes them again, like the scene images).
//!
//! - `gizmo.glb`: the axes, to prove which way a glTF model faces: a white
//!   centre cube with an "F" on every side (upright and unmirrored when
//!   right), a red arm along +X, a green one along +Y and a shorter blue
//!   one along +Z (glTF's "front"). One bar mesh, turned into each arm by
//!   its node (quaternions, a scale); four materials, so four parts; the
//!   blue one metallic.
//! - `crate.gltf` with `crate.bin` and `crate.jpg`: a 1 m crate in separate
//!   files, its planks a JPEG (written by `jpeg::tests::encode`, 4:2:0).

use super::writer::{cube, Writer};

/// A 16x16 picture: a dark "F" on white, rows from the top.
fn letter_f() -> Vec<u8> {
    let rows = [
        "................",
        "................",
        "...##########...",
        "...##########...",
        "...##...........",
        "...##...........",
        "...##...........",
        "...########.....",
        "...########.....",
        "...##...........",
        "...##...........",
        "...##...........",
        "...##...........",
        "...##...........",
        "................",
        "................",
    ];
    let texels: Vec<[u8; 4]> = rows
        .iter()
        .flat_map(|r| r.bytes())
        .map(|b| if b == b'#' { [30, 30, 40, 255] } else { [245, 245, 240, 255] })
        .collect();
    crate::png::encode_rgba(16, 16, &texels)
}

pub fn gizmo() -> Writer {
    let mut w = Writer::default();
    let (p, n, uv, idx) = cube();
    let centre: Vec<f32> = p.iter().map(|v| v * 0.6).collect();
    let (cp, cn, cuv, cidx) = (w.floats(&centre, "VEC3"), w.floats(&n, "VEC3"), w.floats(&uv, "VEC2"), w.indices(&idx));
    let bar: Vec<f32> = p.chunks(3).flat_map(|v| [v[0] * 0.1, v[1], v[2] * 0.1]).collect();
    let (bp, bn) = (w.floats(&bar, "VEC3"), cn);
    let texture = w.png_texture(&letter_f());
    let looks = [
        format!(
            r#""pbrMetallicRoughness":{{"baseColorTexture":{{"index":{texture}}},"metallicFactor":0,"roughnessFactor":0.6}}"#
        ),
        r#""pbrMetallicRoughness":{"baseColorFactor":[0.85,0.1,0.08,1],"metallicFactor":0,"roughnessFactor":0.4}"#
            .into(),
        r#""pbrMetallicRoughness":{"baseColorFactor":[0.1,0.7,0.15,1],"metallicFactor":0,"roughnessFactor":0.9}"#
            .into(),
        r#""pbrMetallicRoughness":{"baseColorFactor":[0.15,0.3,0.95,1],"metallicFactor":1,"roughnessFactor":0.35}"#
            .into(),
    ];
    let materials: Vec<usize> = looks.iter().map(|l| w.material(l)).collect();
    let centre = w.mesh(&[format!(
        r#"{{"attributes":{{"POSITION":{cp},"NORMAL":{cn},"TEXCOORD_0":{cuv}}},"indices":{cidx},"material":{}}}"#,
        materials[0]
    )]);
    let arm = |w: &mut Writer, material: usize| {
        w.mesh(&[format!(
            r#"{{"attributes":{{"POSITION":{bp},"NORMAL":{bn}}},"indices":{cidx},"material":{material}}}"#
        )])
    };
    let (x, y, z) = (arm(&mut w, materials[1]), arm(&mut w, materials[2]), arm(&mut w, materials[3]));
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let children = [
        w.node(&format!(r#""name":"centre","mesh":{centre}"#)),
        // The bar stands along +Y: -90 degrees about Z lays it along +X.
        w.node(&format!(r#""name":"x","mesh":{x},"rotation":[0,0,{},{h}],"translation":[0.8,0,0]"#, -h)),
        w.node(&format!(r#""name":"y","mesh":{y},"translation":[0,0.8,0]"#)),
        // +90 degrees about X lays it along +Z; scaled to 0.6 m along its length.
        w.node(&format!(r#""name":"z","mesh":{z},"rotation":[{h},0,0,{h}],"scale":[1,0.6,1],"translation":[0,0,0.6]"#)),
    ];
    let list: Vec<String> = children.iter().map(|c| c.to_string()).collect();
    w.roots = vec![w.node(&format!(r#""name":"gizmo","children":[{}]"#, list.join(",")))];
    w
}

/// Planks: warm wood bands with dark gaps and a fine grain, 64x64.
fn planks() -> Vec<[u8; 3]> {
    (0..64 * 64)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            if y % 16 == 0 || (x + (y / 16) * 23) % 64 == 0 {
                return [60, 40, 25];
            }
            let grain = (x * 7 + y * 13) % 11 - 5 + if (y + x / 9) % 5 == 0 { -12 } else { 0 };
            [(176 + grain) as u8, (124 + grain) as u8, (72 + grain / 2) as u8]
        })
        .collect()
}

/// The crate's .gltf, .bin and .jpg.
pub fn crate_files() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut w = Writer::default();
    let (p, n, uv, idx) = cube();
    let (p, n, uv, idx) = (w.floats(&p, "VEC3"), w.floats(&n, "VEC3"), w.floats(&uv, "VEC2"), w.indices(&idx));
    w.images.push(r#"{"uri":"crate.jpg"}"#.into());
    w.textures.push(r#"{"source":0}"#.into());
    let m = w.material(
        r#""pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicFactor":0,"roughnessFactor":0.85}"#,
    );
    let mesh = w.mesh(&[format!(
        r#"{{"attributes":{{"POSITION":{p},"NORMAL":{n},"TEXCOORD_0":{uv}}},"indices":{idx},"material":{m}}}"#
    )]);
    w.roots = vec![w.node(&format!(r#""name":"crate","mesh":{mesh}"#))];
    let jpeg = crate::jpeg::tests::encode(64, 64, &planks(), false, (2, 2), 6, 0);
    (w.json(Some("crate.bin")).into_bytes(), w.bin.clone(), jpeg)
}

#[test]
fn the_example_models_are_the_generated_ones_and_load() {
    let (gltf, bin, jpg) = crate_files();
    let files = [("gizmo.glb", gizmo().glb()), ("crate.gltf", gltf), ("crate.bin", bin), ("crate.jpg", jpg)];
    for (name, bytes) in &files {
        let path = format!("scenes/models/{name}");
        if std::env::var_os("UPDATE_PICTURES").is_some() {
            std::fs::create_dir_all("scenes/models").unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        assert!(
            std::fs::read(&path).unwrap_or_default() == *bytes,
            "{path} differs from its generator; UPDATE_PICTURES=1 writes it"
        );
    }
    let gizmo = super::load(std::path::Path::new("scenes/models/gizmo.glb")).unwrap();
    assert_eq!((gizmo.parts.len(), gizmo.triangles(), gizmo.notes.len()), (4, 48, 0));
    let tips: Vec<_> = gizmo.parts[1..].iter().map(|p| p.mesh.bounds().unwrap().max).collect();
    assert!(
        (tips[0].x - 1.3).abs() < 1e-5 && (tips[1].y - 1.3).abs() < 1e-5 && (tips[2].z - 0.9).abs() < 1e-5,
        "{tips:?}"
    );
    let crate_model = super::load(std::path::Path::new("scenes/models/crate.gltf")).unwrap();
    let texture = crate_model.images[0].texture.as_ref().expect("the JPEG decodes");
    assert_eq!((texture.mips[0].width, texture.mips[0].height), (64, 64));
}
