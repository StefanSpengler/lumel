//! Text on both renderers: the graphics card draws exactly the CPU's pixels
//! (0 differing, no tolerance), over a made-up picture and over a rendered
//! frame, at several sizes, wrapped, aligned, see-through, overlapping, cut
//! by the picture's edge, and with a missing character. Uses the font the
//! `font_file` test writes (`scenes/fonts/strokes.ttf`).

use lumel::font::Font;
use lumel::text::{self, Align, Glyphs, Layout, TextDraw};

const FONT: &str = "scenes/fonts/strokes.ttf";
const W: usize = 480;
const H: usize = 270;

/// A picture with every kind of pixel under the text: smooth ramps and hard edges.
fn backdrop() -> Vec<u32> {
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let r = (x * 255 / W) as u32;
            let g = (y * 255 / H) as u32;
            let b = if (x / 37 + y / 23) % 2 == 0 { 30 } else { 220 };
            r << 16 | g << 8 | b
        })
        .collect()
}

fn blocks(font: &Font) -> Vec<(Layout, i32, i32, u32, u8)> {
    let para = "Greedy wrapping at spaces and after hyphens, centred, with kerning: AV To.";
    vec![
        (text::layout(font, 18.0, "Small text at 18 px: 0123456789", None, Align::Left), 6, 4, 0xffffff, 255),
        (text::layout(font, 32.0, "AVAWAY Typo \u{c4}\u{e9}", None, Align::Left), 10, 30, 0x101010, 255),
        (text::layout(font, 64.0, "Big 64", None, Align::Left), 250, 60, 0xff4020, 200),
        (text::layout(font, 20.0, para, Some(220.0), Align::Center), 20, 120, 0x2040ff, 255),
        (text::layout(font, 24.0, "Right\naligned", None, Align::Right), 300, 160, 0xffff00, 128),
        // On top of another block, and cut by the right and bottom edges.
        (text::layout(font, 40.0, "Over and off the edge", None, Align::Left), 200, 240, 0x00ff80, 255),
        (text::layout(font, 30.0, "Missing: \u{263A}\u{1F600}", None, Align::Left), -12, 200, 0xffffff, 255),
    ]
}

fn draws(blocks: &[(Layout, i32, i32, u32, u8)]) -> Vec<TextDraw<'_>> {
    blocks
        .iter()
        .map(|(l, x, y, color, alpha)| TextDraw { alpha: *alpha, ..TextDraw::new(l, *x, *y, *color) })
        .collect()
}

#[test]
fn the_cpu_draws_every_block() {
    let font = Font::load(FONT).unwrap();
    let blocks = blocks(&font);
    let mut pixels = backdrop();
    text::draw(&mut pixels, W, H, &mut Glyphs::default(), &draws(&blocks));
    let changed = pixels.iter().zip(backdrop()).filter(|(a, b)| **a != *b).count();
    assert!(changed > 8000, "{changed} pixels changed");
    // Drawing twice with the same glyphs is the same picture (nothing baked twice changes).
    let mut glyphs = Glyphs::default();
    let mut again = backdrop();
    text::draw(&mut again, W, H, &mut glyphs, &draws(&blocks));
    let versions: Vec<u64> = glyphs.atlases.iter().map(|a| a.version).collect();
    let mut third = backdrop();
    text::draw(&mut third, W, H, &mut glyphs, &draws(&blocks));
    assert_eq!(glyphs.atlases.iter().map(|a| a.version).collect::<Vec<_>>(), versions);
    assert!(pixels == again && again == third);
}

#[cfg(windows)]
mod gpu {
    use super::*;
    use lumel::compare::compare;
    use lumel::gpu::{GpuOptions, GpuRenderer};
    use lumel::render::RenderSettings;

