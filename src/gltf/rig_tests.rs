//! Skins and clips: the example figure read back, its file pinned, and every
//! broken or hostile rig refused with its JSON path, never a panic.

use super::figure::{figure, BONES};
use super::read;
use super::writer::Writer;
use crate::math::Vec3;

#[test]
fn the_figure_file_is_made_by_this_code() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/models/figure.gltf");
    let made = figure();
    if std::env::var("UPDATE_PICTURES").is_ok() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &made).unwrap();
    }
    let kept = std::fs::read(&path).expect("scenes/models/figure.gltf (UPDATE_PICTURES=1 writes it)");
    assert!(kept == made, "scenes/models/figure.gltf differs from figure.rs: UPDATE_PICTURES=1 writes it again");
}

#[test]
fn the_figure_reads_with_its_bones_skin_and_clips() {
    let model = read(&figure(), None).unwrap();
    assert!(model.notes.is_empty(), "{:?}", model.notes);
    let rig = model.rig.expect("skins and animations give a rig");
    assert_eq!(rig.nodes.len(), BONES.len() + 1);
    assert_eq!(rig.palette.len(), BONES.len());
    let names: Vec<&str> = rig.clips.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["idle", "walk", "wave"]);
    assert_eq!(rig.clips.iter().map(|c| c.length).collect::<Vec<_>>(), [3.0, 1.0, 1.0]);
    assert_eq!(rig.node("HAND.r"), Some(8), "bones are found in any case");
    assert_eq!(model.parts.len(), 3);
    for part in &model.parts {
        let skin = part.skin.as_ref().expect("every part of a rigged model has a skin");
        assert_eq!(skin.bind.len(), part.mesh.vertices.len());
        assert!(skin.weights.iter().all(|w| (w.iter().sum::<f32>() - 1.0).abs() < 1e-5));
        // At rest the inverse binds undo the joints: drawn where the file puts the vertices.
        for (posed, bind) in part.mesh.vertices.iter().zip(&skin.bind) {
            assert!((posed.pos - bind.pos).length() < 1e-5, "{posed:?} {bind:?}");
        }
        assert!(part.mesh.inward_triangles().is_empty());
    }
    let all = model.parts.iter().flat_map(|p| p.mesh.vertices.iter().map(|v| v.pos));
    let b = crate::math::Aabb::around(all).unwrap();
    assert!((b.max.y - 1.8).abs() < 0.02 && b.min.y.abs() < 0.03, "{b:?}");
}

#[test]
fn a_model_without_skins_or_clips_keeps_its_baked_meshes() {
    let model = read(&super::tests::textured_cube().glb(), None).unwrap();
    assert!(model.rig.is_none() && model.parts.iter().all(|p| p.skin.is_none()));
}

