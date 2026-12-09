//! The studio: Lumel's editor, drawn by Lumel's own UI from `.ui` files
//! (`scenes/studio/`), around a live view of the scene being edited. This
//! module is only the editor's glue: which scene is open (`doc`), what the
//! panels list (`scene_rows`, `scene_props`, `rows`), handing that to the UI as named values
//! (`publish`), doing what the UI asks (`act`, `drag`, `menus`, `typing`),
//! the view camera and picking (`look`), the marks drawn over the view
//! (`marks`), the move, rotate and scale handles (`handles`, `handle_drag`,
//! `handle_marks`), the ground grid (`grid`), the person's own settings
//! (`prefs`), drawing a frame (`draw`), run files (`run`, `expect`) and the
//! window (`window`). Every look and layout decision lives in the `.ui` files and
//! their one token file (`scenes/studio/tokens.ui`), made of the same UI
//! building blocks games use: a theme is a one-file change.
//!
//! Modes: editing (the world stands still at its start; edits rebuild it
//! from the file at once) and playing (the scene's game runs from a fresh
//! start: scripts, physics, tracks). Stop throws the played world away and
//! builds it again from the file, so the scene is exactly as it was edited.
//! Pause and step exist only while playing.
//!
//! # How to change the studio
//!
//! Looks and layout: edit `scenes/studio/*.ui` (`lumel help ui`), then
//! `lumel shot out.png --edit scenes/lights.scene` and look. A new value
//! for the UI: `publish.rs`. A new button: a `press set value NAME ARG`
//! line in the `.ui`, and its NAME in `act.rs`. Test it with a run file
//! (`run.rs`; `scenes/studio/studio-run.txt` shows every line).

pub mod act;
pub mod doc;
pub mod dock;
pub mod drag;
pub mod draw;
pub mod expect;
pub mod files;
pub mod files_act;
pub mod grid;
pub mod handle_drag;
pub mod handle_marks;
pub mod handles;
pub mod headless;
pub mod input;
pub mod look;
pub mod marks;
pub mod menus;
pub mod panes;
pub mod prefs;
pub mod publish;
pub mod rows;
pub mod run;
pub mod scene_props;
pub mod scene_rows;
pub mod thumbs;
pub mod tree_act;
pub mod typing;
#[cfg(windows)]
pub mod window;

use doc::Doc;
use input::Input;
use lumel::camera::Camera;
use lumel::control::Player;
use lumel::game::Game;
use lumel::render::RenderSettings;
use lumel::scene_file::SceneFileTextures;
use lumel::ui::{Ui, UiState};
use prefs::Prefs;
use std::path::Path;

/// The studio's UI, found from the folder lumel runs in.
pub const UI_FILE: &str = "scenes/studio/studio.ui";

/// The output panel keeps this many lines.
const OUTPUT_LINES: usize = 200;

/// A line of the output panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// error, warning or info.
    pub kind: &'static str,
    pub text: String,
}

/// The game while Play runs it.
pub struct Playing {
    pub player: Player,
    pub paused: bool,
    /// Steps it has run.
    pub steps: u64,
    /// Script lines already sent to the output.
    seen: (usize, usize),
}

pub struct Studio {
    pub doc: Doc,
    /// The world drawn in the view: the file's start while editing, the running game while playing.
    pub game: Game,
    textures: SceneFileTextures,
    /// What each object wears (its `texture` and `tile` lines) when `textures` was loaded.
    wears: Vec<String>,
    /// The view camera while editing.
    pub camera: Camera,
    pub playing: Option<Playing>,
    /// Selected objects by name, in the order they were picked.
    pub selected: Vec<String>,
    /// Parents whose children the tree hides.
    pub folded: Vec<String>,
    /// The find field's text: the tree shows matching objects.
    pub filter: String,
    pub ui: Ui,
    pub state: UiState,
    /// Holds the UI's named values (an empty world; the UI reads values from a game).
    store: Game,
    store_player: Player,
    pub prefs: Prefs,
    pub output: Vec<Line>,
    /// What the view draws (lit, shadow, objects, depth, normals).
    pub settings: RenderSettings,
    /// The last frame's time in milliseconds, measured by whoever draws.
    pub frame_ms: f32,
    /// What was last handed to the UI, to hand over only what changed.
    published: publish::Seen,
    /// The Scene tree's rows (all of them; the window shows some).
    pub tree: Vec<scene_rows::SceneRow>,
    /// The Scene tree's selected row when it is not an object (`env`, `track sweep`...).
    pub setting: Option<String>,
    /// The tree's first row in sight: row K on screen is `tree[tree_first + K - 1]`.
    pub tree_first: usize,
    pub props: Vec<rows::PropRow>,
    /// Field texts typed since the field took the focus, by value name.
    typed: Vec<typing::Typed>,
    /// The field that had the focus last step.
    focused: Option<usize>,
    /// A drag under way: what is dragged and its value when it began.
    drag: Option<drag::Drag>,
    /// The handles shown on the selection (W, E, R), and whether they follow the object's own axes.
    pub tool: handles::Tool,
    pub local: bool,
    /// A handle being dragged.
    handle_drag: Option<handle_drag::HandleDrag>,
    /// A panel being dragged by its tab.
    tab_drag: Option<panes::TabDrag>,
    /// The right button went down over the view: the mouse turns the camera until it goes up.
    flying: bool,
    /// The file's version when closing warned about unsaved edits.
    close_warned: Option<u64>,
    /// The Files panel: the scene folder's files, the filters, previews.
    pub files: files_act::FilesPane,
    /// What the separate play window gave the game since the last step (`separate()`).
    pub play_input: Option<lumel::control::Input>,
    pub size: (usize, usize),
    /// The last layout and what it was laid out with (`laid()`).
    laid_last: std::cell::RefCell<Option<panes::LaidWith>>,
}

