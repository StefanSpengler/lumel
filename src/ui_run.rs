//! The UI around the commands and the window: which UI files run (the
//! scene's `ui` lines, a script's, `--ui`), the [`Session`] that steps the
//! UI with the game and does what it asks (restart, another scene, quit, a
//! camera, the mouse's sensitivity and invert-y), then carries out a scene
//! switch the step asked for (`game::switch`: the new scene's UI and sounds
//! start, the player goes to its start; the step's report says so),
//! what `inspect` prints of it, and the UI `expect` lines of `play`. The
//! session also runs the game's sound ([`GameSound`]) with its steps, and
//! (`ui_around.rs`) tells scripts what the UI shows, what plays and the
//! settings, carries out what they ask of those, and hands them the UI's events.
//! (binary only)

use crate::json::{self, JsonLine};
use lumel::control::expect::Expect;
use lumel::control::{Input, Player, Walker, MAX_PITCH};
use lumel::demo::World;
use lumel::game::{switch, Game};
use lumel::render::{Pane, RenderSettings};
use lumel::scene_file::{Mouse, SceneFile};
use lumel::sound::GameSound;
use lumel::ui::{self, Frame, Laid, Request, Stepped, Ui, UiState, Values};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[path = "ui_around.rs"]
mod around;

/// The UI files of a scene (its `ui` lines, found from the scene file's folder), then `extra`.
pub fn paths(scene_file: Option<(&str, &SceneFile)>, extra: &[String]) -> Vec<String> {
    let mut out: Vec<String> = match scene_file {
        Some((path, scene_file)) => {
            let dir = Path::new(path).parent().unwrap_or(Path::new(""));
            scene_file.ui.iter().map(|u| dir.join(&u.value).to_string_lossy().into_owned()).collect()
        }
        None => Vec::new(),
    };
    out.extend(extra.iter().cloned());
    out
}

/// A game's UI and its state, stepped with the game.
pub struct Session {
    pub ui: Ui,
    pub state: UiState,
    /// UI files from the command line or a script: they stay when a `scene` action loads another scene.
    extra: Vec<String>,
    /// The scene file running (for restart and the next scene's UI), or the built-in world.
    scene: Option<String>,
    world: World,
    /// A `quit` action ran.
    pub quit: bool,
    /// The UI files that should run: the ones running, or the list a reload
    /// asked for that failed (so fixing a broken new file brings it in).
    wanted: Vec<String>,
    /// When the wanted UI files and the running fonts last changed, as [`Session::reload`] last saw them.
    stamps: Vec<Option<SystemTime>>,
    /// The first error of a UI file that is broken now (the window's title shows it).
    pub error: Option<String>,
    /// The scene's and the UI's sounds, stepped with the game.
    pub sound: GameSound,
    /// The mouse as `sensitivity` and `invert-y` actions set it (kept over
    /// restarts and scenes); `None`: the scene's `mouse` line.
    mouse: Option<Mouse>,
    /// Text a field copied or cut, for the window to put on the clipboard.
    pub copied: Option<String>,
    /// Where the mouse pointer last was in the steps' input (for scripts' `mouse`).
    pointer: Option<[i16; 2]>,
    /// What the UI holds as scripts see it (`ui_around`), built again after the UI changes.
    ui_info: Option<std::rc::Rc<lumel::game::outside::UiInfo>>,
    /// The game whose sound handles the sound holds (`ui_around`).
    sound_game: Option<lumel::game::outside::Serial>,
}

impl Session {
    /// The UI of `paths`, its state at the start (`size` is the picture's).
    pub fn new(
        paths: &[String],
        extra: &[String],
        scene: Option<&str>,
        world: World,
        size: (usize, usize),
    ) -> Result<Session, String> {
        let ui = if paths.is_empty() { Ui::default() } else { Ui::read(paths)? };
        let mut state = UiState::start(&ui);
        state.size = size;
        let wanted = paths.to_vec();
        let stamps = stamps(&wanted, &ui);
        let scene = scene.map(str::to_string);
        let extra = extra.to_vec();
        let sound = GameSound::new();
        let mut session = Session {
            ui,
            state,
            extra,
            scene,
            world,
            quit: false,
            wanted,
            stamps,
            error: None,
            mouse: None,
            sound,
            copied: None,
            pointer: None,
            ui_info: None,
            sound_game: None,
        };
        session.load_sound();
        Ok(session)
    }

