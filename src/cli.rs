//! Command-line parsing for the app (`USAGE` is what `lumel help` prints;
//! `help_text` adds the file formats). No side effects, so it is unit-tested.
//!
//! # How to add a command-line option
//!
//! 1. A field and its default in `Cli`, a match arm in `parse`, a line in
//!    `USAGE`, and a test (all here). If it only works with one command,
//!    reject it for the others at the end of `parse`.
//! 2. Use it in `main.rs`. Headless output goes through `JsonLine`.
//!
//! A setting that switches on and off (like shadows) has its own recipe in
//! the `render` module's notes.
//!
//! # How to add a command
//!
//! A `Command` variant and its word in `parse`, a line under `usage:` in
//! `USAGE`, the work in `headless.rs` (or its own binary file if it is long),
//! the dispatch in `run` in `main.rs`, and a test in `tests/cli.rs` that pins
//! its JSON keys.

use lumel::demo::{World, STRESS_OBJECTS};
use lumel::math::Vec3;
use lumel::render::View;
use lumel::text::Align;

pub const USAGE: &str = "\
lumel - a 3D engine written from scratch: draws on the graphics card (Direct3D 11),
with an exact processor renderer as the reference

usage:
  lumel [options]                 open the window and fly around
  lumel edit [SCENE.scene]        open the studio (the editor) on a scene; none: the last one
                                   (headless: shot or bench with --edit; play runs studio run files)
  lumel shot FILE.png [options]   render one picture, print one JSON line
  lumel bench [options]           render frames, print one JSON line
  lumel soak [options]            run the world for --seconds (default 60), sampling memory and
                                   handles; exit code 1 if they keep growing, one JSON line
  lumel inspect [options]         what the camera sees of every object, as one JSON line
  lumel doctor [options]          warnings for things that will draw wrong, as one JSON line
  lumel gpu [--software]          what the graphics card supports through Direct3D 12 (binding
                                   tier, shader model, ray tracing), as one JSON line
  lumel play SCRIPT [options]     run an input script (its format: lumel help play),
                                   check the camera path for jumps and clipping, one JSON line
  lumel replay FILE [options]     replay a recording (or any input script) step by step, check
                                   each frame's state against its hashes and name the first that
                                   differs; jump to a frame and take a shot, its state or inspect
                                   there; one JSON line (more: lumel help replay)
  lumel checks [DIR|FILE]         replay every saved check (default: the checks folder) and name
                                   the first frame whose state or picture differs; one JSON line
  lumel listen SCENE.scene --out FILE.wav [--script SCRIPT]
                                  run the script (or 5 s standing still) and write its sound
                                   to a WAV file; one JSON line with its loudness and hash
  lumel diff A.png B.png [options]  how two pictures differ, as one JSON line
  lumel check SCENE.scene         every problem in a scene file (line, what, fix), one JSON
                                   line; exit code 1 if any is an error (also FILE.ui, FILE.script,
                                   FILE.piece)
  lumel format SCENE.scene        rewrite a scene file in the fixed order, one JSON line
                                   (also FILE.ui, FILE.piece)
  lumel move-piece OLD.piece NEW.piece
                                  move a piece file and rewrite every use line, spawn and
                                   path naming it under the current folder; one JSON line
  lumel export SCENE.scene OUT.exe  one .exe that plays the game on any Windows 10 or 11 PC,
                                   nothing else needed; one JSON line (lumel help export)
  lumel batch FILE                run each line of FILE (a headless command, words split at
                                   spaces but not inside \"quotes\"; # starts a comment) in this
                                   one process, so the graphics card's driver loads once;
                                   stops at the first error
  lumel help                      show this text
  lumel help scene|ui|play        every line a scene file, UI file or play script can have:
                                   its words, ranges and meaning
  lumel help script               the game-rules language: keywords, built-ins, events
  lumel help export               what export packs and refuses, and how the game runs
  lumel help replay               replay's and checks' options, --control's commands, what a check keeps

options:
  --size WxH          image size (default 1280x720)
  --camera X,Y,Z      camera position, not for bench (default: the demo's camera)
  --camera NAME       shot and inspect: look through the scene's camera NAME (default: its
                      live camera, if the scene has camera lines)
  --look X,Y,Z        point to look at, not for bench (default: the demo's centre)
  --frame OBJECT      point the camera at an object (index or name) from a side where
                      it is not hidden; --camera then only hints the side. Not for bench
  --time SECONDS      animation time (at the start, for the window and play) (default 1)
  --pixel X,Y         inspect only: also say what pixel X,Y shows
  --trace FILE        play only: one JSON line per frame: the camera, the step's events, what it set
  --times FILE        bench and play: write every frame's times, one line each
                      (frame step_ms draw_ms gpu_ms busy_ms load; - where unknown)
  --card-alone        with --times and --gpu: the card finishes each frame before the next
                      starts, so gpu_ms is the card's time on that frame alone
  --film FILE.png     play only: save 12 frames of the run as one picture, each a quarter of --size
  --saves DIR         where save files go (window default: LUMEL_SAVES, else Saved Games\\Lumel\\GAME;
                      play, listen and the rest: a throwaway folder, removed at the end)
  --out FILE.png      diff only: save a picture with the different pixels in red (listen:
                      the WAV file it writes)
  --script FILE       listen only: the input script to run
  --mute              window: no sound from the speakers (also LUMEL_MUTE=1); the game's
                      sound still runs the same
  --tolerance N       diff only: channel differences up to N (0-255) count as equal (default 3)
  --scene FILE.scene  the world: a scene file (see scenes/demo.scene), or a built-in world:
  --scene NAME        demo (default), stress (thousands of objects, for speed) or textured
                      (the stress world with images); play uses the scene or world a script
                      names (its `scene` or `world` line)
  --objects N         objects in the stress or textured world (default 10000)
  --ui FILE.ui        also run this UI file (menus, HUD; more than once for several); a
                      scene's own `ui` lines always run
  --show SCREEN       shot, inspect and bench: show this UI screen instead of the ones shown
                      at the start (more than once for several, bottom first)
  --edit SCENE.scene  shot and bench: draw the studio editing this scene (--frame OBJECT
                      selects and frames it); a run file starting `studio SCENE.scene` drives it
                      with play (--gpu draws its shots on the card)
  --frames N          frames, bench only (default 120; bench always flies the world's orbit);
                      play: stop after N steps (expects past them aren't checked)
  --threads N         worker threads, at most 1024 (default: all cores)
  --obj FILE          also show a model loaded from a .obj file
  --no-shadows        turn shadows off
  --no-aa             turn anti-aliasing off
  --view NAME         what the picture shows: lit (default), depth, normals, shadow, objects, cascades,
                      roughness, motion (since one step before; shot draws that step first),
                      ao, contact (ambient occlusion, contact shadows; on even if the scene's are off),
                      walkmap (the scene's walk map drawn over it; --route X,Y,Z,X,Y,Z adds a route)
  --boxes             draw every object's box with its index number on top
  --gpu               shot and bench: draw on the graphics card (the window always does);
                      play: also draw every frame on the card, to time whole frames (and --film)
  --cpu               window: draw on the processor instead of the graphics card
  --software          draw with WARP, Windows' software graphics driver (implies --gpu)
  --d3d12             window, shot, bench, soak, play and edit (the studio): draw on the graphics card
                      through Direct3D 12 instead of 11 (implies --gpu)
  --ray-shadows       window, shot, bench and soak: trace the sun's shadow with the card's ray tracing
                      whatever the scene says (`sun-shadow-rays`; implies --d3d12; `lumel gpu`
                      says if this PC can)
  --vulkan            window, shot, bench and soak: draw on the graphics card through Vulkan
                      (implies --gpu; no UI yet; with --ray-shadows, Vulkan traces them)
  --no-vsync          window: don't wait for the monitor; draw as fast as possible
  --seconds N         window: close after N seconds and print one JSON line with the
                      frame rate and processor use; soak: how long to run (default 60)
  --text TEXT         shot only: draw TEXT over the picture (\\n starts a new line);
                      needs --font (the engine has no built-in font)
  --font FILE.ttf     the TrueType font for --text
  --text-size PX      its em size in pixels (default 32)
  --text-at X,Y       its top-left corner in pixels (default 16,16)
  --text-width PX     wrap lines to this width (default: no wrapping)
  --text-align NAME   left (default), center or right
  --text-color RRGGBB its color in hex (default ffffff)
  --name NAME         export only: the game's title (default: the scene's game line)
  --icon FILE.png     export only: the game's icon, a square PNG of at least 16x16
  --version X.Y.Z     export only: the game's version, 1 to 4 numbers

window controls:
  W A S D  move    Space / Q  up / down (walking: Space jumps)    Shift  faster
  drag with the mouse (either button) or arrow keys  look around
  F  shadows on/off    T  anti-aliasing on/off    V  next view    B  boxes on/off
  P  pause    G  walk/fly    F2  save screenshot.png    R  start/stop recording.txt (lumel replay it)
  Esc  quit (with UI files: what the top screen's `back` says, else quit)
  menus: arrow keys move the focus, Enter presses (and W A S D, Space on a screen with
  `input ui`), the mouse focuses what it is over and a click presses it";

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Window,
    Shot {
        path: String,
    },
    Bench,
    /// Run a world for `--seconds` and watch its memory (`soak.rs`).
    Soak,
    Inspect,
    Doctor,
    /// What the graphics card supports through Direct3D 12 (`gpu12::probe`).
    Gpu,
    Play {
        script: String,
    },
    /// Replay a recording step by step (`replay/mod.rs`; options in `Cli::replay`).
    Replay {
        script: String,
    },
    /// Replay every saved check in a folder or one file (`replay/checks.rs`).
    Checks {
        path: String,
    },
    Diff {
        a: String,
        b: String,
    },
    Check {
        path: String,
    },
    Format {
        path: String,
    },
    /// Move a piece file and rewrite what names it (`piece_move.rs`).
    MovePiece {
        from: String,
        to: String,
    },
    /// Render a run's sound offline (the scene goes in `Cli::scene_file`).
    Listen,
    /// Make one .exe that plays a game (`lumel help export`).
    Export(crate::export::Options),
    /// The studio in a window, on this scene (none: the last one, else the demo scene).
    Edit {
        path: Option<String>,
    },
    /// Each line of a file run as one command, all in this process (`main.rs`: `batch`).
    Batch {
        path: String,
    },
    /// The usage text, or with a topic (one of [`HELP_TOPICS`]) that file format's lines.
    Help {
        topic: Option<String>,
    },
}

/// The file formats `lumel help TOPIC` describes, and `export` and `replay`.
pub const HELP_TOPICS: [&str; 6] = ["scene", "ui", "play", "script", "export", "replay"];

/// The folder `lumel checks` replays when given none.
pub const DEFAULT_CHECKS: &str = "checks";

/// What `lumel help` prints: the usage, or every line of one file format,
/// from the tables next to each parser.
pub fn help_text(topic: Option<&str>) -> String {
    match topic {
        Some("scene") => lumel::scene_file::help::text(),
        Some("ui") => lumel::ui::help::text(),
        Some("play") => lumel::control::help::text(),
        Some("script") => lumel::script::help::text(),
        Some("export") => crate::export::HELP.to_string(),
        Some("replay") => crate::replay::HELP.to_string(),
        _ => USAGE.to_string(),
    }
}

/// Channel differences `diff` ignores unless told otherwise.
pub const DEFAULT_TOLERANCE: u8 = 3;

/// What draws the pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The processor: exact and the same on every machine.
    Cpu,
    /// The graphics card (or WARP with `software`).
    Gpu { software: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cli {
    pub command: Command,
    /// The built-in world to show (`--scene NAME`, `--objects`).
    pub world: World,
    /// A scene file to show instead of a built-in world (`--scene FILE.scene`).
    pub scene_file: Option<String>,
    /// `--scene` named a built-in world (even `--scene demo`).
    pub scene_given: bool,
    pub width: usize,
    pub height: usize,
    /// `--size` was given (the window then opens at it, whatever the scene's `window-size` says).
    pub size_given: bool,
    pub camera: Option<Vec3>,
    /// `--camera NAME`: a scene's camera to look through.
    pub camera_name: Option<String>,
    pub look: Option<Vec3>,
    pub time: f32,
    /// `--time` was given: shot, inspect and doctor run the world's steps there (`game::timeline`).
    pub time_given: bool,
    pub frames: usize,
    /// `--frames` was given: `play` then stops after that many steps.
    pub frames_given: bool,
    pub threads: Option<usize>,
    pub obj: Option<String>,
    pub shadows: bool,
    pub antialias: bool,
    pub view: View,
    pub boxes: bool,
    /// Pixel (x, y) for `inspect` to describe.
    pub pixel: Option<(usize, usize)>,
    /// Object (index or name) to point the camera at.
    pub frame: Option<String>,
    /// File for `play` to write the camera of every frame to.
    pub trace: Option<String>,
    /// File for `bench` and `play` to write every frame's times to (`frames.rs`).
    pub times: Option<String>,
    /// `--card-alone`: with `times`, each frame alone on the card (`frames.rs`, "The card alone").
    pub card_alone: bool,
    /// Picture file for `play`'s filmstrip.
    pub film: Option<String>,
    /// Picture file for `diff`'s red differences.
    pub out: Option<String>,
    /// `listen`'s input script.
    pub script: Option<String>,
    /// Window: a silent sound device.
    pub mute: bool,
    /// `diff`'s tolerance, if given.
    pub tolerance: Option<u8>,
    /// What draws: the window uses the graphics card unless told otherwise,
    /// everything else the processor. See [`Cli::backend`].
    pub backend: Option<Backend>,
    /// Window: wait for the monitor's refresh between frames.
    pub vsync: bool,
    /// Window: close after this many seconds and print a report.
    pub seconds: Option<f32>,
    /// UI files to run besides the scene's (`--ui`).
    pub ui: Vec<String>,
    /// UI screens to show on top (`--show`).
    pub show: Vec<String>,
    /// `shot`: text to draw over the picture.
    pub text: Option<ShotText>,
    /// `--saves DIR`: the folder save files go in.
    pub saves: Option<String>,
    /// `shot` and `bench`: draw the studio editing this scene file (`--edit`).
    pub edit: Option<String>,
    /// `--view walkmap`: draw the scene's walk map over the picture.
    pub walkmap: bool,
    /// `--route X,Y,Z,X,Y,Z`: with `--view walkmap`, the route drawn on it.
    pub route: Option<(Vec3, Vec3)>,
    /// `--d3d12`: draw on the graphics card through Direct3D 12 (implies `--gpu`).
    pub d3d12: bool,
    /// `--ray-shadows`: trace the sun's shadow whatever the scene says (implies `--d3d12`).
    pub ray_shadows: bool,
    /// `--vulkan`: draw on the graphics card through Vulkan (implies `--gpu`; with
    /// `--ray-shadows`, Vulkan traces them).
    pub vulkan: bool,
    /// `replay` and `checks`: what to do at which frame.
    pub replay: ReplayOptions,
}

/// `replay`'s and `checks`' options (`lumel help replay`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayOptions {
    /// `--at N`: stop at frame N (0 is the start) instead of the end.
    pub at: Option<usize>,
    /// `--shot FILE.png`: the picture at that frame.
    pub shot: Option<String>,
    /// `--state`: the state's fields at that frame.
    pub state: bool,
    /// `--inspect`: what `inspect` says at that frame.
    pub inspect: bool,
    /// `--twice`: run it twice in this process and name the first frame whose state differs.
    pub twice: bool,
    /// `--accept`: write this run's hashes (and a check's kept state and pictures) into the file.
    pub accept: bool,
    /// `--make-check`: mark the file as a check, then accept.
    pub make_check: bool,
    /// `--control`: read commands from standard input (frame, step, back, shot, state...).
    pub control: bool,
}

/// `--text` and its options, checked: the font is a path, loaded later.
#[derive(Clone, Debug, PartialEq)]
pub struct ShotText {
    pub text: String,
    pub font: String,
    pub size: f32,
    pub at: (i32, i32),
    pub width: Option<f32>,
    pub align: Align,
    /// 0x00RRGGBB.
    pub color: u32,
}

impl Cli {
    /// What draws for this command.
    pub fn backend(&self) -> Backend {
        self.backend.unwrap_or(match self.command {
            Command::Window => Backend::Gpu { software: false },
            _ => Backend::Cpu,
        })
    }
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            command: Command::Window,
            world: World::Demo,
            scene_file: None,
            scene_given: false,
            width: 1280,
            height: 720,
            size_given: false,
            camera: None,
            camera_name: None,
            look: None,
            time: 1.0,
            time_given: false,
            frames: 120,
            frames_given: false,
            threads: None,
            obj: None,
            shadows: true,
            antialias: true,
            view: View::Lit,
            boxes: false,
            pixel: None,
            frame: None,
            trace: None,
            times: None,
            card_alone: false,
            film: None,
            out: None,
            script: None,
            mute: false,
            tolerance: None,
            backend: None,
            vsync: true,
            seconds: None,
            ui: Vec::new(),
            show: Vec::new(),
            text: None,
            saves: None,
            edit: None,
            walkmap: false,
            route: None,
            d3d12: false,
            ray_shadows: false,
            vulkan: false,
            replay: ReplayOptions::default(),
        }
    }
}

impl Cli {
    /// Where this run's saves go: `--saves`, else the player's own folder
    /// for the window, else a throwaway one (headless runs never touch the player's).
    pub fn saves_place(&self) -> lumel::save::folder::Where {
        use lumel::save::folder::Where;
        match (&self.saves, &self.command) {
            (Some(dir), _) => Where::Dir(dir.into()),
            (None, Command::Window) => Where::Player,
            (None, _) => Where::Throwaway,
        }
    }
}

/// Most worker threads accepted; more would only cost memory and setup time.
pub const MAX_THREADS: usize = 1024;
/// Most objects `--objects` accepts.
pub const MAX_OBJECTS: usize = 1_000_000;

/// Like [`parse`], for the raw arguments the OS gives, which may not be valid text.
pub fn parse_os(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Cli, String> {
    let args = args
        .into_iter()
        .map(|a| a.into_string().map_err(|bad| format!("argument {bad:?} is not valid text")))
        .collect::<Result<Vec<_>, _>>()?;
    parse(args)
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let (mut stress, mut textured, mut objects) = (false, false, None);
    let (mut text, mut font, mut text_options) = (None, None, false);
    // export's --name, --icon and --version.
    let mut export: (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut shot_text = ShotText {
        text: String::new(),
        font: String::new(),
        size: 32.0,
        at: (16, 16),
        width: None,
        align: Align::Left,
        color: 0xffffff,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        // A command word is only accepted while no command has been chosen yet.
        let no_command_yet = cli.command == Command::Window;
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "shot" if no_command_yet => cli.command = Command::Shot { path: value("shot")? },
            "bench" if no_command_yet => cli.command = Command::Bench,
            "soak" if no_command_yet => cli.command = Command::Soak,
            "inspect" if no_command_yet => cli.command = Command::Inspect,
            "doctor" if no_command_yet => cli.command = Command::Doctor,
            "gpu" if no_command_yet => cli.command = Command::Gpu,
            "play" if no_command_yet => cli.command = Command::Play { script: value("play")? },
            "replay" if no_command_yet => cli.command = Command::Replay { script: value("replay")? },
            "checks" if no_command_yet => cli.command = Command::Checks { path: DEFAULT_CHECKS.into() },
            dir if matches!(&cli.command, Command::Checks { path } if path == DEFAULT_CHECKS)
                && !dir.starts_with('-') =>
            {
                cli.command = Command::Checks { path: dir.to_string() }
            }
            "--at" => {
                let n = value("--at")?;
                cli.replay.at =
                    Some(n.parse().map_err(|_| format!("--at needs a frame number (0 or more), got '{n}'"))?);
            }
            "--shot" => cli.replay.shot = Some(value("--shot")?),
            "--state" => cli.replay.state = true,
            "--inspect" => cli.replay.inspect = true,
            "--twice" => cli.replay.twice = true,
            "--accept" => cli.replay.accept = true,
            "--make-check" => cli.replay.make_check = true,
            "--control" => cli.replay.control = true,
            "diff" if no_command_yet => cli.command = Command::Diff { a: value("diff")?, b: value("diff")? },
            "check" if no_command_yet => cli.command = Command::Check { path: value("check")? },
            "format" if no_command_yet => cli.command = Command::Format { path: value("format")? },
            "move-piece" if no_command_yet => {
                cli.command = Command::MovePiece { from: value("move-piece")?, to: value("move-piece")? }
            }
            "batch" if no_command_yet => cli.command = Command::Batch { path: value("batch")? },
            "help" if no_command_yet => cli.command = Command::Help { topic: None },
            "edit" if no_command_yet => cli.command = Command::Edit { path: None },
            "--edit" => cli.edit = Some(value("--edit")?),
            scene if cli.command == (Command::Edit { path: None }) && !scene.starts_with('-') => {
                cli.command = Command::Edit { path: Some(scene.to_string()) }
            }
            "listen" if no_command_yet => {
                cli.command = Command::Listen;
                cli.scene_file = Some(value("listen")?);
            }
            "export" if no_command_yet => {
                let (scene, out) = (value("export")?, value("export")?);
                cli.command =
                    Command::Export(crate::export::Options { scene, out, name: None, icon: None, version: None });
            }
            "--name" => export.0 = Some(value("--name")?),
            "--icon" => export.1 = Some(value("--icon")?),
            "--version" => export.2 = Some(value("--version")?),
            "--script" => cli.script = Some(value("--script")?),
            "--mute" => cli.mute = true,
            "--help" | "-h" => return Ok(Cli { command: Command::Help { topic: None }, ..Cli::default() }),
            "--size" => {
                (cli.width, cli.height) = parse_size(&value("--size")?)?;
                cli.size_given = true;
            }
            // A position has commas; anything else names one of the scene's cameras.
            "--camera" => match value("--camera")? {
                v if v.contains(',') => cli.camera = Some(parse_vec3(&v)?),
                name => cli.camera_name = Some(name),
            },
            "--look" => cli.look = Some(parse_vec3(&value("--look")?)?),
            "--time" => (cli.time, cli.time_given) = (parse_number(&value("--time")?, "--time")?, true),
            "--frames" => {
                cli.frames = parse_count(&value("--frames")?, "--frames")?;
                cli.frames_given = true;
            }
            "--threads" => {
                let n = parse_count(&value("--threads")?, "--threads")?;
                if n > MAX_THREADS {
                    return Err(format!("--threads is limited to {MAX_THREADS}, got {n}"));
                }
                cli.threads = Some(n);
            }
            "--obj" => cli.obj = Some(value("--obj")?),
            "--ui" => cli.ui.push(value("--ui")?),
            "--show" => cli.show.push(value("--show")?),
            // A path ending in .scene is a scene file; anything else names a built-in world.
            "--level" => return Err("levels are now scenes: use --scene FILE.scene".into()),
            "--scene" => match value("--scene")? {
                file if file.to_ascii_lowercase().ends_with(".scene") => cli.scene_file = Some(file),
                old if old.to_ascii_lowercase().ends_with(".lvl") => {
                    return Err(format!(
                        "levels are now scenes: rename {old} to end in .scene and use --scene FILE.scene"
                    ))
                }
                name => {
                    cli.scene_given = true;
                    (stress, textured) = match name.as_str() {
                        "demo" => (false, false),
                        "stress" => (true, false),
                        "textured" => (true, true),
                        other => {
                            return Err(format!(
                            "--scene needs a FILE.scene or a built-in world (demo, stress, textured), got '{other}' \
                                 (a scene file's name must end in .scene)"
                        ))
                        }
                    }
                }
            },
            "--objects" => {
                let n = parse_count(&value("--objects")?, "--objects")?;
                if n > MAX_OBJECTS {
                    return Err(format!("--objects is limited to {MAX_OBJECTS}, got {n}"));
                }
                objects = Some(n);
            }
            "--no-shadows" => cli.shadows = false,
            "--no-aa" => cli.antialias = false,
            // `walkmap` draws the scene's walk map over the lit picture (`game::walkmap`).
            "--view" => match value("--view")? {
                name if name.eq_ignore_ascii_case("walkmap") => cli.walkmap = true,
                name => {
                    let names: Vec<&str> = View::ALL.iter().map(|v| v.name()).chain(["walkmap"]).collect();
                    cli.view = View::from_name(&name)
                        .ok_or(format!("--view needs one of {}, got '{name}'", names.join(", ")))?;
                }
            },
            "--route" => {
                let v = value("--route")?;
                let n: Vec<f32> = v.split(',').map(|s| s.trim().parse().unwrap_or(f32::NAN)).collect();
                let Some([ax, ay, az, bx, by, bz]) =
                    n[..].try_into().ok().filter(|n: &[f32; 6]| n.iter().all(|x| x.is_finite()))
                else {
                    return Err(format!("--route needs six numbers X,Y,Z,X,Y,Z (from, to), got '{v}'"));
                };
                cli.route = Some((Vec3::new(ax, ay, az), Vec3::new(bx, by, bz)));
            }
            "--boxes" => cli.boxes = true,
            "--pixel" => cli.pixel = Some(parse_pixel(&value("--pixel")?)?),
            "--frame" => cli.frame = Some(value("--frame")?),
            "--trace" => cli.trace = Some(value("--trace")?),
            "--times" => cli.times = Some(value("--times")?),
            "--card-alone" => cli.card_alone = true,
            "--film" => cli.film = Some(value("--film")?),
            "--saves" => cli.saves = Some(value("--saves")?),
            "--out" => cli.out = Some(value("--out")?),
            "--tolerance" => {
                let n = value("--tolerance")?;
                cli.tolerance =
                    Some(n.parse().map_err(|_| format!("--tolerance needs a whole number from 0 to 255, got '{n}'"))?);
            }
            "--gpu" | "--software" | "--cpu" | "--d3d12" | "--ray-shadows" | "--vulkan" => {
                if arg == "--d3d12" || arg == "--ray-shadows" {
                    cli.d3d12 = true;
                }
                cli.vulkan |= arg == "--vulkan";
                cli.ray_shadows |= arg == "--ray-shadows";
                let wanted = match arg.as_str() {
                    "--cpu" => Backend::Cpu,
                    other => Backend::Gpu { software: other == "--software" },
                };
                cli.backend = Some(match (cli.backend, wanted) {
                    (None, wanted) => wanted,
                    // --gpu --software in either order: WARP.
                    (Some(Backend::Gpu { software: a }), Backend::Gpu { software: b }) => {
                        Backend::Gpu { software: a || b }
                    }
                    (Some(Backend::Cpu), Backend::Cpu) => Backend::Cpu,
                    _ => return Err("--cpu can't go with --gpu or --software".into()),
                });
            }
            "--no-vsync" => cli.vsync = false,
            "--seconds" => {
                let s = parse_number(&value("--seconds")?, "--seconds")?;
                if s <= 0.0 {
                    return Err("--seconds needs a number above 0".into());
                }
                cli.seconds = Some(s);
            }
            "--text" => text = Some(value("--text")?.replace("\\n", "\n")),
            "--font" => font = Some(value("--font")?),
            "--text-size" | "--text-at" | "--text-width" | "--text-align" | "--text-color" => {
                text_options = true;
                let v = value(&arg)?;
                match arg.as_str() {
                    "--text-size" => shot_text.size = parse_pixels(&v, "--text-size")?,
                    "--text-width" => shot_text.width = Some(parse_pixels(&v, "--text-width")?),
                    "--text-at" => {
                        let err = || format!("--text-at needs X,Y in whole pixels like 16,16, got '{v}'");
                        let (x, y) = v.split_once(',').ok_or_else(err)?;
                        shot_text.at = (x.trim().parse().map_err(|_| err())?, y.trim().parse().map_err(|_| err())?);
                    }
                    "--text-align" => {
                        shot_text.align = Align::from_name(&v)
                            .ok_or(format!("--text-align needs left, center or right, got '{v}'"))?
                    }
                    _ => {
                        let hex = v.trim_start_matches('#');
                        shot_text.color = u32::from_str_radix(hex, 16)
                            .ok()
                            .filter(|_| hex.len() == 6)
                            .ok_or(format!("--text-color needs a hex color like ffcc00, got '{v}'"))?;
                    }
                }
            }
            topic if cli.command == (Command::Help { topic: None }) && !topic.starts_with('-') => {
                if topic == "level" {
                    return Err("levels are now scenes: use lumel help scene".into());
                }
                if !HELP_TOPICS.contains(&topic) {
                    return Err(format!("help needs {}, got '{topic}'", HELP_TOPICS.join(", ")));
                }
                cli.command = Command::Help { topic: Some(topic.to_string()) };
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if let Command::Export(o) = &cli.command {
        if cli != (Cli { command: cli.command.clone(), ..Cli::default() }) || text.is_some() || font.is_some() {
            return Err("export takes a scene, the .exe to write, and only --name, --icon and --version".into());
        }
        if !o.scene.to_ascii_lowercase().ends_with(".scene") || !o.out.to_ascii_lowercase().ends_with(".exe") {
            return Err(format!("export needs SCENE.scene OUT.exe, got '{}' '{}'", o.scene, o.out));
        }
        if let Some(v) = &export.2 {
            crate::export::version::numbers(v)?;
        }
        let (name, icon, version) = export;
        cli.command = Command::Export(crate::export::Options { name, icon, version, ..o.clone() });
    } else if export != (None, None, None) {
        return Err("--name, --icon and --version only work with export".into());
    }
    if matches!(cli.command, Command::Batch { .. })
        && (cli != (Cli { command: cli.command.clone(), ..Cli::default() }) || text.is_some() || font.is_some())
    {
        return Err("batch takes only its file; each line has its own options".into());
    }
    match (text, font) {
        (Some(text), Some(font)) => cli.text = Some(ShotText { text, font, ..shot_text }),
        (Some(_), None) => {
            return Err(
                "--text needs --font FILE.ttf: the engine has no built-in font, so name the font to draw with".into()
            )
        }
        (None, Some(_)) => return Err("--font only goes with --text".into()),
        (None, None) if text_options => {
            return Err("--text-size, --text-at, --text-width, --text-align and --text-color go with --text".into())
        }
        (None, None) => {}
    }
    if cli.text.is_some() && !matches!(cli.command, Command::Shot { .. }) {
        return Err("--text only works with shot".into());
    }
    let window = cli.command == Command::Window;
    let with_world = "only works with shot, bench, inspect, doctor, play and the window";
    let file_command =
        matches!(cli.command, Command::Check { .. } | Command::Format { .. } | Command::MovePiece { .. });
    if cli.scene_given && file_command {
        return Err(format!("--scene {with_world}"));
    }
    if cli.scene_file.is_some() {
        if file_command || matches!(cli.command, Command::Diff { .. }) {
            return Err(format!("--scene {with_world}"));
        }
        if cli.scene_given {
            return Err("--scene names the world once: a scene file or a built-in, not both".into());
        }
        if cli.obj.is_some() {
            return Err("--obj only works with the demo world; put 'shape model FILE.obj' in the scene instead".into());
        }
    }
    if stress {
        let objects = objects.unwrap_or(STRESS_OBJECTS);
        cli.world = if textured { World::Textured { objects } } else { World::Stress { objects } };
        if matches!(cli.command, Command::Diff { .. }) {
            return Err(format!("--scene {with_world}"));
        }
        if cli.obj.is_some() {
            return Err("--obj only works with the demo world".into());
        }
    } else if objects.is_some() {
        return Err("--objects only works with --scene stress or textured".into());
    }
    if matches!(cli.backend, Some(Backend::Gpu { .. }))
        && !matches!(
            cli.command,
            Command::Window
                | Command::Shot { .. }
                | Command::Bench
                | Command::Play { .. }
                | Command::Soak
                | Command::Replay { .. }
        )
        && !(cli.command == Command::Gpu && !cli.d3d12)
        && !(matches!(cli.command, Command::Edit { .. }) && cli.d3d12)
    {
        return Err("--gpu and --software only work with shot, bench, soak, play and the window".into());
    }
    if cli.d3d12
        && !matches!(
            cli.command,
            Command::Window
                | Command::Shot { .. }
                | Command::Bench
                | Command::Soak
                | Command::Play { .. }
                | Command::Replay { .. }
                | Command::Edit { .. }
        )
    {
        return Err("--d3d12 and --ray-shadows only work with shot, bench, soak, play, edit and the window".into());
    }
    if cli.ray_shadows && (matches!(cli.command, Command::Play { .. } | Command::Edit { .. }) || cli.edit.is_some()) {
        return Err(
            "--ray-shadows only works with shot, bench, soak and the window; play and the studio take --d3d12".into()
        );
    }
    if cli.vulkan
        && (!matches!(cli.command, Command::Window | Command::Shot { .. } | Command::Bench | Command::Soak)
            || cli.edit.is_some()
            || cli.backend == Some(Backend::Gpu { software: true }))
    {
        return Err("--vulkan only works with shot, bench, soak and the window for now, on the graphics card".into());
    }
    if cli.edit.is_some() && !matches!(cli.command, Command::Shot { .. } | Command::Bench) {
        return Err("--edit only works with shot and bench (the studio's window is `lumel edit`)".into());
    }
    if cli.edit.is_some() && (cli.scene_file.is_some() || cli.scene_given || !cli.ui.is_empty()) {
        return Err("--edit names the scene; it can't go with --scene or --ui".into());
    }
    if cli.backend == Some(Backend::Cpu) && !window {
        return Err("--cpu only works with the window (everything else draws on the processor already)".into());
    }
    if !window && !cli.vsync {
        return Err("--no-vsync and --seconds only work with the window".into());
    }
    if !window && cli.command != Command::Soak && cli.seconds.is_some() {
        return Err("--no-vsync and --seconds only work with the window (--seconds: and soak)".into());
    }
    if !cli.ui.is_empty() && (file_command || matches!(cli.command, Command::Diff { .. })) {
        return Err(format!("--ui {with_world}"));
    }
    if !cli.show.is_empty() && !matches!(cli.command, Command::Shot { .. } | Command::Inspect | Command::Bench) {
        return Err("--show only works with shot, inspect and bench".into());
    }
    if cli.frame.is_some() && cli.look.is_some() {
        return Err("--frame and --look both choose what to look at; use one of them".into());
    }
    if let Some(name) = &cli.camera_name {
        if !matches!(cli.command, Command::Shot { .. } | Command::Inspect) {
            return Err(format!("--camera {name} (a scene's camera) only works with shot and inspect"));
        }
        if cli.scene_file.is_none() || cli.frame.is_some() || cli.look.is_some() {
            return Err(format!("--camera {name} needs --scene FILE.scene, and no --frame or --look"));
        }
    }
    if !matches!(cli.command, Command::Play { .. }) && (cli.trace.is_some() || cli.film.is_some()) {
        return Err("--trace and --film only work with play".into());
    }
    if !matches!(cli.command, Command::Play { .. } | Command::Bench) && cli.times.is_some() {
        return Err("--times only works with bench and play".into());
    }
    if cli.card_alone && cli.times.is_none() {
        return Err("--card-alone only works with --times".into());
    }
    if cli.command == Command::Listen {
        if cli.out.is_none() {
            return Err("listen needs --out FILE.wav".into());
        }
    } else if !matches!(cli.command, Command::Diff { .. }) && (cli.out.is_some() || cli.tolerance.is_some()) {
        return Err("--out and --tolerance only work with diff".into());
    }
    if cli.command == Command::Listen && cli.tolerance.is_some() {
        return Err("--tolerance only works with diff".into());
    }
    if cli.script.is_some() && cli.command != Command::Listen {
        return Err("--script only works with listen (play takes its script after the word play)".into());
    }
    if cli.mute && !window {
        return Err("--mute only works with the window (the other commands never open a sound device)".into());
    }
    // Each filmstrip frame is a quarter of --size and needs room for its frame number.
    if cli.film.is_some() && (cli.width < 160 || cli.height < 90) {
        return Err(format!("--film needs a --size of at least 160x90, got {}x{}", cli.width, cli.height));
    }
    if let Some((x, y)) = cli.pixel {
        if x >= cli.width || y >= cli.height {
            return Err(format!("--pixel {x},{y} is outside the {}x{} image", cli.width, cli.height));
        }
    }
    check_replay_options(&cli)?;
    Ok(cli)
}

/// `replay`'s options only go with it (`--accept` with `checks` too), and its jobs don't mix.
fn check_replay_options(cli: &Cli) -> Result<(), String> {
    let r = &cli.replay;
    let replay = matches!(cli.command, Command::Replay { .. });
    let checks = matches!(cli.command, Command::Checks { .. });
    let any = r.at.is_some() || r.shot.is_some() || r.state || r.inspect || r.twice || r.make_check || r.control;
    if !replay && (any || (r.accept && !checks)) {
        return Err("--at, --shot, --state, --inspect, --twice, --accept, --make-check and --control only work \
                    with replay (--accept: and checks)"
            .into());
    }
    if r.control && (r.at.is_some() || r.shot.is_some() || r.state || r.inspect || r.twice) {
        return Err("--control takes its frames and shots from standard input: no --at, --shot, --state, \
                    --inspect or --twice with it"
            .into());
    }
    if (r.accept || r.make_check) && (r.at.is_some() || r.control) {
        return Err("--accept and --make-check replay the whole file: no --at or --control with them".into());
    }
    Ok(())
}

fn parse_pixel(s: &str) -> Result<(usize, usize), String> {
    let err = || format!("--pixel needs X,Y like 640,360, got '{s}'");
    let (x, y) = s.split_once(',').ok_or_else(err)?;
    Ok((x.trim().parse().map_err(|_| err())?, y.trim().parse().map_err(|_| err())?))
}

fn parse_number(s: &str, name: &str) -> Result<f32, String> {
    s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("{name} needs a number, got '{s}'"))
}

/// A size in pixels: above 0 and at most 4096.
fn parse_pixels(s: &str, name: &str) -> Result<f32, String> {
    s.parse::<f32>()
        .ok()
        .filter(|v| *v > 0.0 && *v <= 4096.0)
        .ok_or(format!("{name} needs a number of pixels above 0 and at most 4096, got '{s}'"))
}

/// A whole number of at least 1.
fn parse_count(s: &str, name: &str) -> Result<usize, String> {
    s.parse::<usize>().ok().filter(|&n| n > 0).ok_or(format!("{name} needs a whole number above 0, got '{s}'"))
}

fn parse_size(s: &str) -> Result<(usize, usize), String> {
    let err = || format!("--size needs WIDTHxHEIGHT like 1280x720, got '{s}'");
    let (w, h) = s.split_once('x').ok_or_else(err)?;
    let (w, h) = (parse_count(w, "--size").map_err(|_| err())?, parse_count(h, "--size").map_err(|_| err())?);
    if w > 8192 || h > 8192 {
        return Err(format!("--size is limited to 8192x8192, got '{s}'"));
    }
    Ok((w, h))
}

fn parse_vec3(s: &str) -> Result<Vec3, String> {
    let parts: Vec<&str> = s.split(',').collect();
    let [x, y, z] = parts[..] else { return Err(format!("expected X,Y,Z like 0,3,9, got '{s}'")) };
    Ok(Vec3::new(parse_number(x, "X")?, parse_number(y, "Y")?, parse_number(z, "Z")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(s: &str) -> Result<Cli, String> {
        parse(s.split_whitespace().map(String::from))
    }

    #[test]
    fn no_arguments_opens_the_window_with_defaults() {
        assert_eq!(parse_str("").unwrap(), Cli::default());
    }

    #[test]
    fn camera_takes_a_position_or_a_scenes_camera_name() {
        let cli = parse_str("shot out.png --scene a.scene --camera room").unwrap();
        assert_eq!((cli.camera, cli.camera_name.as_deref()), (None, Some("room")));
        assert!(parse_str("inspect --scene a.scene --camera room").is_ok());
        for (bad, wanted) in [
            ("play run.txt --camera room", "only works with shot and inspect"),
            ("shot out.png --camera room", "needs --scene FILE.scene"),
            ("shot out.png --scene stress --camera room", "needs --scene FILE.scene"),
            ("shot out.png --scene a.scene --camera room --look 0,0,0", "no --frame or --look"),
        ] {
            assert!(parse_str(bad).unwrap_err().contains(wanted), "{bad}");
        }
    }

    #[test]
    fn shot_with_options() {
        let cli = parse_str("shot out.png --size 320x200 --camera 1,2,3 --look 0,1,0 --time 2.5 --no-aa").unwrap();
        assert_eq!(cli.command, Command::Shot { path: "out.png".into() });
        assert_eq!((cli.width, cli.height), (320, 200));
        assert_eq!(cli.camera, Some(Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(cli.look, Some(Vec3::new(0.0, 1.0, 0.0)));
        assert_eq!(cli.time, 2.5);
        assert!(!cli.antialias && cli.shadows);
    }

    #[test]
    fn the_walkmap_view_and_a_route() {
        let cli = parse_str("shot out.png --view walkmap --route 1,0,2,-3,0,4.5").unwrap();
        assert!(cli.walkmap && cli.view == View::default());
        assert_eq!(cli.route, Some((Vec3::new(1.0, 0.0, 2.0), Vec3::new(-3.0, 0.0, 4.5))));
        assert!(!parse_str("shot out.png --view depth").unwrap().walkmap);
        assert!(parse_str("shot out.png --route 1,2,3").unwrap_err().contains("six numbers"));
        assert!(parse_str("shot out.png --route 1,x,2,3,4,5,6").unwrap_err().contains("six numbers"));
        assert!(parse_str("shot out.png --view nope").unwrap_err().contains("walkmap"));
    }

    #[test]
    fn doctor_and_frame_by_name() {
        let cli = parse(["doctor".to_string(), "--frame".into(), "red sphere".into()]).unwrap();
        assert_eq!((cli.command, cli.frame.as_deref()), (Command::Doctor, Some("red sphere")));
        assert!(parse_str("shot x.png --frame").unwrap_err().contains("--frame needs a value"));
        assert!(parse_str("shot x.png --frame 3 --look 0,0,0").unwrap_err().contains("use one of them"));
    }

    #[test]
    fn play_with_a_trace_and_a_film() {
        let cli = parse_str("play run.txt --trace t.jsonl --film f.png").unwrap();
        assert_eq!(cli.command, Command::Play { script: "run.txt".into() });
        assert_eq!((cli.trace.as_deref(), cli.film.as_deref()), (Some("t.jsonl"), Some("f.png")));
        assert!(parse_str("shot x.png --film f.png").unwrap_err().contains("only work with play"));
        assert!(parse_str("play run.txt --film f.png --size 7x7").unwrap_err().contains("at least 160x90"));
        assert_eq!(
            parse_str("--help shot x.png").unwrap().command,
            Command::Help { topic: None },
            "help wins wherever it is"
        );
    }

    #[test]
    fn frame_times_with_the_card_alone() {
        let cli = parse_str("bench --gpu --times t.txt --card-alone").unwrap();
        assert_eq!((cli.times.as_deref(), cli.card_alone), (Some("t.txt"), true));
        assert!(!parse_str("play run.txt --times t.txt").unwrap().card_alone);
        assert!(parse_str("bench --gpu --card-alone").unwrap_err().contains("--card-alone only works with --times"));
    }

    #[test]
    fn help_takes_a_file_format_topic() {
        assert_eq!(parse_str("help").unwrap().command, Command::Help { topic: None });
        for topic in HELP_TOPICS {
            let cli = parse_str(&format!("help {topic}")).unwrap();
            assert_eq!(cli.command, Command::Help { topic: Some(topic.into()) });
            let text = help_text(Some(topic));
            assert!(text != USAGE && text.lines().count() > 20, "help {topic}: {text}");
        }
        let wrong = parse_str("help sky").unwrap_err();
        assert!(wrong.contains("help needs scene, ui, play, script, export, replay, got 'sky'"), "{wrong}");
        assert!(parse_str("help scene ui").unwrap_err().contains("unknown argument 'ui'"));
        assert_eq!(help_text(None), USAGE);
    }

    #[test]
    fn replay_and_checks_take_their_options_and_only_they_do() {
        let cli = parse_str("replay rec.txt --at 0 --shot a.png --state --inspect --gpu").unwrap();
        assert_eq!(cli.command, Command::Replay { script: "rec.txt".into() });
        assert_eq!((cli.replay.at, cli.replay.shot.as_deref(), cli.replay.state), (Some(0), Some("a.png"), true));
        assert_eq!(parse_str("checks").unwrap().command, Command::Checks { path: "checks".into() });
        let some = parse_str("checks tests/checks --accept").unwrap();
        assert_eq!((some.command, some.replay.accept), (Command::Checks { path: "tests/checks".into() }, true));
        for (args, wanted) in [
            ("play x.txt --at 3", "only work with replay"),
            ("checks --state", "only work with replay"),
            ("replay x.txt --at -1", "--at needs a frame number"),
            ("replay x.txt --control --at 4", "--control takes its frames"),
            ("replay x.txt --accept --at 4", "replay the whole file"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn export_takes_a_scene_an_exe_and_its_three_options_in_any_order() {
        let cli = parse_str("--icon i.png export a.scene b.exe --version 1.2 --name Game").unwrap();
        let options = crate::export::Options {
            scene: "a.scene".into(),
            out: "b.exe".into(),
            name: Some("Game".into()),
            icon: Some("i.png".into()),
            version: Some("1.2".into()),
        };
        assert_eq!(cli.command, Command::Export(options));
        for (args, wanted) in [
            ("export a.scene", "export needs a value"),
            ("export a.scene b.zip", "SCENE.scene OUT.exe"),
            ("export a.txt b.exe", "SCENE.scene OUT.exe"),
            ("export a.scene b.exe --version 1.2.3.4.5", "1 to 4 numbers"),
            ("export a.scene b.exe --gpu", "only --name, --icon and --version"),
            ("export a.scene b.exe --scene c.scene", "only --name, --icon and --version"),
            ("play x.txt --icon i.png", "only work with export"),
            ("--version", "--version needs a value"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn the_old_level_names_each_say_what_to_use_now() {
        for (args, wanted) in [
            ("shot x.png --level a.scene", "levels are now scenes: use --scene FILE.scene"),
            ("--level", "levels are now scenes: use --scene FILE.scene"),
            ("shot x.png --scene a.lvl", "levels are now scenes: rename a.lvl to end in .scene"),
            ("shot x.png --scene A.LVL", "rename A.LVL"),
            ("help level", "levels are now scenes: use lumel help scene"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted) && !err.contains('\n'), "{args}: {err}");
        }
    }

    #[test]
    fn diff_two_pictures() {
        let cli = parse_str("diff a.png b.png --out d.png --tolerance 0").unwrap();
        assert_eq!(cli.command, Command::Diff { a: "a.png".into(), b: "b.png".into() });
        assert_eq!((cli.out.as_deref(), cli.tolerance), (Some("d.png"), Some(0)));
        assert!(parse_str("diff a.png").unwrap_err().contains("diff needs a value"));
        assert!(parse_str("diff a.png b.png --tolerance 300").unwrap_err().contains("0 to 255"));
        assert!(parse_str("shot x.png --out d.png").unwrap_err().contains("only work with diff"));
    }

    #[test]
    fn inspect_with_a_pixel() {
        let cli = parse_str("inspect --size 100x50 --pixel 99,49").unwrap();
        assert_eq!((cli.command, cli.pixel), (Command::Inspect, Some((99, 49))));
        assert!(parse_str("inspect --size 100x50 --pixel 100,0").unwrap_err().contains("outside the 100x50 image"));
        assert!(parse_str("inspect --pixel 5").unwrap_err().contains("X,Y"));
    }

    #[test]
    fn debug_view_and_boxes() {
        let cli = parse_str("shot x.png --view shadow --boxes").unwrap();
        assert_eq!((cli.view, cli.boxes), (View::Shadow, true));
        let err = parse_str("--view xray").unwrap_err();
        assert!(err.contains("lit, depth, normals, shadow, objects, cascades"), "{err}");
    }

    #[test]
    fn the_gpu_probe_and_direct3d_12() {
        assert_eq!(parse_str("gpu").unwrap().command, Command::Gpu);
        assert_eq!(parse_str("gpu --software").unwrap().backend(), Backend::Gpu { software: true });
        let cli = parse_str("bench --d3d12").unwrap();
        assert_eq!((cli.d3d12, cli.backend()), (true, Backend::Gpu { software: false }));
        let cli = parse_str("shot x.png --d3d12 --software").unwrap();
        assert_eq!((cli.d3d12, cli.backend()), (true, Backend::Gpu { software: true }));
        let cli = parse_str("shot x.png --ray-shadows").unwrap();
        assert_eq!((cli.ray_shadows, cli.d3d12, cli.backend()), (true, true, Backend::Gpu { software: false }));
        assert!(parse_str("soak --d3d12").unwrap().d3d12);
        // The window too.
        let cli = parse_str("--ray-shadows --scene scenes/showcase.scene").unwrap();
        assert_eq!((cli.command, cli.d3d12, cli.ray_shadows), (Command::Window, true, true));
        // play draws its timed frames and its film on Direct3D 12 (no ray traced shadows there).
        let cli = parse_str("play x --d3d12").unwrap();
        assert_eq!((cli.d3d12, cli.backend()), (true, Backend::Gpu { software: false }));
        // The studio too, in its window and headless.
        assert!(parse_str("edit --d3d12").unwrap().d3d12);
        assert!(parse_str("shot x.png --edit scenes/demo.scene --d3d12").unwrap().d3d12);
        for args in [
            "inspect --d3d12",
            "gpu --d3d12",
            "shot x.png --d3d12 --cpu",
            "--d3d12 --cpu",
            "play x --ray-shadows",
            "edit --ray-shadows",
            "shot x.png --edit scenes/demo.scene --ray-shadows",
        ] {
            assert!(parse_str(args).is_err(), "{args}");
        }
    }

    #[test]
    fn every_option_in_usage_starts_its_text_in_one_column() {
        for line in USAGE.lines().filter(|l| l.starts_with("  -")) {
            let b = line.as_bytes();
            assert!(b.len() > 22 && b[21] == b' ' && b[22] != b' ', "the text starts at column 22: {line:?}");
        }
    }

    #[test]
    fn vulkan() {
        let cli = parse_str("bench --vulkan").unwrap();
        assert_eq!((cli.vulkan, cli.d3d12, cli.backend()), (true, false, Backend::Gpu { software: false }));
        let cli = parse_str("shot x.png --vulkan --ray-shadows").unwrap();
        assert!(cli.vulkan && cli.ray_shadows);
        assert!(parse_str("--vulkan").unwrap().vulkan, "the window");
        for args in ["gpu --vulkan", "shot x.png --vulkan --software", "--vulkan --cpu", "play x --vulkan"] {
            assert!(parse_str(args).is_err(), "{args}");
        }
    }

    #[test]
    fn choosing_what_draws() {
        let gpu = Backend::Gpu { software: false };
        assert_eq!(parse_str("").unwrap().backend(), gpu, "the window uses the graphics card");
        assert_eq!(parse_str("shot x.png").unwrap().backend(), Backend::Cpu, "everything else the processor");
        assert_eq!(parse_str("bench --gpu").unwrap().backend(), gpu);
        assert_eq!(parse_str("--cpu").unwrap().backend(), Backend::Cpu);
        for args in ["shot x.png --software", "shot x.png --software --gpu", "shot x.png --gpu --software"] {
            assert_eq!(parse_str(args).unwrap().backend(), Backend::Gpu { software: true }, "{args}");
        }
        let cli = parse_str("--no-vsync --seconds 2.5").unwrap();
        assert_eq!((cli.vsync, cli.seconds), (false, Some(2.5)));
        for (args, wanted) in [
            ("--cpu --gpu", "can't go with"),
            ("--software --cpu", "can't go with"),
            ("inspect --gpu", "only work with shot, bench, soak, play and the window"),
            ("shot x.png --cpu", "--cpu only works with the window"),
            ("bench --no-vsync", "only work with the window"),
            ("shot x.png --seconds 3", "only work with the window"),
            ("--seconds 0", "above 0"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn choosing_the_world() {
        assert_eq!(parse_str("bench").unwrap().world, World::Demo);
        assert_eq!(parse_str("bench --scene stress").unwrap().world, World::Stress { objects: STRESS_OBJECTS });
        let cli = parse_str("--objects 500 shot x.png --scene stress").unwrap();
        assert_eq!(cli.world, World::Stress { objects: 500 }, "in any order");
        let cli = parse_str("bench --scene textured --objects 70").unwrap();
        assert_eq!(cli.world, World::Textured { objects: 70 });
        assert_eq!(parse_str("--scene stress --scene demo").unwrap().world, World::Demo, "the last built-in wins");
        for (args, wanted) in [
            ("--scene city", "--scene needs a FILE.scene or a built-in world (demo, stress, textured), got 'city'"),
            ("--scene city.txt", "must end in .scene"),
            ("bench --objects 5", "only works with --scene stress"),
            ("--scene stress --objects 0", "above 0"),
            ("--scene stress --objects 2000000", "limited to"),
            ("diff a.png b.png --scene stress", "only works with shot, bench"),
            ("shot x.png --scene stress --obj m.obj", "only works with the demo world"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn scene_files_and_their_commands() {
        let cli = parse_str("shot x.png --scene scenes/coins.scene").unwrap();
        assert_eq!(
            (cli.scene_file.as_deref(), cli.world, cli.scene_given),
            (Some("scenes/coins.scene"), World::Demo, false)
        );
        let cli = parse_str("shot x.png --scene My.SCENE").unwrap();
        assert_eq!(cli.scene_file.as_deref(), Some("My.SCENE"), "the ending in any case");
        let cli = parse_str("listen a.scene --out a.wav").unwrap();
        assert_eq!((cli.command, cli.scene_file.as_deref()), (Command::Listen, Some("a.scene")));
        assert_eq!(parse_str("check a.scene").unwrap().command, Command::Check { path: "a.scene".into() });
        assert_eq!(parse_str("format a.scene").unwrap().command, Command::Format { path: "a.scene".into() });
        let moved = Command::MovePiece { from: "a.piece".into(), to: "b/a.piece".into() };
        assert_eq!(parse_str("move-piece a.piece b/a.piece").unwrap().command, moved);
        assert!(parse_str("move-piece a.piece").unwrap_err().contains("move-piece needs a value"));
        assert_eq!(parse_str("batch runs.txt").unwrap().command, Command::Batch { path: "runs.txt".into() });
        assert!(parse_str("batch runs.txt --gpu").unwrap_err().contains("each line has its own options"));
        for (args, wanted) in [
            ("--scene a.scene --scene demo", "a scene file or a built-in, not both"),
            ("bench --scene stress --scene a.scene", "a scene file or a built-in, not both"),
            ("shot x.png --scene a.scene --obj m.obj", "put 'shape model FILE.obj' in the scene"),
            ("check a.scene --scene b.scene", "--scene only works with shot"),
            ("diff a.png b.png --scene b.scene", "--scene only works with shot"),
            ("format a.scene --scene demo", "--scene only works with shot"),
            ("shot x.png --scene a.scene --objects 5", "only works with --scene stress"),
            ("check", "check needs a value"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
        assert!(parse_str("diff a.png b.png --scene demo").is_ok(), "as before scene files came");
    }

    #[test]
    fn ui_files_and_screens_to_show() {
        let cli = parse_str("shot x.png --ui a.ui --ui b.ui --show pause --show options").unwrap();
        assert_eq!(
            (cli.ui, cli.show),
            (vec!["a.ui".to_string(), "b.ui".into()], vec!["pause".to_string(), "options".into()])
        );
        assert_eq!(parse_str("play r.txt --ui a.ui").unwrap().ui, ["a.ui"]);
        for (args, wanted) in [
            ("check a.ui --ui b.ui", "--ui only works with shot"),
            ("play r.txt --show pause", "--show only works with shot, inspect and bench"),
            ("--show pause", "--show only works"),
            ("shot x.png --ui", "--ui needs a value"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn text_on_a_shot_needs_a_font() {
        let cli = parse_str("shot x.png --text Hi\\nthere --font f.ttf --text-size 18 --text-at 5,-3 --text-width 200 --text-align center --text-color #ff8000").unwrap();
        let wanted = ShotText {
            text: "Hi\nthere".into(),
            font: "f.ttf".into(),
            size: 18.0,
            at: (5, -3),
            width: Some(200.0),
            align: Align::Center,
            color: 0xff8000,
        };
        assert_eq!(cli.text, Some(wanted));
        let plain = parse_str("shot x.png --text Hi --font f.ttf").unwrap().text.unwrap();
        assert_eq!(
            (plain.size, plain.at, plain.width, plain.align, plain.color),
            (32.0, (16, 16), None, Align::Left, 0xffffff)
        );
        for (args, wanted) in [
            ("shot x.png --text Hi", "--text needs --font FILE.ttf: the engine has no built-in font"),
            ("shot x.png --font f.ttf", "--font only goes with --text"),
            ("shot x.png --text-size 20", "go with --text"),
            ("bench --text Hi --font f.ttf", "--text only works with shot"),
            ("shot x.png --text Hi --font f.ttf --text-size 0", "above 0"),
            ("shot x.png --text Hi --font f.ttf --text-at 5", "X,Y"),
            ("shot x.png --text Hi --font f.ttf --text-align middle", "left, center or right"),
            ("shot x.png --text Hi --font f.ttf --text-color red", "hex color"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn options_may_come_before_the_command() {
        let cli = parse_str("--threads 2 --frames 10 bench").unwrap();
        assert_eq!((cli.command, cli.threads, cli.frames), (Command::Bench, Some(2), 10));
    }

    #[test]
    fn bad_input_gives_a_clear_error() {
        for (args, wanted) in [
            ("shot", "shot needs a value"),
            ("--size 100", "WIDTHxHEIGHT"),
            ("--size 0x10", "WIDTHxHEIGHT"),
            ("--camera 1,2", "X,Y,Z"),
            ("--threads 0", "above 0"),
            ("--threads 5000", "limited to 1024"),
            ("--time abc", "--time needs a number"),
            ("--frobnicate", "unknown argument"),
            ("bench shot x.png", "unknown argument 'shot'"),
        ] {
            let err = parse_str(args).unwrap_err();
            assert!(err.contains(wanted), "{args}: {err}");
        }
    }

    #[test]
    fn arguments_that_are_not_text_give_an_error_not_a_crash() {
        #[cfg(windows)]
        let bad = std::os::windows::ffi::OsStringExt::from_wide(&[0xD800]);
        #[cfg(unix)]
        let bad = std::os::unix::ffi::OsStrExt::from_bytes(&[0xff]).to_os_string();
        let err = parse_os(["--obj".into(), bad]).unwrap_err();
        assert!(err.contains("not valid text"), "{err}");
        assert_eq!(parse_os(["bench".into()]).unwrap().command, Command::Bench);
    }
}