impl Studio {
    /// Opens the scene at `path` in the studio, with the UI at `ui_file`, on a `size` picture.
    pub fn open(path: &str, ui_file: &str, size: (usize, usize), prefs: Prefs) -> Result<Studio, String> {
        let (doc, problems) = Doc::open(path)?;
        let textures = SceneFileTextures::load(&doc.file, &doc.dir);
        let game = Game::from_scene_file_with(&doc.file, &doc.dir, &textures).map_err(|e| format!("{path} {e}"))?;
        let ui = Ui::read(&ui_files(ui_file))?;
        let mut state = UiState::start(&ui);
        state.size = size;
        // Nothing has the keys until something is clicked (the studio's shortcuts work at once).
        state.focus.iter_mut().for_each(|f| *f = None);
        let empty = lumel::scene_file::parse("lumel scene 1\n").0;
        let store = Game::from_scene_file(&empty, Path::new(".")).map_err(|e| format!("studio values: {e}"))?;
        let camera = prefs.view(doc.file.start_camera());
        let files = files_act::FilesPane::new(&doc.dir, ui_file);
        let mut studio = Studio {
            doc,
            game,
            textures,
            wears: Vec::new(),
            camera,
            playing: None,
            selected: Vec::new(),
            folded: Vec::new(),
            filter: String::new(),
            ui,
            state,
            store,
            store_player: Player::new(empty.start_camera(), 0.0, false),
            prefs,
            output: Vec::new(),
            settings: RenderSettings::default(),
            frame_ms: 0.0,
            published: publish::Seen::default(),
            tree: Vec::new(),
            setting: None,
            tree_first: 0,
            props: Vec::new(),
            typed: Vec::new(),
            focused: None,
            drag: None,
            tool: handles::Tool::Move,
            local: false,
            handle_drag: None,
            tab_drag: None,
            flying: false,
            close_warned: None,
            files,
            play_input: None,
            size,
            laid_last: Default::default(),
        };
        let name = studio.doc.path.clone();
        let (errors, warnings) = (0, problems.iter().filter(|p| !p.error).count());
        let objects = studio.doc.file.objects.len();
        studio.say("info", format!("{name}: {errors} errors, {warnings} warnings in {objects} objects"));
        for p in problems.iter().filter(|p| !p.error) {
            studio.say("warning", format!("line {}: {} ({})", p.line, p.what, p.fix));
        }
        studio.wears = wears(&studio.doc.file);
        grid::add(studio.game.scene_mut());
        studio.prefs.scene = Some(name);
        studio.fit_dock();
        studio.publish();
        Ok(studio)
    }

    /// Adds a line to the output panel.
    pub fn say(&mut self, kind: &'static str, text: String) {
        self.output.push(Line { kind, text });
        if self.output.len() > OUTPUT_LINES {
            self.output.remove(0);
        }
    }

    /// Builds the drawn world again from the file (after an edit, undo or Stop),
    /// with its images as the file now names and tiles them (any change: an edit, undo or redo).
    pub fn rebuild(&mut self) {
        self.rebuild_with(self.playing.is_none());
    }

    /// [`Studio::rebuild`], with the ground grid or without it (a world about to play).
    fn rebuild_with(&mut self, grid: bool) {
        let wears = wears(&self.doc.file);
        if wears != self.wears {
            self.textures = SceneFileTextures::load_keeping(&self.doc.file, &self.doc.dir, &self.textures);
            self.wears = wears;
        }
        match Game::from_scene_file_with(&self.doc.file, &self.doc.dir, &self.textures) {
            Ok(game) => self.game = game,
            Err(e) => self.say("error", e),
        }
        if grid {
            grid::add(self.game.scene_mut());
        }
        self.selected.retain(|n| self.doc.file.objects.iter().any(|o| &o.name == n));
    }

