//! `lumel export SCENE.scene OUT.exe`: one .exe that plays the game, for
//! any Windows 10 or 11 PC, with nothing else to install or copy. It is
//! this lumel.exe with the game's icon and version resources, switched to
//! the GUI subsystem, and the game's files packed after it. Started, it
//! finds its pack and runs the start scene in a window, with no dev tools
//! (`game.rs`). `lumel help export` is the reference.
//!
//! Files: `collect.rs` (which files a game uses, and every problem),
//! `resources.rs` (the .exe's resource section), `icon.rs` (the icon from a
//! PNG), `version.rs` (the version resource), `game.rs` (running as a game).
//! The pack format itself is `lumel::assets::pack`.
//!
//! # Design: why a pack appended to the .exe
//!
//! Three ways to put a game in one file were judged on their merits:
//! - **Appended pack, found by a footer (chosen).** Windows loads only a
//!   program's sections, so bytes after the last one change nothing about
//!   how it runs: the engine runs as built and tested. Finding the pack is
//!   one 44-byte read at the file's end. Files are read on demand with
//!   positional reads, so a big model or song costs its own bytes when
//!   first used, never a load or a mapping of the whole pack, and start
//!   time does not grow with the game. Signing still works: `signtool`
//!   hashes the appended bytes and puts its certificate after them, and the
//!   reader then looks just before the certificate (`assets::find`).
//! - **A resource per file (`RT_RCDATA`).** Resources are part of the image:
//!   the whole pack is mapped into the process at start, the image is capped
//!   by 32-bit addresses, and every lookup goes through the loader's
//!   resource search. It buys nothing the footer doesn't, and costs those.
//! - **A pack file next to the .exe.** Two files that must travel together:
//!   a player who copies only the .exe has a broken game. One file is the point.
//!
//! **No compression.** Measured on the example games playground and hub
//! (29 and 28 KB of files), deflate at its best level would save 21 KB of a
//! 5.1 MB .exe: 0.4%. Images and sounds are mostly PNG, JPEG and QOA,
//! already compressed, and every download channel (zip, Steam, installers)
//! compresses anyway. Stored files are read with no decoding and no second
//! copy in memory. The footer has a format version, so a compressed form can
//! come later without breaking games already made.
//!
//! **Integrity: CRC-32** on the footer, the index and each file, checked at
//! every read. It catches a cut-short download, a bad disk or an accidental
//! edit with a clear error instead of a broken game. It is not proof
//! against a deliberate change: whoever can change the pack can change the
//! program, which only a code signature (over the whole file) detects. A
//! slice-by-8 CRC-32 reads several GB/s, so checking costs next to nothing.
//!
//! **Paths** in the pack are relative to the game's folder (the start
//! scene's), `/`-separated, found ignoring case as Windows does; a path that
//! climbs out of the folder finds nothing. The game's files are found by
//! following references (`collect.rs`), not by taking the whole folder, so
//! a folder of many examples ships only what one game uses.

mod collect;
pub mod game;
mod icon;
mod resources;
pub mod version;

use crate::json::JsonLine;
use lumel::assets::{self, pack, pe};
use std::io::Write;
use std::path::Path;

/// What `lumel export` was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub scene: String,
    pub out: String,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub version: Option<String>,
}

/// `lumel help export`.
pub const HELP: &str = "\
lumel export SCENE.scene OUT.exe [--name NAME] [--icon FILE.png] [--version X.Y.Z]

Makes OUT.exe: this engine with the game inside, one file that runs on any Windows 10
or 11 PC with nothing else installed. Prints one JSON line.