    /// The sounds of the scene running now and of the UI (a new game: see [`GameSound::load`]).
    pub fn load_sound(&mut self) {
        let scene_file = self.scene.as_ref().and_then(|path| {
            let text = lumel::assets::read_to_string(path).ok()?;
            Some((lumel::scene_file::parse(&text).0, Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf()))
        });
        self.sound.load(scene_file.as_ref().map(|(s, dir)| (s, dir.as_path())), &self.ui);
    }

    /// How the mouse turns the view: as the UI's actions set it, else as the scene says.
    pub fn mouse(&self, game: &Game) -> Mouse {
        game.mouse_with(self.mouse.unwrap_or(game.mouse()))
    }

    /// The scene file running now (a `scene FILE` action changes it), if not a built-in world.
    pub fn scene(&self) -> Option<&str> {
        self.scene.as_deref()
    }

    /// No UI at all: steps are exactly the game's.
    #[cfg(test)]
    pub fn none() -> Session {
        Session::new(&[], &[], None, World::Demo, (1920, 1080)).expect("no files to read")
    }

    /// The UI files of the scene at `path` now, plus the extra ones (after a scene reload).
    pub fn paths_for(&self, path: &str, scene_file: &SceneFile) -> Vec<String> {
        paths(Some((path, scene_file)), &self.extra)
    }

    /// The extra UI files, as given (a recording names them).
    pub fn extra(&self) -> &[String] {
        &self.extra
    }

    /// One fixed step ([`ui::advance`]), then what the UI asked for.
    pub fn step(
        &mut self,
        player: &mut Player,
        game: &mut Game,
        input: &Input,
        settings: &mut RenderSettings,
    ) -> Stepped {
        // What scripts asked as their scene loaded (this one's, or one just switched to),
        // then what they see of the UI, sound and settings, those asks done.
        if input.pointer.is_some() {
            self.pointer = input.pointer;
        }
        let mut early = Stepped::default();
        self.carry_out(game, settings, &mut early);
        self.sound.react(&early, game);
        self.requests(&early.requests, player, game);
        // What those commands asked (a script's ui("set bus ...")) is done before the scripts look.
        let mut asked = Stepped::default();
        self.carry_out(game, settings, &mut asked);
        self.requests(&asked.requests, player, game);
        early.events.append(&mut asked.events);
        early.ui.append(&mut asked.ui);
        early.requests.append(&mut asked.requests);
        self.tell(game, settings, player);
        let mut stepped = ui::advance(&self.ui, &mut self.state, player, game, input, settings);
        self.carry_out(game, settings, &mut stepped);
        self.sound.react(&stepped, game);
        self.requests(&stepped.requests, player, game);
        // What the UI's own commands asked (a button's play-sound) is heard in the same step.
        let mut late = Stepped::default();
        self.carry_out(game, settings, &mut late);
        self.requests(&late.requests, player, game);
        stepped.events.append(&mut late.events);
        stepped.ui.append(&mut late.ui);
        stepped.requests.append(&mut late.requests);
        early.events.append(&mut stepped.events);
        early.ui.append(&mut stepped.ui);
        early.requests.append(&mut stepped.requests);
        let mut stepped = early;
        match game.switch() {
            Some(Ok(switched)) => {
                let path = switched.path.to_string_lossy().into_owned();
                stepped.events.extend(switched.events);
                if let Err(e) = self.switch_ui(&path) {
                    eprintln!("error: {e}");
                }
                to_start(player, game);
                self.load_sound();
                // What the new scene's scripts asked as they loaded is done at the next step's start.
                // The window and play treat it as the restart it is: the player is at a new start.
                stepped.requests.push(Request::Scene(switched.path));
            }
            Some(Err(failed)) => {
                eprintln!("error: {}", failed.error);
                stepped.events.extend(failed.events);
                stepped.events.push(lumel::game::Event::Error(failed.error));
            }
            None => {}
        }
        // (Not into a scene that just replaced the one whose UI did it.)
        if !stepped.requests.iter().any(|r| matches!(r, Request::Scene(_))) {
            self.report_ui(game, &stepped);
        }
        // Heard from the camera that is seen: a scene's live camera, or the player's eyes.
        self.sound.end_step(game, &game.view(player));
        stepped
    }

