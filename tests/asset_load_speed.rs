//! (ignored) How long loading the showcase takes, step by step: decoding its
//! nine PNGs (6.7 MB), importing them with their mips, its model, and the
//! whole scene read (`check`'s load). Median of 7 runs each.
//! `cargo test --release --test asset_load_speed -- --ignored --nocapture`

use lumel::texture::import::{import_as, Kind};
use std::time::Instant;

fn median_ms(mut run: impl FnMut()) -> (f64, f64, f64) {
    let mut times: Vec<f64> = (0..7)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[3], times[0], times[6])
}

fn report(what: &str, (median, low, high): (f64, f64, f64)) {
    println!("{what}: {median:.1} ms (range {low:.1} to {high:.1})");
}

#[test]
#[ignore]
fn showcase_load_time() {
    let names = ["granite", "limestone", "sandstone"];
    let files: Vec<(Kind, Vec<u8>)> = names
        .iter()
        .flat_map(|n| [("color", Kind::Color), ("arm", Kind::Data), ("normal", Kind::Normal)].map(move |k| (n, k)))
        .map(|(n, (part, kind))| (kind, std::fs::read(format!("scenes/showcase/{n}-{part}.png")).unwrap()))
        .collect();
    let bytes: usize = files.iter().map(|f| f.1.len()).sum();
    println!("{} PNGs, {} KB", files.len(), bytes / 1024);
    report(
        "decode all, one after another",
        median_ms(|| {
            for (_, b) in &files {
                drop(lumel::png::decode_rgba(b).unwrap());
            }
        }),
    );
    report(
        "import all with mips, one after another",
        median_ms(|| {
            for (kind, b) in &files {
                drop(import_as(*kind, b).unwrap());
            }
        }),
    );
    let rgba = lumel::png::decode_rgba(&files[0].1).unwrap();
    let (w, h) = (rgba.width as u32, rgba.height as u32);
    for kind in [Kind::Color, Kind::Data, Kind::Normal] {
        let what = format!("mips of one {w}x{h} as {kind:?}");
        report(&what, median_ms(|| drop(lumel::texture::import::from_rgba_as(kind, w, h, rgba.pixels.clone()))));
    }
    let obj = std::fs::read_to_string("scenes/showcase/urn.obj").unwrap();
    report("urn.obj", median_ms(|| drop(lumel::mesh::Mesh::from_obj(&obj).unwrap())));
    report(
        "scene read with images (as the game loads it)",
        median_ms(|| {
            drop(lumel::scene_file::read_with_images("scenes/showcase.scene").unwrap());
        }),
    );
}