/// A one-triangle skinned model with `skin` and `extra` fields, and joints `joints`.
fn skinned(skin: &str, extra: &str, joints: &[u8]) -> Vec<u8> {
    let mut w = Writer::default();
    let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let weights = w.floats(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], "VEC4");
    let view = w.view(joints, None);
    let j =
        w.accessor(&format!(r#""bufferView":{view},"componentType":5121,"count":{},"type":"VEC4""#, joints.len() / 4));
    let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos},"JOINTS_0":{j},"WEIGHTS_0":{weights}}}}}"#)]);
    let bone = w.node(r#""name":"bone","translation":[0,1,0]"#);
    let body = w.node(&format!(r#""mesh":{mesh},"skin":0"#));
    w.roots = vec![bone, body];
    w.extra.push(format!(r#""skins":[{skin}]"#));
    if !extra.is_empty() {
        w.extra.push(extra.into());
    }
    w.glb()
}

#[test]
fn a_skinned_vertex_follows_its_joint_and_zero_weights_go_to_the_first() {
    let model = read(&skinned(r#"{"joints":[0]}"#, "", &[0; 12]), None).unwrap();
    let v = &model.parts[0].mesh.vertices;
    // No inverse binds: the bone's place (y + 1) moves every vertex; the mesh node's own place is ignored.
    assert_eq!(v.iter().map(|v| v.pos).collect::<Vec<_>>()[0], Vec3::new(0.0, 1.0, 0.0));
    assert_eq!(model.parts[0].skin.as_ref().unwrap().weights[2], [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn broken_rigs_say_where() {
    let anim =
        |sampler: &str, channel: &str| format!(r#""animations":[{{"samplers":[{sampler}],"channels":[{channel}]}}]"#);
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (skinned(r#"{"joints":[0]}"#, "", &[0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]), "JOINTS_0: vertex 1 names joint 3"),
        (skinned(r#"{"joints":[]}"#, "", &[0; 12]), "skins[0].joints: must be a non-empty array"),
        (skinned(r#"{"joints":[7]}"#, "", &[0; 12]), "skins[0].joints[0]: must be the index"),
        (skinned(r#"{"joints":[0],"inverseBindMatrices":0}"#, "", &[0; 12]), "MAT4"),
        (
            skinned(
                r#"{"joints":[0]}"#,
                &anim(r#"{"input":0,"output":0}"#, r#"{"sampler":0,"target":{"node":0,"path":"wobble"}}"#),
                &[0; 12],
            ),
            "'wobble' is not a glTF animation path",
        ),
        (
            skinned(
                r#"{"joints":[0]}"#,
                &anim(r#"{"input":1,"output":0}"#, r#"{"sampler":0,"target":{"node":0,"path":"translation"}}"#),
                &[0; 12],
            ),
            "SCALAR",
        ),
        (
            skinned(
                r#"{"joints":[0]}"#,
                &anim(
                    r#"{"input":0,"output":0,"interpolation":"SMOOTH"}"#,
                    r#"{"sampler":0,"target":{"node":0,"path":"translation"}}"#,
                ),
                &[0; 12],
            ),
            "'SMOOTH' is not LINEAR",
        ),
        (
            skinned(
                r#"{"joints":[0]}"#,
                &anim(r#"{"input":0,"output":0}"#, r#"{"sampler":3,"target":{"node":0,"path":"translation"}}"#),
                &[0; 12],
            ),
            "sampler 3 is not there",
        ),
    ];
    for (file, wanted) in cases {
        let e = read(&file, None).unwrap_err();
        assert!(e.contains(wanted), "{wanted} in {e}");
    }
}

#[test]
fn many_skins_sharing_one_big_matrix_accessor_decode_it_once() {
    // 8192 one-joint skins all naming one 32768-matrix accessor: decoding it
    // per skin took about 28 s; read once, it takes milliseconds.
    let mut w = Writer::default();
    let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let weights = w.floats(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], "VEC4");
    let view = w.view(&[0; 12], None);
    let j = w.accessor(&format!(r#""bufferView":{view},"componentType":5121,"count":3,"type":"VEC4""#));
    let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let mats = w.floats(&identity.repeat(1 << 15), "MAT4");
    let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos},"JOINTS_0":{j},"WEIGHTS_0":{weights}}}}}"#)]);
    let bone = w.node(r#""name":"bone""#);
    let body = w.node(&format!(r#""mesh":{mesh},"skin":0"#));
    w.roots = vec![bone, body];
    let skin = format!(r#"{{"joints":[0],"inverseBindMatrices":{mats}}}"#);
    w.extra.push(format!(r#""skins":[{}]"#, vec![skin; 8192].join(",")));
    let started = std::time::Instant::now();
    let model = read(&w.glb(), None).unwrap();
    assert_eq!(model.rig.unwrap().palette.len(), 8192);
    assert!(started.elapsed().as_secs_f32() < 3.0, "took {:?}", started.elapsed());
}

/// A model whose only animation has `times` and translation `values` on node 0.
fn clip(times: &[f32], values: &[f32], interp: &str, twice: bool) -> Result<super::Model, String> {
    let mut w = super::tests::textured_cube();
    let (input, output) = (w.floats(times, "SCALAR"), w.floats(values, "VEC3"));
    let second = if twice { r#",{"sampler":0,"target":{"node":0,"path":"translation"}}"# } else { "" };
    w.extra.push(format!(
        r#""animations":[{{"samplers":[{{"input":{input},"output":{output},"interpolation":"{interp}"}}],"channels":[{{"sampler":0,"target":{{"node":0,"path":"translation"}}}}{second}]}}]"#
    ));
    read(&w.glb(), None)
}

#[test]
fn key_times_and_counts_are_checked() {
    assert!(clip(&[0.0, 1.0], &[0.0; 6], "LINEAR", false).is_ok());
    for (times, values, interp, twice, wanted) in [
        (&[1.0, 1.0][..], &[0.0; 6][..], "LINEAR", false, "key time 1 is not above"),
        (&[-1.0, 1.0][..], &[0.0; 6][..], "LINEAR", false, "must not be negative"),
        (&[0.0, 1.0][..], &[0.0; 9][..], "LINEAR", false, "needs 2"),
        (&[0.0, 1.0][..], &[0.0; 6][..], "CUBICSPLINE", false, "needs 6"),
        (&[0.0, 1.0][..], &[0.0; 6][..], "LINEAR", true, "already has a channel"),
    ] {
        let e = clip(times, values, interp, twice).unwrap_err();
        assert!(e.contains(wanted), "{wanted} in {e}");
    }
}

#[test]
fn a_rigid_mesh_rides_its_animated_node() {
    // The cube's own node, moved by a clip: no skin, still a rig (it can move).
    let model = clip(&[0.0, 1.0], &[0.0, 0.0, 0.0, 0.0, 2.0, 0.0], "STEP", false).unwrap();
    let rig = model.rig.unwrap();
    assert_eq!((rig.palette.len(), rig.clips[0].length), (1, 1.0));
    let skin = model.parts[0].skin.as_ref().unwrap();
    assert!(skin.joints.iter().all(|j| *j == [0; 4]));
}
