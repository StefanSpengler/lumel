//! Saved pictures of what Direct3D 12 draws, for the checks that compared it
//! with Direct3D 11 until that was retired: the same input draws the same
//! pixels on one card and driver, so a change of a few pixels shows, as it
//! did against Direct3D 11. `tests/pictures/card/` holds the graphics card's,
//! each pixel within 3 levels (the limit Direct3D 11 was held to; bit for bit
//! where that check was), compared only on the card `adapter.txt` names;
//! `tests/pictures/warp/` holds WARP's, bit for bit. Counts are saved as text
//! beside them.
//!
//! A difference saves the new picture and one with the differences in red in
//! TEMP and says where. When a change is meant (or the card's driver or
//! Windows changed), look at them, then accept them by running the test that
//! failed with `UPDATE_PICTURES=1`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// A folder of saved pictures and how close a new one must be.
pub struct Saved {
    pub dir: &'static str,
    pub tolerance: u8,
}

pub const CARD: Saved = Saved { dir: "tests/pictures/card", tolerance: 3 };
/// The card's, bit for bit, where a check was that strict against Direct3D 11.
pub const CARD_EXACT: Saved = Saved { dir: "tests/pictures/card", tolerance: 0 };
pub const WARP: Saved = Saved { dir: "tests/pictures/warp", tolerance: 0 };

fn updating() -> bool {
    std::env::var_os("UPDATE_PICTURES").is_some()
}

impl Saved {
    /// Whether this folder's pictures were saved on `adapter` (always, while updating them).
    pub fn for_adapter(&self, adapter: &str) -> bool {
        let file = Path::new(self.dir).join("adapter.txt");
        if updating() {
            std::fs::create_dir_all(self.dir).unwrap();
            std::fs::write(&file, adapter).unwrap();
            return true;
        }
        let saved = std::fs::read_to_string(&file).unwrap_or_default();
        if saved.trim() != adapter {
            eprintln!("{}: saved on '{}', this is '{adapter}': not compared", self.dir, saved.trim());
        }
        saved.trim() == adapter
    }

    /// `pixels` (`width` wide) against the saved `name`.png: `Err` says how they differ and where
    /// the new picture went. While updating, saves them instead.
    pub fn check(&self, adapter: &str, name: &str, pixels: &[u32], width: usize) -> Result<(), String> {
        if !self.for_adapter(adapter) {
            return Ok(());
        }
        let (height, path) = (pixels.len() / width, Path::new(self.dir).join(format!("{name}.png")));
        let save = |p: &PathBuf, px: &[u32]| lumel::png::save(p.to_str().unwrap(), width, height, px).unwrap();
        if updating() {
            save(&path, pixels);
            return Ok(());
        }
        let old = lumel::png::load(path.to_str().unwrap()).map_err(|e| format!("{name}: no saved picture ({e})"))?;
        if (old.width, old.height) != (width, height) {
            return Err(format!("{name}: saved {}x{}, drawn {width}x{height}", old.width, old.height));
        }
        let d = lumel::compare::compare(&old.pixels, pixels, width, self.tolerance);
        if d.different == 0 {
            return Ok(());
        }
        let out = std::env::temp_dir().join("lumel_saved_pictures");
        std::fs::create_dir_all(&out).unwrap();
        let (new, red) = (out.join(format!("{name}.png")), out.join(format!("{name}-diff.png")));
        save(&new, pixels);
        save(&red, &lumel::compare::highlight(&old.pixels, pixels, self.tolerance));
        Err(format!(
            "{name}: {} pixels more than {} levels off what was saved (max {}, at {:?})\n  new: {}\n  red: {}",
            d.different,
            self.tolerance,
            d.max,
            d.area,
            new.display(),
            red.display()
        ))
    }

    /// `text` (counts) against the saved `name`.txt, the same way.
    pub fn check_text(&self, adapter: &str, name: &str, text: &str) -> Result<(), String> {
        if !self.for_adapter(adapter) {
            return Ok(());
        }
        let path = Path::new(self.dir).join(format!("{name}.txt"));
        if updating() {
            std::fs::write(&path, text).unwrap();
            return Ok(());
        }
        match std::fs::read_to_string(&path) {
            Ok(old) if old.replace('\r', "") == text => Ok(()),
            Ok(old) => Err(format!("{name}: saved\n{old}\ndrawn now\n{text}")),
            Err(e) => Err(format!("{name}: nothing saved ({e})")),
        }
    }
}

/// Fails with every difference and how to accept them, if any.
pub fn assert_none(failures: &[String], test: &str) {
    assert!(
        failures.is_empty(),
        "\n{}\n\nIf the change is meant (or the card's driver changed), look at the new pictures, then accept \
         them with:\n  UPDATE_PICTURES=1 cargo test --release --test {test}\n",
        failures.join("\n")
    );
}
