//! Hostile files the reviewer found: transforms that overflow to infinity,
//! JSON objects with very many keys, one huge accessor used many times,
//! and buffers that add up past the cap. Each must fail fast or read fast.

use super::writer::Writer;
use super::*;
use std::time::Instant;

/// One triangle shown by a child node inside a parent node, both with `fields`.
fn nested(parent: &str, child: &str) -> Vec<u8> {
    let mut w = Writer::default();
    let pos = w.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], "VEC3");
    let mesh = w.mesh(&[format!(r#"{{"attributes":{{"POSITION":{pos}}}}}"#)]);
    let child = w.node(&format!(r#""mesh":{mesh}{child}"#));
    w.roots = vec![w.node(&format!(r#""children":[{child}]{parent}"#))];
    w.glb()
}

#[test]
fn transforms_that_overflow_are_an_error_not_infinite_vertices() {
    let big = r#","scale":[1e20,1e20,1e20]"#;
    let err = read(&nested(big, big), None).unwrap_err();
    assert!(err.contains("nodes[0]") && err.contains("not a finite number"), "{err}");
    let err = read(&nested("", r#","scale":[1e38,1e38,1e38],"translation":[3e38,0,0]"#), None).unwrap_err();
    assert!(err.contains("not a finite number"), "{err}");
    assert!(read(&nested(r#","scale":[1e3,1e3,1e3]"#, big), None).is_err(), "1e23 m: its normal overflows");
    assert!(read(&nested(r#","scale":[2,2,2]"#, r#","translation":[1,0,0]"#), None).is_ok());
}

#[test]
fn an_object_with_very_many_keys_parses_fast() {
    let keys: Vec<String> = (0..100_000).map(|i| format!(r#""k{i}":0"#)).collect();
    let text = format!(r#"{{"extras":{{{}}}}}"#, keys.join(","));
    let started = Instant::now();
    assert!(json::parse(text.as_bytes()).is_ok());
    assert!(started.elapsed().as_secs_f32() < 1.0, "{:?}", started.elapsed());
    let twice = format!(r#"{{"a":0,{},"a":1}}"#, keys.join(","));
    assert!(json::parse(twice.as_bytes()).unwrap_err().contains(r#"the key "a" is there twice"#));
}

/// `primitives` primitives, each a triangle whose positions come from accessor
/// `big[k % big.len()]` of 2^24 VEC3s with no bufferView (all zeros).
fn big_accessors(distinct: usize, primitives: usize) -> Vec<u8> {
    let mut w = Writer::default();
    let idx = w.indices(&[0, 1, 2]);
    let big: Vec<usize> =
        (0..distinct).map(|_| w.accessor(r#""componentType":5126,"count":16777216,"type":"VEC3""#)).collect();
    let prims: Vec<String> = (0..primitives)
        .map(|k| format!(r#"{{"attributes":{{"POSITION":{}}},"indices":{idx}}}"#, big[k % distinct]))
        .collect();
    let mesh = w.mesh(&prims);
    w.roots = vec![w.node(&format!(r#""mesh":{mesh}"#))];
    w.glb()
}

#[test]
fn a_huge_accessor_used_many_times_is_read_once_and_many_are_capped() {
    let started = Instant::now();
    let model = read(&big_accessors(1, 20), None).unwrap();
    assert_eq!(model.triangles(), 20);
    assert!(started.elapsed().as_secs_f32() < 2.0, "{:?}", started.elapsed());
    let err = read(&big_accessors(2, 2), None).unwrap_err();
    assert!(err.contains("accessors[2]") && err.contains("numbers"), "{err}");
}

#[test]
fn buffers_together_are_capped_before_any_is_read() {
    // Three of the biggest buffers allowed, all naming the same file.
    let one = format!(r#"{{"byteLength":{},"uri":"a.bin"}}"#, data::MAX_BUFFER);
    let json = format!(r#"{{"asset":{{"version":"2.0"}},"buffers":[{one},{one},{one}]}}"#);
    let err = read(json.as_bytes(), Some(Path::new("no such folder"))).unwrap_err();
    assert!(err.contains("buffers[2]") && err.contains("all buffers together"), "{err}");
}