    fn open(software: bool) -> GpuRenderer {
        let gpu =
            GpuRenderer::headless(W, H, RenderSettings::default(), GpuOptions { software, debug: false }).unwrap();
        if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
            assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
        }
        gpu
    }

    /// Text over a made-up picture: the card's pixels against the CPU's, no tolerance.
    fn over_a_picture(software: bool) {
        let font = Font::load(FONT).unwrap();
        let blocks = blocks(&font);
        let mut cpu = backdrop();
        text::draw(&mut cpu, W, H, &mut Glyphs::default(), &draws(&blocks));
        let mut gpu = open(software);
        let mut glyphs = Glyphs::default();
        // Twice on one renderer: the second time the atlases are already on the card.
        for round in 0..2 {
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_text(&mut glyphs, &draws(&blocks)).unwrap();
            let d = compare(&cpu, &gpu.pixels().unwrap(), W, 0);
            println!(
                "text over a picture (software {software}, round {round}): {} of {} pixels differ",
                d.different,
                W * H
            );
            assert_eq!(d.different, 0, "round {round}: max {} at {:?}", d.max, d.area);
        }
    }

    #[test]
    fn text_matches_the_cpu_exactly_on_the_graphics_card() {
        over_a_picture(false);
    }

    #[test]
    fn text_matches_the_cpu_exactly_on_warp() {
        over_a_picture(true);
    }

    /// Text over a rendered 3D frame: the card's frame with text against the
    /// CPU's rule applied to the card's frame without it.
    #[test]
    fn text_over_a_rendered_frame_matches_the_cpu_rule() {
        let font = Font::load(FONT).unwrap();
        let blocks = blocks(&font);
        let (scene, camera) = {
            let world = lumel::demo::World::Demo;
            (world.build(None), world.default_camera())
        };
        let mut gpu = open(false);
        gpu.render(&scene, &camera, 1.0).unwrap();
        let mut want = gpu.pixels().unwrap();
        // A new glyph cache on the same renderer: atlases are uploaded again by version, not reused by mistake.
        text::draw(&mut want, W, H, &mut Glyphs::default(), &draws(&blocks));
        gpu.render(&scene, &camera, 1.0).unwrap();
        gpu.draw_text(&mut Glyphs::default(), &draws(&blocks)).unwrap();
        let d = compare(&want, &gpu.pixels().unwrap(), W, 0);
        println!("text over a frame: {} of {} pixels differ", d.different, W * H);
        assert_eq!(d.different, 0, "max {} at {:?}", d.max, d.area);
        // No text: the frame is what it always was.
        gpu.render(&scene, &camera, 1.0).unwrap();
        gpu.draw_text(&mut Glyphs::default(), &[]).unwrap();
        let mut plain = open(false);
        plain.render(&scene, &camera, 1.0).unwrap();
        assert!(gpu.pixels().unwrap() == plain.pixels().unwrap());
    }

    #[test]
    fn the_debug_layer_reports_nothing_for_text() {
        // Frames with text, then without, then with again: every bind and unbind is clean.
        // (Without the Windows "Graphics Tools" feature there is nothing to report.)
        let font = Font::load(FONT).unwrap();
        let blocks = blocks(&font);
        let options = GpuOptions { software: false, debug: true };
        let mut gpu = GpuRenderer::headless(W, H, RenderSettings::default(), options).unwrap();
        let world = lumel::demo::World::Demo;
        let scene = world.build(None);
        let mut glyphs = Glyphs::default();
        for i in 0..6 {
            gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
            if i != 3 {
                gpu.draw_text(&mut glyphs, &draws(&blocks)).unwrap();
            }
        }
        gpu.pixels().unwrap();
        let messages = gpu.debug_messages();
        assert!(messages.is_empty(), "{messages:#?}");
    }

    #[test]
    fn two_glyph_caches_for_the_same_font_and_size_never_mix_up() {
        // Each cache bakes two different glyphs: same font, size and number of glyphs.
        let font = Font::load(FONT).unwrap();
        let mut gpu = open(false);
        for words in ["ab", "xy", "ab"] {
            let l = text::layout(&font, 30.0, words, None, Align::Left);
            let item = [TextDraw::new(&l, 5, 5, 0xffffff)];
            let mut cpu = backdrop();
            text::draw(&mut cpu, W, H, &mut Glyphs::default(), &item);
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_text(&mut Glyphs::default(), &item).unwrap();
            assert_eq!(compare(&cpu, &gpu.pixels().unwrap(), W, 0).different, 0, "{words}");
        }
    }

    #[test]
    fn the_card_lets_go_of_atlases_the_glyph_cache_dropped() {
        // 100 text sizes, each drawn once: the card holds no more atlases
        // than the cache keeps, and the last draw still matches the CPU.
        let font = Font::load(FONT).unwrap();
        let mut glyphs = Glyphs::default();
        let mut gpu = open(false);
        for i in 0..100 {
            let l = text::layout(&font, 14.0 + i as f32 * 0.25, "Score 42", None, Align::Left);
            let item = [TextDraw::new(&l, 5, 5, 0xffffff)];
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_text(&mut glyphs, &item).unwrap();
            assert!(gpu.text_atlases() <= glyphs.atlases.len(), "{i}: {} on the card", gpu.text_atlases());
            if i == 99 {
                let mut cpu = backdrop();
                text::draw(&mut cpu, W, H, &mut glyphs.clone(), &item);
                assert_eq!(compare(&cpu, &gpu.pixels().unwrap(), W, 0).different, 0);
            }
        }
        assert!(glyphs.atlases.len() <= text::MOST_ATLASES + 1, "{}", glyphs.atlases.len());
        // Counted frames (as every UI frame counts them) at one size: the
        // cache and the card soon keep that size's atlas alone.
        let l = text::layout(&font, 18.0, "Score 42", None, Align::Left);
        for _ in 0..=text::KEEP_FRAMES {
            glyphs.next_frame();
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_text(&mut glyphs, &[TextDraw::new(&l, 5, 5, 0xffffff)]).unwrap();
        }
        assert_eq!((glyphs.atlases.len(), gpu.text_atlases()), (1, 1));
        // UI frames with no text at all: the atlas goes from both all the same.
        for _ in 0..=text::KEEP_FRAMES {
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_ui(&lumel::ui::Frame::default(), &mut glyphs).unwrap();
        }
        assert_eq!((glyphs.atlases.len(), gpu.text_atlases()), (0, 0));
    }

    #[test]
    fn an_atlas_that_grew_is_uploaded_again() {
        let font = Font::load(FONT).unwrap();
        let mut glyphs = Glyphs::default();
        let mut gpu = open(false);
        for words in ["abc", "abc xyz WVU 789"] {
            let l = text::layout(&font, 28.0, words, None, Align::Left);
            let item = [TextDraw::new(&l, 5, 5, 0xffffff)];
            let mut cpu = backdrop();
            text::draw(&mut cpu, W, H, &mut glyphs.clone(), &item);
            gpu.show_pixels(&backdrop(), W, H).unwrap();
            gpu.draw_text(&mut glyphs, &item).unwrap();
            assert_eq!(compare(&cpu, &gpu.pixels().unwrap(), W, 0).different, 0, "{words}");
        }
    }
}
