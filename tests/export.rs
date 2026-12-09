//! `lumel export` end to end: example games exported and their pinned runs
//! played by the exported .exe (`--test`, no window) from a folder with
//! nothing else in it, giving the same JSON line as `lumel play` from the
//! folder; damaged games (cut short, a changed byte) refused with a clear
//! error and no panic; games with missing files, files outside their folder
//! or a scene name worked out at run time refused with every problem listed;
//! one file named several ways packed once; the icon and version read back
//! through Windows' own functions; nothing but `--version` and `--test` taken.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn lumel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("lumel runs")
}

/// A folder in the temp folder, removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumel_export_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Exports `scene` to `out`, which must work.
fn export(scene: &str, out: &str, more: &[&str]) -> String {
    let result = lumel(&[&["export", scene, out], more].concat());
    assert!(result.status.success(), "export {scene}: {}", text(&result.stderr));
    text(&result.stdout)
}

/// A play line without its `script` key (the path differs).
fn without_script(line: &str) -> String {
    let start = line.find(r#""script":""#).expect("a script key");
    let end = start + line[start..].find(r#"","#).expect("its end") + 2;
    format!("{}{}", &line[..start], &line[end..])
}

/// Runs `exe --test RUN` from an empty folder, the run file copied beside nothing else.
fn play_exported(exe: &str, run: &str, dir: &TempDir) -> Output {
    let runs = dir.0.join("runs");
    std::fs::create_dir_all(&runs).unwrap();
    let copy = runs.join(Path::new(run).file_name().unwrap());
    std::fs::copy(run, &copy).unwrap();
    let empty = dir.0.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    Command::new(exe).arg("--test").arg(&copy).current_dir(&empty).output().expect("the game runs")
}

#[test]
fn exported_games_play_their_runs_as_the_folder_does() {
    let dir = TempDir::new("runs");
    for game in ["playground", "hub", "models", "sound", "menu", "ui-blocks", "pieces"] {
        let (scene, run) = (format!("scenes/{game}.scene"), format!("scenes/{game}-run.txt"));
        let exe = dir.path(&format!("{game}.exe"));
        let line = export(&scene, &exe, &[]);
        assert!(
            line.contains(r#""command":"export""#) && line.contains(&format!(r#""start":"{game}.scene""#)),
            "{line}"
        );
        let folder = lumel(&["play", &run]);
        let packed = play_exported(&exe, &run, &dir);
        assert!(folder.status.success(), "{run} from the folder: {}", text(&folder.stderr));
        assert!(packed.status.success(), "{run} in {game}.exe: {}", text(&packed.stderr));
        let (folder, packed) = (text(&folder.stdout), text(&packed.stdout));
        assert_eq!(without_script(&packed), without_script(&folder), "{game}");
        assert!(packed.contains(r#""expects_failed":0"#), "{packed}");
    }
}

#[test]
fn a_damaged_game_says_so_and_never_panics() {
    let dir = TempDir::new("damaged");
    let exe = dir.path("hub.exe");
    export("scenes/hub.scene", &exe, &[]);
    let whole = std::fs::read(&exe).unwrap();
    let script = std::fs::read("scenes/scripts/hub.script").unwrap();
    let at = whole.windows(script.len()).position(|w| w == script).expect("the script is packed as it is");
    let flipped = |i: usize| {
        let mut b = whole.clone();
        b[i] ^= 0x20;
        b
    };
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("cut by one byte", whole[..whole.len() - 1].to_vec(), "damaged or cut short"),
        ("cut in its index", whole[..whole.len() - 100].to_vec(), "damaged or cut short"),
        ("cut to the program", whole[..whole.len() - 20_000].to_vec(), "damaged or cut short"),
        ("a changed index byte", flipped(whole.len() - 60), "damaged"),
        ("a changed script byte", flipped(at + script.len() / 2), "hub.script in the game's data is damaged"),
    ];
    // Each damaged copy gets its own file: Windows (and virus scanners) can keep an exe that just ran
    // locked for a moment, so writing the next copy over it fails with "used by another process".
    for (n, (what, bytes, says)) in cases.into_iter().enumerate() {
        let path = dir.path(&format!("broken-{n}.exe"));
        std::fs::write(&path, bytes).unwrap();
        let out = play_exported(&path, "scenes/hub-run.txt", &dir);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{what}: {err}");
        assert!(err.contains(says) && !err.contains("panicked"), "{what}: {err}");
    }
}

#[test]
fn a_game_with_missing_outside_or_unfollowable_files_is_refused_with_all_of_them() {
    let dir = TempDir::new("refused");
    dir.write("outside.script", "-- outside\n");
    dir.write(
        "game/start.scene",
        "lumel scene 1\nscript ../outside.script\nui menu.ui\nobject a\n  shape box\n  texture missing.png\n",
    );
    dir.write("game/menu.ui", "lumel ui 1\nfont body fonts/gone.ttf\n");
    let out = lumel(&["export", &dir.path("game/start.scene"), &dir.path("game.exe")]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    for says in [
        "3 problems",
        "outside the game folder: start.scene line 2 names ../outside.script",
        "missing: start.scene line 6 names missing.png",
        "missing: menu.ui line 2 names fonts/gone.ttf",
    ] {
        assert!(err.contains(says), "wanted '{says}' in: {err}");
    }
    assert!(!Path::new(&dir.path("game.exe")).exists() && !Path::new(&dir.path("game.exe.part")).exists());

    dir.write("game/start.scene", "lumel scene 1\nscript go.script\n");
    dir.write("game/go.script", "function on_start()\n  load_scene(\"room\" .. 2)\nend\n");
    let err = text(&lumel(&["export", &dir.path("game/start.scene"), &dir.path("game.exe")]).stderr);
    assert!(err.contains("go.script line 2 loads a scene by a name worked out while the game runs"), "{err}");

    dir.write("game/start.scene", "lumel scene 1\nobject a\n  shape cone\n");
    let err = text(&lumel(&["export", &dir.path("game/start.scene"), &dir.path("game.exe")]).stderr);
    assert!(err.contains("errors: start.scene line 3"), "{err}");
}

#[test]
fn one_file_named_several_ways_is_packed_once_and_scenes_are_followed() {
    let dir = TempDir::new("names");
    std::fs::create_dir_all(dir.0.join("game/sub")).unwrap();
    std::fs::copy("scenes/bricks.png", dir.0.join("game/Bricks.png")).unwrap();
    let object = |name: &str, texture: &str| format!("object {name}\n  shape box\n  texture {texture}\n");
    let start = [
        "lumel scene 1\nscript go.script\n".to_string(),
        object("a", "Bricks.png"),
        object("b", "./bricks.png"),
        object("c", "sub/../BRICKS.PNG"),
    ];
    dir.write("game/start.scene", &start.concat());
    dir.write("game/go.script", "function on_start()\n  load_scene(\"sub/next\")\nend\n");
    dir.write("game/sub/next.scene", &format!("lumel scene 1\n{}", object("d", "../bricks.png")));
    let line = export(&dir.path("game/start.scene"), &dir.path("game.exe"), &[]);
    assert!(line.contains(r#""files":4"#), "{line}");
    assert!(line.contains(r#""paths":["Bricks.png","go.script","start.scene","sub/next.scene"]"#), "{line}");
}

#[test]
fn pieces_are_packed_with_what_they_use_and_spawn() {
    let dir = TempDir::new("pieces");
    dir.write("game/start.scene", "lumel scene 1\nobject d\n  use parts/door.piece\n");
    // The door spawns a coin beside it, and its script (run for the scene) spawns a key.
    dir.write(
        "game/parts/door.piece",
        "lumel piece 1\nobject sill\n  shape box\n  script door.script\n  on event drop spawn coin.piece\n",
    );
    dir.write("game/parts/coin.piece", "lumel piece 1\nobject c\n  shape ball\n");
    dir.write("game/parts/door.script", "function on_start()\n  spawn(\"keys/key.piece\", vec(0, 0, 0))\nend\n");
    dir.write("game/keys/key.piece", "lumel piece 1\nobject k\n  shape box\n");
    let line = export(&dir.path("game/start.scene"), &dir.path("game.exe"), &[]);
    let paths = r#""paths":["keys/key.piece","parts/coin.piece","parts/door.piece","parts/door.script","start.scene"]"#;
    assert!(line.contains(paths), "{line}");
}

#[test]
fn a_game_takes_only_its_own_arguments() {
    let dir = TempDir::new("args");
    let exe = dir.path("hub.exe");
    export("scenes/hub.scene", &exe, &["--version", "0.4.2", "--name", "Rooms"]);
    let run = |args: &[&str]| Command::new(&exe).args(args).current_dir(&dir.0).output().unwrap();
    let version = run(&["--version"]);
    assert_eq!((version.status.code(), text(&version.stdout).trim()), (Some(0), "Rooms 0.4.2"));
    for args in [
        &["shot", "x.png"][..],
        &["play", "scenes/hub-run.txt"],
        &["export", "a.scene", "b.exe"],
        &["help"],
        &["--scene", "hub.scene"],
        &["--test"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", text(&out.stderr));
        assert!(text(&out.stderr).contains("takes no arguments but --version"), "{args:?}");
    }
    assert!(!dir.0.join("x.png").exists(), "no picture was made");
    for (args, says) in [
        (&["export", "scenes/hub.scene", "a.zip"][..], "SCENE.scene OUT.exe"),
        (&["export", "scenes/hub.scene", "a.exe", "--version", "1.x"], "1 to 4 numbers"),
        (&["export", "scenes/hub.scene", "a.exe", "--size", "8x8"], "only --name, --icon and --version"),
        (&["shot", "a.png", "--name", "x"], "only work with export"),
    ] {
        let out = lumel(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(text(&out.stderr).contains(says), "{args:?}: {}", text(&out.stderr));
    }
}

#[test]
fn scenes_are_found_where_the_engine_looks_for_them() {
    let dir = TempDir::new("found");
    // run("load-scene ...") loads a scene as load_scene does.
    dir.write("game/start.scene", "lumel scene 1\nscript go.script\nui ui/menu.ui\nbind x scene next.scene\n");
    dir.write("game/go.script", "function on_start()\n  run(\"load-scene room\")\nend\n");
    dir.write("game/room.scene", "lumel scene 1\n");
    // A bind's scene action is relative to the UI file's folder, as a button's is.
    dir.write("game/ui/menu.ui", "lumel ui 1\nscreen pause\n");
    dir.write("game/ui/next.scene", "lumel scene 1\n");
    let line = export(&dir.path("game/start.scene"), &dir.path("game.exe"), &[]);
    let wanted = r#""paths":["go.script","room.scene","start.scene","ui/menu.ui","ui/next.scene"]"#;
    assert!(line.contains(wanted), "{line}");

    // A command worked out while the game runs might load any scene.
    dir.write("game/go.script", "function on_start()\n  run(next_command)\nend\n");
    let err = text(&lumel(&["export", &dir.path("game/start.scene"), &dir.path("game.exe")]).stderr);
    assert!(err.contains("go.script line 2 runs a command worked out while the game runs"), "{err}");
    dir.write("game/go.script", "function on_start()\n  run(\"set camera fov \" .. 40)\nend\n");
    export(&dir.path("game/start.scene"), &dir.path("game.exe"), &[]);

    // The engine looks a file up by the name the scene writes, so that name must be what is packed.
    let absolute = dir.0.join("game/go.script").canonicalize().unwrap();
    dir.write("game/start.scene", &format!("lumel scene 1\nscript {}\n", absolute.display()));
    let err = text(&lumel(&["export", &dir.path("game/start.scene"), &dir.path("game.exe")]).stderr);
    assert!(err.contains("absolute: start.scene line 2 names"), "{err}");
}

#[test]
fn a_failed_export_leaves_nothing_behind() {
    let dir = TempDir::new("failed");
    std::fs::create_dir_all(dir.0.join("taken.exe")).unwrap();
    let out = lumel(&["export", "scenes/hub.scene", &dir.path("taken.exe")]);
    assert_eq!(out.status.code(), Some(1), "a folder is in the way");
    assert!(!dir.0.join("taken.exe.part").exists(), "the half-made file is removed");
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
        fn FindResourceW(module: *mut c_void, name: *const u16, kind: *const u16) -> *mut c_void;
        fn LoadResource(module: *mut c_void, info: *mut c_void) -> *mut c_void;
        fn LockResource(data: *mut c_void) -> *const u8;
        fn SizeofResource(module: *mut c_void, info: *mut c_void) -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn LookupIconIdFromDirectoryEx(dir: *const u8, icon: i32, w: i32, h: i32, flags: u32) -> i32;
        fn CreateIconFromResourceEx(
            bits: *const u8,
            size: u32,
            icon: i32,
            ver: u32,
            w: i32,
            h: i32,
            flags: u32,
        ) -> *mut c_void;
        fn DestroyIcon(icon: *mut c_void) -> i32;
    }
    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(name: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(name: *const u16, handle: u32, len: u32, data: *mut u8) -> i32;
        fn VerQueryValueW(block: *const u8, sub: *const u16, out: *mut *const u16, len: *mut u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// The bytes of resource `id` of type `kind` in `module`.
    unsafe fn resource(module: *mut c_void, id: usize, kind: usize) -> &'static [u8] {
        let info = FindResourceW(module, id as *const u16, kind as *const u16);
        assert!(!info.is_null(), "resource {id} of type {kind} is there");
        std::slice::from_raw_parts(LockResource(LoadResource(module, info)), SizeofResource(module, info) as usize)
    }

    #[test]
    fn a_file_reached_through_a_junction_is_packed_by_the_name_the_scene_writes() {
        let dir = TempDir::new("junction");
        std::fs::create_dir_all(dir.0.join("game/real")).unwrap();
        std::fs::copy("scenes/bricks.png", dir.0.join("game/real/a.png")).unwrap();
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dir.0.join("game").join("link"))
            .arg(dir.0.join("game").join("real"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", text(&made.stderr));
        dir.write("game/start.scene", "lumel scene 1\nobject a\n  shape box\n  texture link/a.png\n");
        let line = export(&dir.path("game/start.scene"), &dir.path("game.exe"), &[]);
        assert!(line.contains(r#""paths":["link/a.png","start.scene"]"#), "{line}");
    }

    #[test]
    fn windows_reads_the_icon_and_version_of_a_game() {
        let dir = TempDir::new("icon");
        let side = 300u32;
        let pixels: Vec<[u8; 4]> = (0..side * side)
            .map(|i| [(i % side) as u8, (i / side) as u8, 128, if i % 7 == 0 { 0 } else { 255 }])
            .collect();
        std::fs::write(dir.0.join("icon.png"), lumel::png::encode_rgba(side, side, &pixels)).unwrap();
        let exe = dir.path("game.exe");
        export(
            "scenes/hub.scene",
            &exe,
            &["--icon", &dir.path("icon.png"), "--version", "2.5.1", "--name", "Test Game"],
        );
        let bytes = std::fs::read(&exe).unwrap();
        assert_eq!(
            lumel::assets::pe::layout(&bytes).unwrap().subsystem,
            lumel::assets::pe::SUBSYSTEM_GUI,
            "no console"
        );
        let name = wide(&exe);
        // SAFETY: the file is loaded as data only (no code runs), every pointer Windows gives is read within the size it gives.
        unsafe {
            let module = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x2 | 0x20);
            assert!(!module.is_null(), "Windows loads the game's resources");
            let group = resource(module, 1, 14);
            for size in [16, 32, 48, 256] {
                let id = LookupIconIdFromDirectoryEx(group.as_ptr(), 1, size, size, 0);
                assert!(id > 0, "an icon for {size} pixels");
                let image = resource(module, id as usize, 3);
                let icon = CreateIconFromResourceEx(image.as_ptr(), image.len() as u32, 1, 0x0003_0000, size, size, 0);
                assert!(!icon.is_null(), "Windows makes the {size}-pixel icon");
                DestroyIcon(icon);
            }
            FreeLibrary(module);
            let size = GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut());
            let mut info = vec![0u8; size as usize];
            assert!(GetFileVersionInfoW(name.as_ptr(), 0, size, info.as_mut_ptr()) != 0);
            for (key, wanted) in
                [("ProductName", "Test Game"), ("FileVersion", "2.5.1"), ("OriginalFilename", "game.exe")]
            {
                let (mut out, mut len) = (std::ptr::null(), 0u32);
                let sub = wide(&format!("\\StringFileInfo\\040904B0\\{key}"));
                assert!(VerQueryValueW(info.as_ptr(), sub.as_ptr(), &mut out, &mut len) != 0, "{key}");
                let value = String::from_utf16_lossy(std::slice::from_raw_parts(out, len as usize));
                assert_eq!(value.trim_end_matches('\0'), wanted);
            }
        }
    }
}
