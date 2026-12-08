//! (ignored) How long loading a font and baking its atlas take: parse the
//! font file, then bake printable ASCII (95 characters) at 18, 32 and 64 px,
//! median and spread of 9 runs each. The font is `scenes/fonts/strokes.ttf`,
//! or the file in `LUMEL_SPEED_FONT`.
//! `cargo test --release --test text_speed -- --ignored --nocapture`

use lumel::font::Font;
use lumel::text::Glyphs;
use std::time::Instant;

fn median_and_spread(mut ms: Vec<f64>) -> (f64, f64, f64) {
    ms.sort_by(f64::total_cmp);
    (ms[ms.len() / 2], ms[0], ms[ms.len() - 1])
}

#[test]
#[ignore]
fn font_parse_and_atlas_bake_times() {
    let path = std::env::var("LUMEL_SPEED_FONT").unwrap_or("scenes/fonts/strokes.ttf".into());
    let bytes = std::fs::read(&path).unwrap();
    let runs = |f: &mut dyn FnMut()| {
        (0..9)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect::<Vec<_>>()
    };
    let parse = median_and_spread(runs(&mut || {
        Font::parse(&bytes).unwrap();
    }));
    let font = Font::parse(&bytes).unwrap();
    println!("{path}: {} bytes, {} glyphs", bytes.len(), font.glyph_count());
    println!("parse: median {:.3} ms (min {:.3}, max {:.3})", parse.0, parse.1, parse.2);
    for px in [18.0, 32.0, 64.0] {
        let mut size = (0, 0);
        let bake = median_and_spread(runs(&mut || {
            let mut glyphs = Glyphs::default();
            let a = glyphs.atlas(&font, px);
            for c in ' '..='~' {
                let g = font.glyph(c).map_or(lumel::text::MISSING, |g| g as u32);
                glyphs.atlases[a].entry(g);
            }
            size = (glyphs.atlases[a].width, glyphs.atlases[a].height);
        }));
        println!(
            "bake 95 ASCII at {px} px: median {:.3} ms (min {:.3}, max {:.3}), atlas {}x{}",
            bake.0, bake.1, bake.2, size.0, size.1
        );
    }
    // Laying out and drawing a paragraph on the CPU, glyphs already baked.
    let para = "The quick brown fox jumps over the lazy dog. ".repeat(10);
    let layout = || lumel::text::layout(&font, 24.0, &para, Some(1200.0), lumel::text::Align::Left);
    let lay = median_and_spread(runs(&mut || {
        layout();
    }));
    let block = layout();
    let mut glyphs = Glyphs::default();
    let mut pixels = vec![0u32; 1280 * 720];
    let item = [lumel::text::TextDraw::new(&block, 40, 40, 0xffffff)];
    lumel::text::draw(&mut pixels, 1280, 720, &mut glyphs, &item);
    let draw = median_and_spread(runs(&mut || lumel::text::draw(&mut pixels, 1280, 720, &mut glyphs, &item)));
    println!("layout {} chars at 24 px: median {:.3} ms (min {:.3}, max {:.3})", para.len(), lay.0, lay.1, lay.2);
    println!("draw them on the CPU (1280x720): median {:.3} ms (min {:.3}, max {:.3})", draw.0, draw.1, draw.2);
}