    /// Does what the UI and scripts asked for that is the session's to do (sounds and volumes are the sound's).
    fn requests(&mut self, requests: &[Request], player: &mut Player, game: &mut Game) {
        for request in requests {
            let done = match request {
                Request::Quit => {
                    self.quit = true;
                    continue;
                }
                Request::Copy(text) => {
                    self.copied = Some(text.clone());
                    continue;
                }
                Request::Text { name, text } => game.set_value(name, lumel::script::Value::text(text)),
                // A scene's restart and scene actions switch as load-scene does (keep values carry over).
                Request::Restart if self.scene.is_some() => {
                    game.request(switch::Request::Restart);
                    continue;
                }
                Request::Scene(path) => {
                    game.request(switch::Request::Path(path.clone()));
                    continue;
                }
                Request::Restart => self.fresh().map(|fresh| *game = fresh),
                // Asked for now, live from the next step (as a trigger's would be).
                Request::Camera(name) => game.use_camera(name),
                Request::Command(command) => game.run(command),
                Request::Sensitivity(degrees) => {
                    self.mouse = Some(self.mouse.unwrap_or(game.mouse()).with_sensitivity(*degrees));
                    Ok(())
                }
                Request::InvertY(on) => {
                    self.mouse = Some(Mouse { invert_y: *on, ..self.mouse.unwrap_or(game.mouse()) });
                    Ok(())
                }
            };
            match done {
                Ok(()) if matches!(request, Request::Restart) => {
                    to_start(player, game);
                    self.load_sound();
                }
                Ok(()) => {}
                Err(e) => eprintln!("error: {e}"),
            }
        }
    }

    /// A fresh game of the built-in world that runs now.
    fn fresh(&self) -> Result<Game, String> {
        Ok(Game::from_scene(self.world.build(None), self.world.default_camera()))
    }

    /// The game switched to the scene at `path` (`game::switch`): its UI
    /// (plus the extra files) starts. A broken UI file leaves none, and says why.
    /// The same UI files as now, unchanged since they were read (a restart,
    /// or scenes sharing a HUD), start again without being read: reading the
    /// fonts took 20-60 ms, a hitch in the frame of the switch.
    fn switch_ui(&mut self, path: &str) -> Result<(), String> {
        self.scene = Some(path.to_string());
        let (scene_file, _) = lumel::scene_file::read(path)?;
        let wanted = paths(Some((path, &scene_file)), &self.extra);
        let (size, taken) = (self.state.size, self.state.taken);
        if wanted == self.wanted && self.error.is_none() && stamps(&wanted, &self.ui) == self.stamps {
            self.state = UiState::start(&self.ui);
            (self.state.size, self.state.taken) = (size, taken);
            return Ok(());
        }
        let (ui, done) = match if wanted.is_empty() { Ok(Ui::default()) } else { Ui::read(&wanted) } {
            Ok(ui) => (ui, Ok(())),
            Err(e) => (Ui::default(), Err(e)),
        };
        self.error = done.as_ref().err().and_then(|e| e.lines().next().map(str::to_string));
        self.ui = ui;
        self.ui_info = None;
        self.state = UiState::start(&self.ui);
        (self.state.size, self.state.taken) = (size, taken);
        self.stamps = stamps(&wanted, &self.ui);
        self.wanted = wanted;
        done
    }

    /// What the UI draws on a `size` picture now.
    pub fn frame(&self, size: (usize, usize), values: &Values) -> Frame {
        if self.ui.is_empty() {
            return Frame::default();
        }
        let laid = ui::layout(&self.ui, &self.state, size, values);
        ui::frame(&self.ui, &self.state, &laid)
    }

    /// `panes` fitted into the UI's `view on` panel, if one shows (`ui::view`).
    pub fn fit(&self, panes: Vec<Pane>, size: (usize, usize), values: &Values) -> Vec<Pane> {
        if !self.ui.nodes.iter().any(|n| n.view) {
            return panes;
        }
        let laid = ui::layout(&self.ui, &self.state, size, values);
        ui::view::fit(&panes, ui::view::view_box(&self.ui, &laid), size)
    }

