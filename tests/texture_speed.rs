//! (ignored) How long importing a 1024x1024 PNG takes: decoding alone and
//! the whole import with its mip chain, median of 9 runs each.
//! `cargo test --release --test texture_speed -- --ignored --nocapture`

use lumel::png;
use lumel::texture::import::import;
use std::time::Instant;

fn median_ms(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..9)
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
fn import_time_for_a_1024_square_png() {
    let side = 1024u32;
    // Gradients with noise, so the file is not trivially small.
    let texels: Vec<[u8; 4]> = (0..side * side)
        .map(|i| {
            let (x, y) = (i % side, i / side);
            let noise = (i.wrapping_mul(2_654_435_761) >> 27) as u8;
            [(x / 4) as u8 ^ noise, (y / 4) as u8, noise.wrapping_mul(7), 255 - noise]
        })
        .collect();
    let bytes = png::encode_rgba(side, side, &texels);
    let decode = median_ms(|| drop(png::decode_rgba(&bytes).unwrap()));
    let whole = median_ms(|| drop(import(&bytes).unwrap()));
    println!(
        "{side}x{side} PNG ({} KB): decode {decode:.1} ms, import with mips {whole:.1} ms (median of 9)",
        bytes.len() / 1024
    );
}
