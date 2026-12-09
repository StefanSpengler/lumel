//! The UI's images in one atlas both renderers read: PNG files (read once
//! when the UI is built) and icons drawn at their final size (`svg.rs`),
//! each placed on a shelf, its pixels premultiplied (`0xAABBGGRR`). A new
//! picture grows the atlas and bumps its version, which makes the card
//! upload it again; a frame holds the atlas as it was when made. Also how an
//! image fills its element: `fit` and `slice` become a texel per pixel
//! column and per pixel row ([`maps`]), worked out here once, so both
//! renderers read the same texels.

use super::look::Fit;
use super::shape::Atlas;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The atlas's width in texels.
const WIDTH: u32 = 2048;

/// A version no other atlas has had.
fn next_version() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Rows the atlas may reach before the pictures drawn at a size (icons) are
/// let go and drawn again as frames ask (16 MB): each new size of a window
/// or an animated element is a new icon, so without this it grows forever.
pub const MOST_ROWS: u32 = 2048;

#[derive(Default)]
struct Inner {
    atlas: Atlas,
    /// The shelf being filled: its top, height, and the next free x.
    shelf: (u32, u32, u32),
    placed: HashMap<String, [u32; 4]>,
    /// The atlas as frames see it, made again after a change.
    shared: Option<Arc<Atlas>>,
    /// Keys placed by [`Images::place_drawn`]: let go when the atlas is too tall.
    drawn: Vec<String>,
    /// The shelf where the first drawn picture went (what stays when they go).
    kept_shelf: (u32, u32, u32),
    /// The atlas passed [`MOST_ROWS`]: the next frame's first drawn picture starts over.
    start_over: bool,
}

/// Every picture the UI draws, by key (a file's path, or an icon at a size).
#[derive(Default)]
pub struct Images {
    inner: Mutex<Inner>,
}

impl Clone for Images {
    /// A copy starts empty (pictures are placed again on demand).
    fn clone(&self) -> Images {
        Images::default()
    }
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.inner.lock().map(|i| i.placed.len()).unwrap_or(0);
        write!(f, "Images({n})")
    }
}

impl Images {
    /// Every key placed so far, sorted (files by their path).
    pub fn keys(&self) -> Vec<String> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut keys: Vec<String> = inner.placed.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Where the picture `key` is in the atlas (x, y, width, height),
    /// placing what `make` gives (width, height, straight RGBA) the first time.
    pub fn place(&self, key: &str, make: impl FnOnce() -> Option<(u32, u32, Vec<[u8; 4]>)>) -> Option<[u32; 4]> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = inner.placed.get(key) {
            return Some(*at);
        }
        let (w, h, rgba) = make()?;
        if w == 0 || h == 0 || w > WIDTH || rgba.len() != (w * h) as usize {
            return None;
        }
        let (mut top, mut tall, mut x) = inner.shelf;
        if x + w > WIDTH {
            (top, tall, x) = (top + tall, 0, 0);
        }
        let bottom = top + h;
        let atlas = &mut inner.atlas;
        if atlas.width == 0 {
            atlas.width = WIDTH;
        }
        if bottom > atlas.height {
            let height = bottom.next_power_of_two().max(64);
            atlas.pixels.resize((WIDTH * height) as usize, 0);
            atlas.height = height;
        }
        for (row, line) in rgba.chunks_exact(w as usize).enumerate() {
            let start = ((top + row as u32) * WIDTH + x) as usize;
            for (p, c) in atlas.pixels[start..start + w as usize].iter_mut().zip(line) {
                let a = c[3] as u32;
                let pre = |v: u8| (v as u32 * a + 127) / 255;
                *p = pre(c[0]) | pre(c[1]) << 8 | pre(c[2]) << 16 | a << 24;
            }
        }
        atlas.version = next_version();
        let at = [x, top, w, h];
        inner.shelf = (top, tall.max(h), x + w);
        inner.placed.insert(key.to_string(), at);
        inner.shared = None;
        Some(at)
    }

    /// [`Images::place`] for a picture a frame draws at its size (an icon, a
    /// live image), placed again whenever asked. Once the atlas passes
    /// [`MOST_ROWS`], the next frame starts these over (frames hold the atlas
    /// they were made with, so none sees a picture move under it); pictures
    /// placed with [`Images::place`] before the first of these stay.
    pub fn place_drawn(&self, key: &str, make: impl FnOnce() -> Option<(u32, u32, Vec<[u8; 4]>)>) -> Option<[u32; 4]> {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if std::mem::take(&mut inner.start_over) {
                let inner = &mut *inner;
                for key in inner.drawn.drain(..) {
                    inner.placed.remove(&key);
                }
                inner.shelf = inner.kept_shelf;
                let (top, tall, _) = inner.shelf;
                let height = if top + tall == 0 { 0 } else { (top + tall).next_power_of_two().max(64) };
                inner.atlas.height = height;
                inner.atlas.pixels.truncate((WIDTH * height) as usize);
                inner.atlas.pixels.shrink_to_fit();
                inner.atlas.version = next_version();
                inner.shared = None;
            }
            if inner.placed.contains_key(key) {
                return inner.placed.get(key).copied();
            }
            if inner.drawn.is_empty() {
                inner.kept_shelf = inner.shelf;
            }
        }
        let at = self.place(key, make);
        if at.is_some() {
            // New (it wasn't placed above); one that can't be made is not kept.
            self.inner.lock().unwrap_or_else(|e| e.into_inner()).drawn.push(key.to_string());
        }
        at
    }

    /// The atlas as it is now.
    pub fn atlas(&self) -> Arc<Atlas> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.atlas.height > MOST_ROWS {
            inner.start_over = true;
        }
        if inner.shared.is_none() {
            inner.shared = Some(Arc::new(inner.atlas.clone()));
        }
        inner.shared.clone().expect("made above")
    }
}