    /// Shows exactly the screens `names`, in order (bottom first), instead of
    /// the ones the files show at the start (`--show`); none given changes nothing.
    pub fn show(&mut self, names: &[String]) -> Result<(), String> {
        if !names.is_empty() {
            let size = self.state.size;
            self.state = UiState::start(&self.ui);
            self.state.stack.clear();
            self.state.focus.iter_mut().for_each(|f| *f = None);
            self.state.size = size;
        }
        for name in names {
            let s = self.ui.screen(name).ok_or_else(|| {
                let all: Vec<&str> = self.ui.screens.iter().map(|&n| self.ui.nodes[n].path.as_str()).collect();
                format!("--show: there is no screen '{name}'. The screens are: {}", all.join(", "))
            })?;
            self.state.show(&self.ui, s);
        }
        Ok(())
    }

    /// Live reload, for the window (which decides when to look): reads the
    /// UI files again (all of them, or `paths` when the scene's list
    /// changed) if one of them or one of their fonts changed since the last
    /// look. The new UI keeps the shown screens, focus, pause and text size
    /// where their names still exist; a broken file keeps the old UI and puts
    /// its first error in [`Session::error`]. True when the UI changed.
    /// A scene reload naming the same files, none changed, reads nothing:
    /// reading the fonts again was a 20-60 ms hitch on every scene save.
    pub fn reload(&mut self, paths: Option<Vec<String>>) -> bool {
        let asked = paths.as_ref().is_some_and(|p| *p != self.wanted);
        if let Some(paths) = paths {
            self.wanted = paths;
        }
        let now = stamps(&self.wanted, &self.ui);
        if !asked && now == self.stamps {
            return false;
        }
        self.stamps = now;
        let paths = self.wanted.clone();
        let ui = if paths.is_empty() { Ok(Ui::default()) } else { Ui::read(&paths) };
        match ui {
            Ok(ui) => {
                let mut state = UiState::start(&ui);
                state.stack =
                    self.state.stack.iter().filter_map(|&s| ui.screen(&self.ui.screen_node(s).path)).collect();
                for (s, focus) in self.state.focus.iter().enumerate() {
                    let found = focus.and_then(|f| ui.find(&self.ui.nodes[f].path));
                    if let (Some(new), Some(f)) = (ui.screen(&self.ui.screen_node(s).path), found) {
                        state.focus[new] = Some(f);
                    }
                }
                (state.paused, state.text_size, state.size, state.taken, state.ui_scale) =
                    (self.state.paused, self.state.text_size, self.state.size, self.state.taken, self.state.ui_scale);
                state.dpi = self.state.dpi;
                (self.ui, self.state, self.error, self.ui_info) = (ui, state, None, None);
                self.stamps = stamps(&self.wanted, &self.ui);
                true
            }
            Err(e) => {
                self.error = e.lines().next().map(str::to_string);
                false
            }
        }
    }

    /// The middle of `path` now, in pixels of a `size` picture (a script's `click PATH`).
    /// `dpi`: the screen's DPI changes to it first (a `ui-dpi` line on the step).
    pub fn middle_of(
        &self,
        path: &str,
        size: (usize, usize),
        dpi: Option<u16>,
        values: &Values,
    ) -> Result<[i16; 2], String> {
        let i = self.ui.find(path).ok_or(format!("click: the UI has no element '{path}'"))?;
        let moved;
        let state = match dpi {
            Some(dpi) => {
                moved = UiState { dpi, ..self.state.clone() };
                &moved
            }
            None => &self.state,
        };
        let laid = ui::layout(&self.ui, state, size, values);
        let [x0, y0, x1, y1] = laid[i].rect;
        Ok([((x0 + x1) / 2) as i16, ((y0 + y1) / 2) as i16])
    }
}

/// When each of the `wanted` UI files and each font file of `ui` last changed (`None`: can't be looked at).
fn stamps(wanted: &[String], ui: &Ui) -> Vec<Option<SystemTime>> {
    let files = wanted.iter().map(PathBuf::from).chain(ui.fonts.iter().map(|f| f.path.clone()));
    // The pictures it read too (images by path; an icon's key at a size is no file and is left out).
    let images = ui.images.keys().into_iter().map(PathBuf::from).filter(|p| p.is_file());
    let vectors = ui.nodes.iter().filter_map(|n| n.vector.as_ref().map(|(path, _)| PathBuf::from(path)));
    let files = files.chain(images).chain(vectors);
    files.map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect()
}

/// The player back at the start of `game`, standing still, its clock going on.
pub fn to_start(player: &mut Player, game: &Game) {
    player.camera = game.start_camera();
    player.paused = false;
    player.set_mode(game.mode());
    player.walker = Walker::default();
    // A camera of the old game may have narrowed them; the new game's sets its own.
    player.pitch_limits = [-MAX_PITCH, MAX_PITCH];
    player.restart_clock();
}

