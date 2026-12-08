//! (ignored) What a game made by `lumel export` costs: reading a 64 MiB file
//! from a pack (checked against its CRC-32) against reading it from the
//! disk, and the time from starting to the end of a scene's first step,
//! from the folder (`lumel play`) and from the exported .exe (`--test`),
//! median of 7 runs each.
//! `cargo test --release --test export_speed -- --ignored --nocapture`

use lumel::assets::pack::{self, Meta, Pack};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

/// Median of `runs` after two untimed ones (a new .exe's first starts are
/// slowed by the virus scanner looking at it).
fn median_ms(runs: usize, mut run: impl FnMut()) -> f64 {
    run();
    run();
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
#[ignore]
fn pack_reads_and_start_times() {
    let dir = std::env::temp_dir().join(format!("lumel_export_speed_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let big = dir.join("big.bin");
    let bytes: Vec<u8> = (0..64u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    std::fs::write(&big, &bytes).unwrap();
    let packed = dir.join("game.bin");
    let meta = Meta { name: "speed".into(), game: "speed".into(), version: String::new(), start: "big.bin".into() };
    let mut out = Vec::new();
    pack::write(&mut out, 0, &meta, &[("big.bin".into(), big.clone())]).unwrap();
    std::fs::write(&packed, &out).unwrap();
    let pack = Pack::open(std::fs::File::open(&packed).unwrap(), out.len() as u64).unwrap().unwrap();
    let entry = pack.find(Path::new("big.bin")).unwrap();
    let from_pack = median_ms(9, || assert_eq!(pack.read(entry).unwrap().len(), bytes.len()));
    let from_disk = median_ms(9, || assert_eq!(std::fs::read(&big).unwrap().len(), bytes.len()));
    let crc = median_ms(9, || {
        std::hint::black_box(pack::crc32(std::hint::black_box(&bytes)));
    });
    let mb = bytes.len() as f64 / (1 << 20) as f64;
    println!(
        "64 MiB file: pack {from_pack:.1} ms ({:.0} MB/s, CRC-32 alone {crc:.1} ms), disk {from_disk:.1} ms ({:.0} MB/s), median of 9",
        mb / from_pack * 1000.0,
        mb / from_disk * 1000.0
    );

    // Start to the end of the first step: export, then a one-step run each way.
    let exe = dir.join("playground.exe");
    let lumel = env!("CARGO_BIN_EXE_lumel");
    let made = Command::new(lumel).args(["export", "scenes/playground.scene"]).arg(&exe).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let run = Path::new("scenes").join("speed-run.txt");
    std::fs::write(&run, "scene playground.scene\nwait 1\n").unwrap();
    let folder = median_ms(7, || assert!(Command::new(lumel).arg("play").arg(&run).output().unwrap().status.success()));
    let shipped =
        median_ms(7, || assert!(Command::new(&exe).arg("--test").arg(&run).output().unwrap().status.success()));
    let shot = median_ms(7, || {
        let png = dir.join("first.png");
        let args = ["shot", png.to_str().unwrap(), "--scene", "scenes/playground.scene"];
        assert!(Command::new(lumel).args(args).output().unwrap().status.success())
    });
    let _ = std::fs::remove_file(&run);
    println!(
        "playground, start to first step: folder {folder:.0} ms, exported {shipped:.0} ms (median of 7); \
         folder start to first picture (shot, CPU) {shot:.0} ms"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