    /// One fixed step (1/60 s): the studio's keys, the view camera, the UI, then the game if it plays.
    pub fn step(&mut self, input: &Input) {
        if let Some(size) = input.resize {
            self.size = (size.0.max(1), size.1.max(1));
        }
        let typing = self.field_focused();
        for &key in &input.keys {
            if !(typing && key.plain_letter()) {
                self.key(key, typing);
            }
        }
        self.publish_values();
        if input.click {
            self.menu_at(input);
        }
        let menus_before = self.open_menus();
        let stepped = self.step_ui(input, typing);
        if input.click {
            self.click_away(&menus_before);
        }
        self.react(&stepped, input);
        self.drag_handle(input);
        look::fly(self, input, typing);
        self.step_game(input, typing);
        self.files_step();
        self.publish();
    }

    /// The game plays in a window of its own, beside the studio.
    pub fn separate(&self) -> bool {
        self.playing.is_some() && self.prefs.play_in == prefs::PlayIn::Separate
    }

    /// Whether a text field has the keys now.
    pub fn field_focused(&self) -> bool {
        self.state.focused(&self.ui).is_some_and(|f| self.ui.nodes[f].edit.is_some())
    }

    /// The UI's step with this step's mouse and typing.
    fn step_ui(&mut self, input: &Input, typing: bool) -> lumel::ui::Stepped {
        use lumel::control::UiKey;
        let mut ui_input = lumel::control::Input::default();
        // A click where the mouse already rests still lands on what is under it.
        let pressing = input.click || input.release || input.right_down;
        ui_input.pointer = if pressing { input.pointer.or(self.state.pointer) } else { input.pointer };
        ui_input.wheel = input.wheel;
        ui_input.resize = input.resize.map(|(w, h)| [w.min(u16::MAX as usize) as u16, h.min(u16::MAX as usize) as u16]);
        let presses =
            [(input.click, UiKey::Click), (input.release, UiKey::Release), (input.right_down, UiKey::RightClick)];
        for (on, key) in presses {
            if on {
                ui_input = ui_input.press_ui(key);
            }
        }
        // A field moves its caret and submits with these keys itself (`typed`).
        for key in input.keys.iter().filter_map(|k| k.ui_key()).filter(|_| !typing) {
            ui_input = ui_input.press_ui(key);
        }
        self.state.typed = if typing { input.typed.clone() } else { String::new() };
        let mut settings = RenderSettings::default();
        lumel::ui::advance(&self.ui, &mut self.state, &mut self.store_player, &mut self.store, &ui_input, &mut settings)
    }

    /// The game's step while it plays and isn't paused.
    fn step_game(&mut self, input: &Input, typing: bool) {
        let Some(play) = &mut self.playing else { return };
        if play.paused {
            return;
        }
        // In a separate window the game takes that window's keys and mouse; the studio keeps its own.
        let game_input = match self.prefs.play_in == prefs::PlayIn::Separate {
            true => self.play_input.take().unwrap_or_default(),
            false => look::game_input(input, typing, self.flying, self.game.mouse().sensitivity),
        };
        let mut settings = self.settings;
        lumel::game::advance(&mut play.player, &mut self.game, &game_input, &mut settings);
        play.steps += 1;
        self.collect_script_lines();
    }

    /// New script prints and errors go to the output.
    fn collect_script_lines(&mut self) {
        let Some(play) = &mut self.playing else { return };
        let lines = self.game.script_lines();
        // (Both lists stop growing at 1000 lines; a run that long shows no more of them here.)
        if (lines.log.len(), lines.errors.len()) == play.seen {
            return;
        }
        let (seen_log, seen_err) = play.seen;
        let log: Vec<String> = lines.log.iter().skip(seen_log).cloned().collect();
        let errors: Vec<String> = lines.errors.iter().skip(seen_err).cloned().collect();
        play.seen = (lines.log.len(), lines.errors.len());
        for l in log {
            self.say("info", l);
        }
        for e in errors {
            self.say("error", e);
        }
    }
}

/// The studio's UI files: `main` first, then every other `.ui` file in its folder by name (each
/// panel is a file of its own, so a new panel is a new file there).
pub fn ui_files(main: &str) -> Vec<String> {
    let mut files = vec![main.to_string()];
    let dir = Path::new(main).parent().unwrap_or(Path::new("."));
    let mut others: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "ui") && p.file_name() != Path::new(main).file_name())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    others.sort();
    files.extend(others);
    files
}

/// Each object's `texture` and `tile` lines: the images need loading again when these change.
fn wears(file: &lumel::scene_file::SceneFile) -> Vec<String> {
    let line = |o: &lumel::scene_file::SceneFileObject| {
        let lines = o.properties.iter().filter(|p| matches!(p.value.keyword(), "texture" | "tile"));
        lines.map(|p| lumel::scene_file::property_text(&p.value)).collect::<Vec<_>>().join(";")
    };
    file.objects.iter().map(line).collect()
}

#[cfg(test)]
mod tests;
