//! Turning UI files into a running [`Ui`]: one list of nodes across every
//! file (each with its looks resolved: inherited font, size and text color,
//! defaults filled in), the fonts they declare, and the checks that need the
//! disk or several files at once (font and image files, scenes that actions
//! load, screens named across files). Also the fingerprint recordings store
//! for a scene with UI files.

use super::look::Look;
use super::parse::{has_screen, named_screen};
use super::text_adapter::Font;
use super::{Action, Align, Anchor, Direction, InputMode, Kind, Problem, Prop, Side, UiFile};
use crate::scene_file::SceneFile;
use std::path::{Path, PathBuf};

/// Text size when nothing sets one, in pixels at 1920x1080.
pub const DEFAULT_SIZE: f32 = 32.0;
/// A scroll bar's color when `scrollbar` sets none: light, see-through.
pub const SCROLLBAR: [f32; 4] = [1.0, 1.0, 1.0, 0.3];
/// A button's padding when it sets none: top, right, bottom, left.
pub const BUTTON_PADDING: [f32; 4] = [12.0, 24.0, 12.0, 24.0];

/// Every screen of a game's UI files, ready to lay out, step and draw.
#[derive(Clone, Debug, Default)]
pub struct Ui {
    /// Every element of every file, in file order (a parent before its children).
    pub nodes: Vec<Node>,
    /// The node of each screen, by screen number.
    pub screens: Vec<usize>,
    pub fonts: Vec<Font>,
    /// The files, as given.
    pub files: Vec<String>,
    /// Every file's `sound` lines, with the file's place in `files`.
    pub sounds: Vec<(usize, crate::audio::CueLine)>,
    /// Text laid out so far: a label lays out once per change, not per frame.
    pub blocks: super::text_adapter::Blocks,
    /// Every image of the files and every icon drawn, packed in one texture (`images.rs`).
    pub images: super::images::Images,
    /// Each moving element's look as last worked out (`live.rs`).
    pub looks: super::live::Looks,
}

/// One element, its looks resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub path: String,
    /// Its screen's number.
    pub screen: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub anchor: (Anchor, f32, f32),
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// `min-width` and `min-height` (0 without).
    pub min: [f32; 2],
    /// `share whole`: growing children split the whole length.
    pub share_whole: bool,
    pub scale: super::Scale,
    /// `width N%` and `height N%`: of the parent's inside.
    pub percent: [Option<f32>; 2],
    /// Shown only while the picture is this many pixels wide (MIN, MAX).
    pub show_width: Option<[f32; 2]>,
    pub input: InputMode,
    pub pause: bool,
    pub shown: bool,
    /// What Escape does, in order (empty: the default, if it takes keys).
    pub back: Vec<Action>,
    pub layout: Direction,
    pub padding: [f32; 4],
    pub gap: f32,
    pub align: Option<Align>,
    pub grow: f32,
    pub color: Option<[f32; 4]>,
    pub focus_color: Option<[f32; 4]>,
    /// A field's hint colour (`hint-color`).
    pub hint_color: Option<[f32; 4]>,
    /// `hint-font`: the hint's font, if not its own.
    pub hint_font: Option<usize>,
    pub text_color: Option<[f32; 4]>,
    /// Index into [`Ui::fonts`].
    pub font: Option<usize>,
    pub size: f32,
    pub label: Option<String>,
    pub press: Vec<Action>,
    pub neighbours: [Option<usize>; 4],
    pub press_sound: Option<String>,
    pub focus_sound: Option<String>,
    /// Corners, borders, shadows, gradient, opacity, clip and image lines.
    pub look: Look,
    /// An image's picture in [`Ui::images`] (x, y, width, height), if its file reads.
    pub picture: Option<[u32; 4]>,
    /// An image whose file is an SVG icon: its path (the atlas key) and the icon, drawn at its size.
    pub vector: Option<(String, std::sync::Arc<super::svg::Icon>)>,
    /// A live `file {thumb}` line's PNG now (from where lumel runs, or absolute), read when drawn.
    pub live_file: Option<String>,
    /// The folder of the file with a live `file` line: its relative paths start there.
    pub file_dir: Option<std::path::PathBuf>,
    /// Text lines: room per line and after each letter (inherited), wrapping, most lines, `...`.
    pub line_height: Option<f32>,
    pub letter_spacing: f32,
    pub wrap: bool,
    pub max_lines: Option<u32>,
    pub ellipsis: bool,
    /// `selected on` and `disabled on` (live lines may change them).
    pub selected: bool,
    pub disabled: bool,
    /// State lines (`hover color ...`), live lines (`width {bar}`), its
    /// `transition`, its `on` lines, and a screen's `layer` (`live.rs`).
    pub when: Vec<(super::live::State, Prop)>,
    pub live: Vec<Prop>,
    pub transition: Option<(f32, crate::control::object_value::Ease)>,
    pub on: Vec<(super::live::Event, Action)>,
    pub layer: f32,
    /// `scroll on` and the scroll bar's color.
    pub scroll: bool,
    /// `focusable on`: keys and the mouse focus it as a button.
    pub focusable: bool,
    pub scrollbar: [f32; 4],
    /// A screen's `pin`: the scene object and the offset in metres.
    pub pin: Option<(String, [f32; 3])>,
    /// A panel's `repeat`: the list value and how many rows; a row's first
    /// element: the list and its number from 1 (`repeat.rs`).
    pub repeat: Option<(String, u16)>,
    /// A repeat's `window`: the rows it stands for and each row's height.
    pub window: Option<[f32; 2]>,
    pub row: Option<(String, usize)>,
    /// A text field's value name (`edit`).
    pub edit: Option<String>,
    /// `hidden on`: not shown, no room taken (live lines may switch it).
    pub hidden: bool,
    /// `view on`: the game's picture draws into its box (`view.rs`).
    pub view: bool,
    /// `tip "TEXT"`: what `{tip}` says while the mouse rests on it (`tips.rs`).
    pub tip: Option<String>,
    /// Steps the mouse rests on it before its tip shows (`tip-delay`; default `tips::DELAY`).
    pub tip_delay: u32,
    /// Steps a second click may come after the first to make a double click
    /// (`double-click`; default `live::DOUBLE_STEPS`).
    pub double_click: u64,
    /// Its UI file's place in [`Ui::files`] (its cue names are that file's).
    pub file: usize,
    /// The folder of its UI file (scenes and images are found from it).
    pub dir: PathBuf,
}

