//! (ignored) How long reading a 100,000-triangle .glb takes (positions,
//! normals, UVs, 32-bit indices, one material), median of 9 runs.
//! `cargo test --release --test gltf_speed -- --ignored --nocapture`

use std::time::Instant;

/// A .glb of a `side` x `side` grid of quads (2 triangles each) as one primitive.
fn grid_glb(side: usize) -> Vec<u8> {
    let n = side + 1;
    let mut bin = Vec::new();
    for v in 0..n * n {
        let (x, z) = ((v % n) as f32 / side as f32, (v / n) as f32 / side as f32);
        bin.extend([x, (x * 9.0).sin() * 0.05, z].iter().flat_map(|f| f.to_le_bytes()));
    }
    let normals = bin.len();
    for _ in 0..n * n {
        bin.extend([0.0f32, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()));
    }
    let uvs = bin.len();
    for v in 0..n * n {
        bin.extend([(v % n) as f32 / side as f32, (v / n) as f32 / side as f32].iter().flat_map(|f| f.to_le_bytes()));
    }
    let indices = bin.len();
    for q in 0..side * side {
        let (x, z) = (q % side, q / side);
        let a = (z * n + x) as u32;
        let (b, c, d) = (a + 1, a + n as u32, a + n as u32 + 1);
        bin.extend([a, c, b, b, c, d].iter().flat_map(|i| i.to_le_bytes()));
    }
    let (count, tris) = (n * n, side * side * 6);
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{len}}}],"bufferViews":[{{"buffer":0,"byteLength":{normals}}},{{"buffer":0,"byteOffset":{normals},"byteLength":{nl}}},{{"buffer":0,"byteOffset":{uvs},"byteLength":{ul}}},{{"buffer":0,"byteOffset":{indices},"byteLength":{il}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{count},"type":"VEC3"}},{{"bufferView":1,"componentType":5126,"count":{count},"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":{count},"type":"VEC2"}},{{"bufferView":3,"componentType":5125,"count":{tris},"type":"SCALAR"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3}}]}}],"nodes":[{{"mesh":0}}],"scene":0,"scenes":[{{"nodes":[0]}}]}}"#,
        len = bin.len(),
        nl = uvs - normals,
        ul = indices - uvs,
        il = bin.len() - indices,
    );
    let mut json = json.into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

#[test]
#[ignore]
fn load_time_for_a_100k_triangle_glb() {
    let bytes = grid_glb(224); // 224 * 224 * 2 = 100,352 triangles
    let mut times: Vec<f64> = (0..9)
        .map(|_| {
            let start = Instant::now();
            let model = lumel::gltf::read(&bytes, None).unwrap();
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(model.triangles(), 100_352);
            ms
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("100,352 triangles ({} KB .glb): {:.1} ms to read (median of 9)", bytes.len() / 1024, times[4]);
}