what goes in    every file the game uses, found from SCENE.scene: images, models with
                their .bin and image files, sounds, scripts, UI files with their fonts,
                images and icons, and every scene reached by load-scene, a UI scene
                action or load_scene(\"NAME\") in a script, each followed the same way
the folder     SCENE.scene's folder: every file must be inside it (by its real path)
refused         a missing file, a file outside the folder, two names that differ only
                in case, a scene or UI file with errors, load_scene with a name worked
                out while the game runs; all are listed, nothing is written
--name NAME     the window's title and the file's description (default: the scene's
                game line, else OUT's file name)
--icon FILE.png a square PNG, at least 16x16 (256x256 or more is best): the file's
                and the window's icon at 16, 20, 24, 32, 40, 48, 64 and 256 pixels
--version X.Y.Z 1 to 4 numbers from 0 to 65535: the file's version (Details tab)

the game        OUT.exe opens its start scene in a window titled NAME. Saves go to
                Saved Games\\Lumel\\GAME (GAME as when run from the folder). No dev
                tools: no debug keys (F T V B P G, F2, R), no live reload, no headless
                commands; the scene's own bind lines work as always.
                OUT.exe --version    prints NAME and the version
                OUT.exe --test RUN   plays a play script (lumel help play) against
                                     the packed game, no window; prints play's JSON
                                     line, exit 1 if an expect fails
damaged         a cut-short or changed OUT.exe says so (exit 1), never runs half a game
signing         unsigned programs from the internet get a SmartScreen warning; sign
                OUT.exe after exporting (signtool sign ...): the pack stays readable";

/// Makes the game's .exe and prints one JSON line.
pub fn export(o: &Options) -> Result<(), String> {
    let started = std::time::Instant::now();
    let found = collect::collect(Path::new(&o.scene))?;
    let line = found.scene.game_lines.game.as_ref().map(|g| g.value.as_str());
    let game = lumel::save::folder::game_name(line, Path::new(&o.scene));
    let out = Path::new(&o.out);
    let file_name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = o.name.clone().or(line.map(str::to_string)).unwrap_or(stem);
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(format!("--name needs a name to show, got '{}'", name.escape_debug()));
    }

    let me = std::env::current_exe().map_err(|e| format!("can't find lumel.exe: {e}"))?;
    if std::fs::canonicalize(out).ok() == std::fs::canonicalize(&me).ok() {
        return Err("the game can't overwrite the lumel.exe that is running".into());
    }
    let engine = std::fs::read(&me).map_err(|e| format!("can't read {}: {e}", me.display()))?;
    let layout = pe::layout(&engine).map_err(|e| format!("{}: {e}", me.display()))?;
    let mut res = resources::read(&engine, &layout).map_err(|e| format!("{}: {e}", me.display()))?;
    res.retain(|r| r.kind != resources::Id::Num(resources::RT_VERSION));
    if let Some(icon) = &o.icon {
        let bytes = std::fs::read(icon).map_err(|e| format!("can't read --icon {icon}: {e}"))?;
        let icons = [resources::RT_ICON, resources::RT_GROUP_ICON].map(resources::Id::Num);
        res.retain(|r| !icons.contains(&r.kind));
        res.extend(icon::resources(&bytes, icon)?);
    }
    res.push(version::resource(&name, o.version.as_deref(), &file_name)?);
    let program = resources::with_resources(&engine, &res)?;

    // Written beside, checked, then moved over OUT: a failed export leaves no half game.
    let part = out.with_file_name(format!("{file_name}.part"));
    let meta = pack::Meta {
        name: name.clone(),
        game: game.clone(),
        version: o.version.clone().unwrap_or_default(),
        start: found.start.clone(),
    };
    let written = write(&part, &program, &meta, &found.files).and_then(|pack_len| {
        let back = assets::find(&part)?.ok_or("the written game has no pack")?;
        for entry in back.entries() {
            back.read(entry).map_err(|e| format!("the written game reads back wrong: {e}"))?;
        }
        Ok(pack_len)
    });
    let pack_len = match written {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    if let Err(e) = std::fs::rename(&part, out) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("can't write {} (is it running, or a folder?): {e}", out.display()));
    }
    let paths: Vec<&str> = found.files.iter().map(|(p, _)| p.as_str()).collect();
    let line = JsonLine::start()
        .str("command", "export")
        .str("scene", &o.scene)
        .str("out", &o.out)
        .str("name", &name)
        .str("game", &game)
        .opt_str("version", o.version.as_deref())
        .str("start", &found.start)
        .bool("icon", o.icon.is_some())
        .int("files", paths.len())
        .int("program_bytes", program.len())
        .int("pack_bytes", pack_len as usize)
        .int("bytes", program.len() + pack_len as usize)
        .num("ms", started.elapsed().as_secs_f64() * 1000.0)
        .strs("paths", &paths);
    println!("{}", line.finish());
    Ok(())
}

fn write(
    part: &Path,
    program: &[u8],
    meta: &pack::Meta,
    files: &[(String, std::path::PathBuf)],
) -> Result<u64, String> {
    let cant = |e: std::io::Error| format!("can't write {}: {e}", part.display());
    let mut file = std::io::BufWriter::new(std::fs::File::create(part).map_err(cant)?);
    file.write_all(program).map_err(cant)?;
    let pack_len = pack::write(&mut file, program.len() as u64, meta, files)?;
    file.into_inner().map_err(|e| cant(e.into_error()))?.sync_all().map_err(cant)?;
    Ok(pack_len)
}