/// Every element as JSON, laid out on a `size` picture: path, kind, rectangle
/// (x, y, width, height in pixels), text after values, shown, focused.
pub fn tree_json(session: &Session, size: (usize, usize), values: &Values) -> String {
    let (ui, state) = (&session.ui, &session.state);
    let laid = ui::layout(ui, state, size, values);
    let focused = state.focused(ui);
    json::array(ui.nodes.iter().zip(&laid).enumerate().map(|(i, (node, at))| {
        let [x0, y0, x1, y1] = at.rect;
        JsonLine::start()
            .str("path", &node.path)
            .str("kind", node.kind.name())
            .raw("rect", &format!("[{x0},{y0},{},{}]", x1 - x0, y1 - y0))
            .opt_str("text", at.text.as_deref())
            .bool("visible", at.visible)
            .bool("focused", focused == Some(i))
            .finish()
    }))
}

/// What differs from a UI `expect` line, `Some(None)` if it holds; `None`
/// for an expect that isn't about the UI.
pub fn differs(expect: &Expect, session: &Session, values: &Values) -> Option<Option<String>> {
    let (ui, state) = (&session.ui, &session.state);
    let find = |path: &str| ui.find(path).ok_or(format!("the UI has no element '{path}'"));
    let laid = || -> Vec<Laid> { ui::layout(ui, state, state.size, values) };
    Some(match expect {
        Expect::Focus(path) => match (find(path), state.focused(ui)) {
            (Err(e), _) => Some(e),
            (Ok(i), Some(f)) if i == f => None,
            (Ok(_), Some(f)) => Some(format!("the focus is on '{}'", ui.nodes[f].path)),
            (Ok(_), None) => Some("nothing has the focus".into()),
        },
        Expect::Visible(path) | Expect::Hidden(path) => match find(path) {
            Err(e) => Some(e),
            Ok(i) => {
                let shown = state.stack.contains(&ui.nodes[i].screen);
                let want = matches!(expect, Expect::Visible(_));
                (shown != want).then(|| format!("'{path}' is {}", if shown { "shown" } else { "hidden" }))
            }
        },
        Expect::Text(path, text) => match find(path) {
            Err(e) => Some(e),
            Ok(i) => match &laid()[i].text {
                Some(now) if now.split_whitespace().eq(text.split_whitespace()) => None,
                Some(now) => Some(format!("'{path}' shows \"{now}\"")),
                None => Some(format!("'{path}' has no text")),
            },
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_ui_file_that_was_broken_comes_in_once_it_is_fixed() {
        let dir = std::env::temp_dir().join(format!("lumel-ui-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.ui"), dir.join("b.ui"));
        std::fs::write(&a, "lumel ui 1\nscreen a\n").unwrap();
        let file = |p: &PathBuf| p.to_str().unwrap().to_string();
        let mut session = Session::new(&[file(&a)], &[], None, World::Demo, (1280, 720)).unwrap();
        // The scene now names b.ui too, which is broken.
        std::fs::write(&b, "lumel ui 1\nscreen b\n  wobble 3\n").unwrap();
        assert!(!session.reload(Some(vec![file(&a), file(&b)])));
        assert!(session.error.is_some(), "the title says why");
        assert!(!session.reload(None), "nothing changed since");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&b, "lumel ui 1\nscreen b\n").unwrap();
        let reloaded = session.reload(None);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(reloaded && session.ui.screen("b").is_some() && session.error.is_none(), "fixed: b.ui runs");
    }

    #[test]
    fn a_switch_to_the_same_unchanged_ui_starts_it_again_without_reading_it() {
        let dir = std::env::temp_dir().join(format!("lumel-ui-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (scene, ui) = (dir.join("a.scene"), dir.join("hud.ui"));
        std::fs::write(&scene, "lumel scene 1\nui hud.ui\n").unwrap();
        std::fs::write(&ui, "lumel ui 1\nscreen hud\n  shown\nscreen menu\n").unwrap();
        let path = scene.to_str().unwrap().to_string();
        let mut session = Session::new(&[], &[], Some(&path), World::Demo, (1280, 720)).unwrap();
        session.switch_ui(&path).unwrap();
        let read = session.ui.nodes.as_ptr();
        let menu = session.ui.screen("menu").unwrap();
        session.state.stack.push(menu);
        session.switch_ui(&path).unwrap();
        assert_eq!(session.ui.nodes.as_ptr(), read, "a restart keeps the UI as read");
        assert!(!session.state.stack.contains(&menu), "but starts it again: only the shown screens");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&ui, "lumel ui 1\nscreen hud\n  shown\nscreen pause\n").unwrap();
        session.switch_ui(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(session.ui.screen("pause").is_some(), "a changed file is read again");
    }

    #[test]
    fn a_switch_reads_the_ui_again_when_only_one_of_its_pictures_changed() {
        let dir = std::env::temp_dir().join(format!("lumel-ui-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (scene, ui, png) = (dir.join("a.scene"), dir.join("hud.ui"), dir.join("logo.png"));
        std::fs::write(&scene, "lumel scene 1\nui hud.ui\n").unwrap();
        std::fs::write(&ui, "lumel ui 1\nscreen hud\n  shown\n  image hud/logo\n    file logo.png\n").unwrap();
        lumel::png::save(png.to_str().unwrap(), 2, 2, &[0xff0000; 4]).unwrap();
        let path = scene.to_str().unwrap().to_string();
        let mut session = Session::new(&[], &[], Some(&path), World::Demo, (1280, 720)).unwrap();
        session.switch_ui(&path).unwrap();
        let read = session.ui.nodes.as_ptr();
        session.switch_ui(&path).unwrap();
        assert_eq!(session.ui.nodes.as_ptr(), read, "nothing changed: kept");
        std::thread::sleep(std::time::Duration::from_millis(20));
        lumel::png::save(png.to_str().unwrap(), 2, 2, &[0x00ff00; 4]).unwrap();
        session.switch_ui(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_ne!(session.ui.nodes.as_ptr(), read, "a saved picture reads the UI again");
    }

    #[test]
    fn a_scene_reload_naming_the_same_unchanged_ui_reads_nothing() {
        let dir = std::env::temp_dir().join(format!("lumel-ui-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ui = dir.join("hud.ui");
        std::fs::write(&ui, "lumel ui 1\nscreen hud\n  shown\n").unwrap();
        let paths = vec![ui.to_str().unwrap().to_string()];
        let mut session = Session::new(&paths, &[], None, World::Demo, (1280, 720)).unwrap();
        let read = session.ui.nodes.as_ptr();
        assert!(!session.reload(Some(paths.clone())), "nothing changed");
        assert_eq!(session.ui.nodes.as_ptr(), read, "and nothing was read");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&ui, "lumel ui 1\nscreen hud\n  shown\nscreen map\n").unwrap();
        let changed = session.reload(Some(paths));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(changed && session.ui.screen("map").is_some(), "a saved file comes in");
    }

    #[test]
    fn a_camera_scenes_look_limits_go_with_it() {
        let orbit = "lumel scene 1\ncamera o\n  mode orbit\n  pitch -20 -30 -10\n";
        let game = |text| Game::from_scene_file(&lumel::scene_file::parse(text).0, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(game("lumel scene 1\n").start_camera(), 0.0, false);
        game(orbit).start(&mut player);
        assert_ne!(player.pitch_limits, [-MAX_PITCH, MAX_PITCH], "the orbit narrowed them");
        to_start(&mut player, &game("lumel scene 1\n"));
        assert_eq!(player.pitch_limits, [-MAX_PITCH, MAX_PITCH], "a scene without cameras looks as before");
    }

    #[test]
    fn only_an_input_ui_screen_takes_the_mouses_turns() {
        let dir = std::env::temp_dir().join(format!("lumel-ui-turns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let takes = |input: &str| {
            let file = dir.join(format!("{input}.ui"));
            std::fs::write(&file, format!("lumel ui 1\nscreen m\n  input {input}\n  shown\n")).unwrap();
            let session = Session::new(&[file.to_str().unwrap().to_string()], &[], None, World::Demo, (1280, 720));
            let session = session.unwrap();
            session.state.takes_turns(&session.ui)
        };
        let (ui, both, game) = (takes("ui"), takes("both"), takes("game"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ui && !both && !game, "ui {ui}, both {both}, game {game}");
        let none = Session::none();
        assert!(!none.state.takes_turns(&none.ui));
    }
}