impl Ui {
    /// No screens at all: a game without UI files.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Reads the UI files at `paths` (each with its problems); `Err` with every
    /// error, one line each, if one can't be read or has errors.
    pub fn read(paths: &[String]) -> Result<Ui, String> {
        let mut files = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            let (file, problems) = super::read(path)?;
            errors.extend(problems.iter().filter(|p| p.error).map(|p| format!("{path} {p}")));
            files.push((path.clone(), file));
        }
        errors.extend(across(&files).into_iter().map(|(i, p)| format!("{} {p}", files[i].0)));
        if !errors.is_empty() {
            return Err(format!("{}\n(`lumel check FILE.ui` lists them as JSON)", errors.join("\n")));
        }
        Ok(Ui::build(&files))
    }

    /// The UI of `files` (each without errors), as given with their paths.
    pub fn build(files: &[(String, UiFile)]) -> Ui {
        let mut ui = Ui { files: files.iter().map(|(p, _)| p.clone()).collect(), ..Ui::default() };
        for (number, (path, file)) in files.iter().enumerate() {
            let styled = super::styles::expanded(file);
            let file = &*super::repeat::expand(&styled);
            let dir = super::dir(path).to_path_buf();
            ui.sounds.extend(file.sounds.iter().map(|c| (number, c.value.clone())));
            let first_font = ui.fonts.len();
            for f in &file.fonts {
                ui.fonts.push(Font::load(&f.value.name, dir.join(&f.value.path)));
            }
            let first = ui.nodes.len();
            for e in &file.elements {
                let parent =
                    e.parent().and_then(|p| ui.nodes[first..].iter().position(|n| n.path == p)).map(|i| i + first);
                let screen = match parent {
                    Some(p) => ui.nodes[p].screen,
                    None => ui.screens.len(),
                };
                let get = |pick: &dyn Fn(&Prop) -> Option<f32>| e.props.iter().find_map(|p| pick(&p.value));
                let inherit =
                    |from: Option<&Node>, own: Option<Option<usize>>| own.flatten().or(from.and_then(|n| n.font));
                let up = parent.map(|p| &ui.nodes[p]);
                let font_name = e.get(|p| if let Prop::Font(f) = p { Some(f.clone()) } else { None });
                let named =
                    |name: String| ui.fonts[first_font..].iter().position(|f| f.name == name).map(|i| i + first_font);
                let font = font_name.map(named);
                let hint_font =
                    e.get(|p| if let Prop::HintFont(f) = p { Some(f.clone()) } else { None }).and_then(named);
                let node = Node {
                    kind: e.kind,
                    path: e.path.clone(),
                    screen,
                    parent,
                    children: Vec::new(),
                    anchor: e
                        .get(|p| if let Prop::Anchor { point, x, y } = p { Some((*point, *x, *y)) } else { None })
                        .unwrap_or((Anchor::Center, 0.0, 0.0)),
                    width: get(&|p| if let Prop::Width(v) = p { Some(*v) } else { None }),
                    height: get(&|p| if let Prop::Height(v) = p { Some(*v) } else { None }),
                    min: [
                        get(&|p| if let Prop::MinWidth(v) = p { Some(*v) } else { None }).unwrap_or(0.0),
                        get(&|p| if let Prop::MinHeight(v) = p { Some(*v) } else { None }).unwrap_or(0.0),
                    ],
                    share_whole: e.get(|p| if let Prop::ShareWhole(w) = p { Some(*w) } else { None }).unwrap_or(false),
                    scale: e
                        .get(|p| if let Prop::Scale(s) = p { Some(*s) } else { None })
                        .unwrap_or(super::Scale::Height),
                    percent: [0, 1].map(|axis| {
                        e.get(|p| if let Prop::Percent(a, v) = p { (*a == axis).then_some(*v) } else { None })
                    }),
                    show_width: e.get(|p| if let Prop::ShowWidth(r) = p { Some(*r) } else { None }),
                    input: e.get(|p| if let Prop::Input(i) = p { Some(*i) } else { None }).unwrap_or(InputMode::Game),
                    pause: e.get(|p| if let Prop::Pause(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    shown: e.get(|p| matches!(p, Prop::Shown).then_some(())).is_some(),
                    back: e
                        .props
                        .iter()
                        .filter_map(|p| if let Prop::Back(a) = &p.value { Some(a.clone()) } else { None })
                        .collect(),
                    layout: e
                        .get(|p| if let Prop::Layout(d) = p { Some(*d) } else { None })
                        .unwrap_or(Direction::Column),
                    padding: e
                        .get(|p| if let Prop::Padding(v) = p { Some(*v) } else { None })
                        .unwrap_or(if e.kind == Kind::Button { BUTTON_PADDING } else { [0.0; 4] }),
                    gap: get(&|p| if let Prop::Gap(v) = p { Some(*v) } else { None }).unwrap_or(0.0),
                    align: e.get(|p| if let Prop::Align(a) = p { Some(*a) } else { None }),
                    grow: get(&|p| if let Prop::Grow(v) = p { Some(*v) } else { None }).unwrap_or(0.0),
                    color: e.get(|p| if let Prop::Color(c) = p { Some(*c) } else { None }),
                    focus_color: e.get(|p| if let Prop::FocusColor(c) = p { Some(*c) } else { None }),
                    hint_color: e.get(|p| if let Prop::HintColor(c) = p { Some(*c) } else { None }),
                    hint_font,
                    text_color: e
                        .get(|p| if let Prop::TextColor(c) = p { Some(*c) } else { None })
                        .or(up.and_then(|n| n.text_color)),
                    font: inherit(up, font),
                    size: get(&|p| if let Prop::Size(v) = p { Some(*v) } else { None })
                        .or(up.map(|n| n.size))
                        .unwrap_or(DEFAULT_SIZE),
                    label: e.get(|p| if let Prop::Label(l) = p { Some(super::props::characters(l)) } else { None }),
                    press: e
                        .props
                        .iter()
                        .filter_map(|p| if let Prop::Press(a) = &p.value { Some(a.clone()) } else { None })
                        .collect(),
                    neighbours: [None; 4],
                    press_sound: e.get(|p| if let Prop::PressSound(c) = p { Some(c.clone()) } else { None }),
                    focus_sound: e.get(|p| if let Prop::FocusSound(c) = p { Some(c.clone()) } else { None }),
                    picture: e
                        .get(|p| if let Prop::File(f) = p { Some(f.clone()) } else { None })
                        .filter(|f| !is_svg(f))
                        .and_then(|f| {
                            let full = dir.join(&f);
                            ui.images.place(&full.to_string_lossy(), || super::images::read_png(&full))
                        }),
                    vector: e
                        .get(|p| if let Prop::File(f) = p { Some(f.clone()) } else { None })
                        .filter(|f| is_svg(f))
                        .and_then(|f| {
                            let full = dir.join(&f);
                            let text = crate::assets::read_to_string(&full).ok()?;
                            let icon = super::svg::read(&text).ok()?;
                            Some((full.to_string_lossy().into_owned(), std::sync::Arc::new(icon)))
                        }),
                    live_file: None,
                    file_dir: e.get(|p| matches!(p, Prop::Live("file", _)).then(|| dir.to_path_buf())),
                    look: e.props.iter().fold(Look::default(), |mut look, p| {
                        look.apply(&p.value);
                        look
                    }),
                    line_height: get(&|p| if let Prop::LineHeight(v) = p { Some(*v) } else { None })
                        .or(up.and_then(|n| n.line_height)),
                    letter_spacing: get(&|p| if let Prop::LetterSpacing(v) = p { Some(*v) } else { None })
                        .or(up.map(|n| n.letter_spacing))
                        .unwrap_or(0.0),
                    wrap: e.get(|p| if let Prop::Wrap(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    max_lines: get(&|p| if let Prop::MaxLines(v) = p { Some(*v) } else { None }).map(|v| v as u32),
                    ellipsis: e.get(|p| if let Prop::Ellipsis(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    selected: e.get(|p| if let Prop::Selected(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    disabled: e.get(|p| if let Prop::Disabled(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    when: e
                        .props
                        .iter()
                        .filter_map(|p| if let Prop::When(s, l) = &p.value { Some((*s, (**l).clone())) } else { None })
                        .collect(),
                    live: e
                        .props
                        .iter()
                        .filter(|p| matches!(p.value, Prop::Live(..)))
                        .map(|p| p.value.clone())
                        .collect(),
                    transition: e.get(|p| if let Prop::Transition(s, ease) = p { Some((*s, *ease)) } else { None }),
                    on: e
                        .props
                        .iter()
                        .filter_map(|p| if let Prop::On(ev, a) = &p.value { Some((*ev, a.clone())) } else { None })
                        .collect(),
                    layer: get(&|p| if let Prop::Layer(v) = p { Some(*v) } else { None }).unwrap_or(0.0),
                    pin: e.get(|p| if let Prop::Pin(n, o) = p { Some((n.clone(), *o)) } else { None }),
                    repeat: e.get(|p| if let Prop::Repeat(n, k) = p { Some((n.clone(), *k)) } else { None }),
                    // A live `window {rows} 32` is a window too: its row height is known now.
                    window: e.get(|p| match p {
                        Prop::Window(w) => Some(*w),
                        Prop::Live("window", args) => Some([0.0, args.get(1)?.parse().ok()?]),
                        _ => None,
                    }),
                    row: super::repeat::row_of(up.and_then(|n| n.repeat.as_ref()), &e.path),
                    edit: e.get(|p| if let Prop::Edit(n) = p { Some(n.clone()) } else { None }),
                    hidden: e.get(|p| if let Prop::Hidden(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    view: e.get(|p| if let Prop::View(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    tip: e.get(|p| if let Prop::Tip(t) = p { Some(super::props::characters(t)) } else { None }),
                    tip_delay: e
                        .get(|p| if let Prop::TipDelay(s) = p { Some(steps(*s) as u32) } else { None })
                        .unwrap_or(super::tips::DELAY),
                    double_click: e
                        .get(|p| if let Prop::DoubleClick(s) = p { Some(steps(*s)) } else { None })
                        .unwrap_or(super::live::DOUBLE_STEPS),
                    scroll: e.get(|p| if let Prop::Scroll(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    focusable: e.get(|p| if let Prop::Focusable(on) = p { Some(*on) } else { None }).unwrap_or(false),
                    scrollbar: e.get(|p| if let Prop::Scrollbar(c) = p { Some(*c) } else { None }).unwrap_or(SCROLLBAR),
                    file: number,
                    dir: dir.clone(),
                };
                let index = ui.nodes.len();
                if let Some(p) = parent {
                    ui.nodes[p].children.push(index);
                } else {
                    ui.screens.push(ui.nodes.len());
                }
                ui.nodes.push(node);
            }
            for (k, e) in file.elements.iter().enumerate() {
                for p in &e.props {
                    if let Prop::Neighbour(side, name) = &p.value {
                        // Only a button of the same screen (check says so of any other).
                        let target = super::parse::find(file, e.screen(), name)
                            .filter(|t| t.screen() == e.screen() && t.kind == Kind::Button)
                            .and_then(|t| file.elements.iter().position(|o| o.path == t.path));
                        ui.nodes[first + k].neighbours[*side as usize] = target.map(|t| t + first);
                    }
                }
            }
        }
        ui
    }

    /// The screen called `name`, by number.
    pub fn screen(&self, name: &str) -> Option<usize> {
        self.screens.iter().position(|&n| self.nodes[n].path == name)
    }

    /// The node at `path`.
    pub fn find(&self, path: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.path == path)
    }

    /// The buttons and `focusable` elements of screen `screen`, in file order.
    pub fn buttons(&self, screen: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.nodes.len()).filter(move |&i| {
            let node = &self.nodes[i];
            node.screen == screen && (node.kind == Kind::Button || node.focusable)
        })
    }

    /// The node of screen number `screen`.
    pub fn screen_node(&self, screen: usize) -> &Node {
        &self.nodes[self.screens[screen]]
    }

    /// Where focus goes from `from` towards `side` by its neighbour line, if it has one.
    pub fn neighbour(&self, from: usize, side: Side) -> Option<usize> {
        self.nodes[from].neighbours[side as usize]
    }
}

/// Errors across the UI files of one game (each with the file's place in
/// `files`): two screens with one name, and actions naming a screen no file
/// has. (Inside one file, such a name is only an `unknown_screen` warning.)
pub fn across(files: &[(String, UiFile)]) -> Vec<(usize, Problem)> {
    let mut out = Vec::new();
    for (i, (_, file)) in files.iter().enumerate() {
        for e in file.elements.iter().filter(|e| e.kind == Kind::Screen) {
            if let Some((other, _)) = files[..i].iter().find(|(_, f)| has_screen(f, &e.path)) {
                let what = format!("the screen '{}' is also in {other}", e.path);
                let fix = "rename one: screen names are unique across a game's UI files".into();
                out.push((i, Problem { line: e.line, kind: "duplicate_name", what, fix, error: true }));
            }
        }
        for e in &file.elements {
            for p in &e.props {
                let (Prop::Press(a) | Prop::Back(a)) = &p.value else { continue };
                if let Some(s) = named_screen(a).filter(|s| !files.iter().any(|(_, f)| has_screen(f, s))) {
                    let what = format!("'{a}' names the screen '{s}', but no UI file of the game has it");
                    let fix = "write the name of a screen".into();
                    out.push((i, Problem { line: p.line, kind: "unknown_screen", what, fix, error: true }));
                }
            }
        }
    }
    out
}

/// The checks that read the disk: font files (errors), image files
/// (warnings) and scenes that actions load (errors), from `dir`.
pub(super) fn file_problems(file: &UiFile, dir: &Path) -> Vec<Problem> {
    let mut out = Vec::new();
    for cue in &file.sounds {
        for path in &cue.value.files {
            let (kind, what) = match crate::assets::read(dir.join(path)) {
                Err(_) => ("missing_sound", format!("the sound file {path} is not there")),
                Ok(bytes) => match crate::audio::load_shared(&bytes) {
                    Ok(_) => continue,
                    Err(why) => ("broken_sound", format!("the sound file {path} doesn't read: {why}")),
                },
            };
            let fix = "put a .wav or .qoa file there (relative to this UI file) or fix the path".into();
            out.push(Problem { line: cue.line, kind, what, fix, error: true });
        }
    }
    for f in &file.fonts {
        if let Some(why) = Font::problem(&dir.join(&f.value.path)) {
            out.push(Problem {
                line: f.line,
                kind: "missing_font",
                what: format!("the font file {} {why}", f.value.path),
                fix: "put the .ttf file there (relative to this UI file) or fix the path".into(),
                error: true,
            });
        }
    }
    for e in &file.elements {
        for p in &e.props {
            match &p.value {
                Prop::File(path) if !crate::assets::is_file(dir.join(path)) => out.push(Problem {
                    line: p.line,
                    kind: "missing_image",
                    what: format!("the image {path} is not there, so '{}' draws as its color", e.path),
                    fix: "put the .png there (relative to this UI file) or fix the path".into(),
                    error: false,
                }),
                Prop::File(path) if is_svg(path) => {
                    let text = crate::assets::read_to_string(dir.join(path)).unwrap_or_default();
                    if let Err((line, why)) = super::svg::read(&text) {
                        out.push(Problem {
                            line: p.line,
                            kind: "bad_svg",
                            what: format!("{path} line {line}: {why}"),
                            fix:
                                "keep to the SVG subset in lumel help ui: <svg viewBox> with <path> lines (M L H V C S \
                                  Q T A Z, fill, stroke, stroke-width, -linecap, -linejoin)"
                                    .into(),
                            error: true,
                        });
                    }
                }
                Prop::File(path) if super::images::read_png(&dir.join(path)).is_none() => out.push(Problem {
                    line: p.line,
                    kind: "broken_image",
                    what: format!(
                        "the image {path} is not a PNG this reader takes (up to 2048 wide), so '{}' draws as its color",
                        e.path
                    ),
                    fix: "save it as a .png at most 2048 pixels on a side".into(),
                    error: false,
                }),
                Prop::Press(Action::Scene(path)) | Prop::Back(Action::Scene(path))
                    if !crate::assets::is_file(dir.join(path)) =>
                {
                    out.push(Problem {
                        line: p.line,
                        kind: "missing_scene",
                        what: format!("the scene {path} is not there"),
                        fix: "put the scene file there (relative to this UI file) or fix the path".into(),
                        error: true,
                    })
                }
                _ => {}
            }
        }
    }
    out
}

/// The fingerprint a recording stores for `scene_file` (read from `dir` with
/// `textures`): [`SceneFile::fingerprint_with`], then, only for a scene with UI
/// files, each UI file's bytes and each of its fonts' bytes, once per path in
/// path order (`"\nui PATH\n"` or `"\nfont PATH\n"`, then the bytes or
/// "missing"), then each scene file a `scene FILE` action loads (`"\nscene
/// UIPATH FILE\n"` and its bytes). A scene without UI files keeps its fingerprint.
pub fn scene_fingerprint(scene_file: &SceneFile, dir: &Path, textures: &crate::scene_file::SceneFileTextures) -> u64 {
    let mut hash = scene_file.fingerprint_with(dir, textures);
    let paths: std::collections::BTreeSet<&str> = scene_file.ui.iter().map(|u| u.value.as_str()).collect();
    let mut fonts = std::collections::BTreeSet::new();
    let mut scenes = std::collections::BTreeSet::new();
    let mut sounds = std::collections::BTreeSet::new();
    for path in paths {
        let full = dir.join(path);
        let bytes = crate::assets::read(&full).ok();
        hash = fnv1a_more(hash, format!("\nui {path}\n").as_bytes());
        hash = fnv1a_more(hash, bytes.as_deref().unwrap_or(b"missing"));
        let text = bytes.and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
        let ui_dir = full.parent().unwrap_or(Path::new("")).to_path_buf();
        let file = super::parse(&text).0;
        // Named by the UI file and the line as written, so the folder it runs from doesn't count.
        fonts.extend(file.fonts.iter().map(|f| (format!("{path} {}", f.value.path), ui_dir.join(&f.value.path))));
        for f in file.sounds.iter().flat_map(|c| &c.value.files) {
            sounds.insert((format!("{path} {f}"), ui_dir.join(f)));
        }
        for p in file.elements.iter().flat_map(|e| &e.props) {
            if let Prop::Press(Action::Scene(to)) | Prop::Back(Action::Scene(to)) = &p.value {
                scenes.insert((format!("{path} {to}"), ui_dir.join(to)));
            }
            // Pictures draw and size what they are in: a UI with none hashes as before.
            if let Prop::File(f) = &p.value {
                sounds.insert((format!("{path} image {f}"), ui_dir.join(f)));
            }
        }
    }
    for (name, file) in fonts {
        hash = fnv1a_more(hash, format!("\nfont {name}\n").as_bytes());
        hash = fnv1a_more(hash, crate::assets::read(&file).ok().as_deref().unwrap_or(b"missing"));
    }
    for (name, file) in sounds {
        hash = fnv1a_more(hash, format!("\nsound {name}\n").as_bytes());
        hash = fnv1a_more(hash, crate::assets::read(&file).ok().as_deref().unwrap_or(b"missing"));
    }
    // The scene files a `scene FILE` action switches to (their own files, not what they name).
    for (name, file) in scenes {
        hash = fnv1a_more(hash, format!("\nscene {name}\n").as_bytes());
        hash = fnv1a_more(hash, crate::assets::read(&file).ok().as_deref().unwrap_or(b"missing"));
    }
    hash
}

/// Seconds as the UI's fixed steps (60 a second), rounded.
fn steps(seconds: f32) -> u64 {
    (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64
}

/// An image file Lumel draws as a vector icon.
pub fn is_svg(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".svg")
}

/// 64-bit FNV-1a going on from `hash` (the same as scene fingerprints).
fn fnv1a_more(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, &b| (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}