/// A PNG file as (width, height, straight RGBA).
pub fn read_png(path: &std::path::Path) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let bytes = crate::assets::read(path).ok()?;
    let rgba = crate::png::decode_rgba_within(&bytes, WIDTH as usize).ok()?;
    Some((rgba.width as u32, rgba.height as u32, rgba.pixels))
}

/// One axis of an image drawn from `d0` to `d1` (picture pixels): the texel
/// (in 1/256) for a pixel whose middle is at `c`, with `a` and `b` texels at
/// the ends kept at `da` and `db` pixels (9-slice), `n` texels in all.
fn axis(c: f64, (d0, d1): (f64, f64), (a, b): (f64, f64), (da, db): (f64, f64), n: f64) -> i32 {
    let u = if da > 0.0 && c < d0 + da {
        (c - d0) * a / da
    } else if db > 0.0 && c > d1 - db {
        n - (d1 - c) * b / db
    } else {
        let (m0, m1) = (d0 + da, d1 - db);
        a + (c - m0) * (n - a - b) / (m1 - m0).max(1e-6)
    };
    (u.clamp(0.0, n) * 256.0).round() as i32
}

/// Where an image of `size` texels lands in element `rect` (picture pixels)
/// at screen scale `f`, and the texel of each pixel column and row of `area`
/// (the part drawn): (area, columns, rows), or None if nothing shows.
pub fn maps(
    rect: [i32; 4],
    size: (u32, u32),
    fit: Fit,
    slice: [f32; 4],
    f: f32,
    clip: Option<[i32; 4]>,
) -> Option<([i32; 4], Vec<i32>, Vec<i32>)> {
    let (iw, ih) = (size.0 as f64, size.1 as f64);
    let r = rect.map(|v| v as f64);
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    let scale = match fit {
        Fit::Stretch => None,
        Fit::Contain => Some((w / iw).min(h / ih)),
        Fit::Cover => Some((w / iw).max(h / ih)),
        Fit::Center => Some(f as f64),
    };
    let d = match scale {
        None => r,
        Some(s) => {
            let (dw, dh) = (iw * s, ih * s);
            let (x, y) = (r[0] + (w - dw) / 2.0, r[1] + (h - dh) / 2.0);
            [x, y, x + dw, y + dh]
        }
    };
    let inside = [d[0].round() as i32, d[1].round() as i32, d[2].round() as i32, d[3].round() as i32];
    let mut area = super::emit::intersect(rect, inside)?;
    if let Some(c) = clip {
        area = super::emit::intersect(area, c)?;
    }
    let [t, rr, b, l] = slice.map(|v| (v as f64).max(0.0));
    let (t, b) = (t.min(ih), b.min(ih - t.min(ih)));
    let (l, rr) = (l.min(iw), rr.min(iw - l.min(iw)));
    let fit_ends = |a: f64, b: f64, room: f64| {
        let (da, db) = (a * f as f64, b * f as f64);
        let k = if da + db > room && da + db > 0.0 { room / (da + db) } else { 1.0 };
        (da * k, db * k)
    };
    let (dl, dr) = fit_ends(l, rr, d[2] - d[0]);
    let (dt, db) = fit_ends(t, b, d[3] - d[1]);
    let columns = (area[0]..area[2]).map(|x| axis(x as f64 + 0.5, (d[0], d[2]), (l, rr), (dl, dr), iw)).collect();
    let rows = (area[1]..area[3]).map(|y| axis(y as f64 + 0.5, (d[1], d[3]), (t, b), (dt, db), ih)).collect();
    Some((area, columns, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_at_ever_new_sizes_start_over_and_the_files_pictures_stay() {
        let images = Images::default();
        let file = images.place("file.png", || Some((4, 4, vec![[9, 9, 9, 255]; 16]))).unwrap();
        // A window dragged through 400 sizes: a 100-pixel icon at each.
        for size in 0..400u32 {
            let side = 100 + size % 7;
            let key = format!("icon@{size}");
            let at = images.place_drawn(&key, || Some((side, side, vec![[255; 4]; (side * side) as usize]))).unwrap();
            let atlas = images.atlas();
            assert!(atlas.height <= 2 * MOST_ROWS, "{} rows at size {size}", atlas.height);
            assert_eq!(atlas.pixels[(at[1] * WIDTH + at[0]) as usize], 0xffff_ffff, "drawn where it says");
        }
        assert_eq!(images.place("file.png", || None), Some(file), "the file's picture never moves");
        assert_eq!(images.atlas().pixels[0], 0xff09_0909, "nor is it drawn over");
        assert!(images.inner.lock().unwrap().drawn.len() < 400, "icons let go");
    }

    #[test]
    fn pictures_are_placed_once_and_premultiplied() {
        let images = Images::default();
        let made = std::cell::Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some((2, 1, vec![[255, 0, 0, 255], [255, 255, 255, 128]]))
        };
        let a = images.place("a", make).unwrap();
        let again = images.place("a", make).unwrap();
        assert_eq!((a, again, made.get()), ([0, 0, 2, 1], [0, 0, 2, 1], 1));
        let atlas = images.atlas();
        assert_eq!(atlas.pixels[0], 0xff00_00ff, "opaque red");
        assert_eq!(atlas.pixels[1], 0x8080_8080, "half white, premultiplied");
        let b = images.place("b", || Some((3, 3, vec![[0; 4]; 9]))).unwrap();
        assert_eq!(b, [2, 0, 3, 3], "next on the shelf");
        assert_ne!(images.atlas().version, atlas.version, "a change is a new version");
    }

    #[test]
    fn fits_place_the_image_and_slices_keep_their_edges() {
        // A 10x10 image in a 100x50 element.
        let (area, cols, rows) = maps([0, 0, 100, 50], (10, 10), Fit::Contain, [0.0; 4], 1.0, None).unwrap();
        assert_eq!(area, [25, 0, 75, 50], "the whole image, its shape kept, centred");
        assert_eq!((cols[0], rows[49]), (26, 2534), "0.1 and 9.9 texels in");
        let (area, ..) = maps([0, 0, 100, 50], (10, 10), Fit::Cover, [0.0; 4], 1.0, None).unwrap();
        assert_eq!(area, [0, 0, 100, 50], "covers it, cut");
        let (area, ..) = maps([0, 0, 100, 50], (10, 10), Fit::Center, [0.0; 4], 2.0, None).unwrap();
        assert_eq!(area, [40, 15, 60, 35], "its own size times the scale");
        // Slices of 2 texels at scale 1 stay 2 pixels wide however wide it stretches.
        let (_, cols, _) = maps([0, 0, 100, 10], (10, 10), Fit::Stretch, [2.0; 4], 1.0, None).unwrap();
        assert_eq!((cols[0], cols[1]), (128, 384), "the first two columns are the first two texels");
        assert_eq!((cols[98], cols[99]), (8 * 256 + 128, 9 * 256 + 128), "and the last two the last two");
        assert!(cols[50] > 4 * 256 && cols[50] < 6 * 256, "the middle stretches: {}", cols[50]);
    }
}
