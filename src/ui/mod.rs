//! On-screen menus and HUDs, made entirely in `.ui` files: people and agents
//! write, check, diff and test them without touching the engine. This module
//! owns the format (`parse` and `props` read it, every problem with its line
//! and a fix; `write` saves it in one fixed order), turning files into a
//! running [`Ui`] (`build`), where things go on screen (`layout`), the
//! screens, focus and actions inside the fixed step (`state`), and what is
//! drawn (`draw`, text through the one adapter `text_adapter`).
//!
//! ```text
//! # comments start with # (not inside a quoted label) and stay with the line below them
//! lumel ui 1                          header with the format's version, always first
//! font NAME FILE.ttf                  a font, relative to this file (before the first screen)
//! sound NAME FILE.wav... [OPTIONS]    a sound cue, as in scene files (before the first screen);
//!                                     a file's sound names are its own
//! import FILE.ui                      use that file's fonts and styles too (before the first screen)
//! style NAME                          a named set of lines (before the first screen); `use NAME`
//!   LINE...                           puts them on an element, its own lines winning (`styles.rs`)
//!
//! screen NAME                         a screen: placed on the picture, shown or hidden as a whole
//!   anchor POINT [X Y]                top-left top top-right left center right bottom-left bottom
//!                                     bottom-right, moved X right and Y down (default: center)
//!   width W   height H                its size (default: what its children need, like a panel)
//!   scale height|width|fixed|dpi      which side of 1920x1080 it follows (default height), none, or the display scale
//!   input ui|game|both                who gets the keys while it is on top (default game)
//!   pause on|off                      the game step stops while it is shown
//!   shown                             shown when the game starts
//!   back ACTION                       what Escape does (several lines run in order; default
//!                                     for ui and both screens: back)
//! panel SCREEN/.../NAME               a box that lays out its children
//! text SCREEN/.../NAME                a line of text
//! button SCREEN/.../NAME              a text that can be focused and pressed
//! image SCREEN/.../NAME               a picture (drawn as its color for now)
//!   layout column|row   padding N|V H|T R B L   gap N   align start|center|end|stretch
//!   width W   height H   grow N       fixed size, and the share of spare room it takes
//!   min-width W   min-height H        at least this big (bigger content still grows it)
//!   share spare|whole                 on a screen or panel: growing children split only the
//!                                     spare room (default) or the whole length by grow, so
//!                                     `grow 1` children come out equal (one that needs more
//!                                     keeps its natural size; the others split the rest)
//!   color R G B [A]   focus-color R G B [A]   text-color R G B [A]   (each 0 to 1)
//!   font NAME   size PX               the font and its size at 1920x1080 (children inherit both)
//!   label "TEXT {score}"              the text; values in braces are filled in while it runs
//!   press ACTION                      a button's action (several lines run in order)
//!   up NAME   down NAME   left NAME   right NAME   the button focus goes to (else the nearest)
//!   press-sound CUE   focus-sound CUE  a button's sounds when pressed and when focus comes to it
//!   file FILE.png                     an image's file, relative to this file
//!   radius R | TL TR BR BL            rounded corners (pixels), smooth edges
//!   border[-top|-right|-bottom|-left] WIDTH R G B [A]   a border inside the edge
//!   shadow | inner-shadow X Y BLUR SPREAD R G B [A]     a soft shadow outside / inside
//!   gradient ANGLE, then stop AT R G B [A] lines        a fill of 2 to 8 colors
//!   opacity N   clip on|off           fade it and its children as one; cut children to its shape
//!   line-height letter-spacing wrap max-lines ellipsis   text lines (`look.rs`)
//!   hover|pressed|focused|selected|disabled LINE   a line that holds while the state does
//!   selected on|off   disabled on|off   transition SECONDS [EASE]   on EVENT ACTION
//!   width N%   height N%   show-width MIN [MAX]   scale fixed   layer N (screens)
//!   pin OBJECT [X Y Z]                a screen's anchor follows a scene object (hidden behind the camera)
//!   scroll on|off   scrollbar R G B [A]   a screen or panel scrolls its children, cut to it
//!   repeat LIST [N]                   a panel's children once per item of a script list ({item}, {index}, row@K)
//!   window ROWS HEIGHT                a scrolling repeat stands for ROWS rows of HEIGHT: the game
//!                                     fills only the rows in sight, {LIST_first} rows in (`repeat.rs`)
//!   edit NAME                         a button is a one-line text field for the value NAME
//!   use STYLE                         a style's lines (several: the first named wins a clash)
//!   hidden on|off                     not shown and takes no room (`hidden {flag}` switches it)
//!   view on                           a panel the game's picture draws into (`view.rs`)
//!   tip "TEXT"                        what `{tip}` says while the mouse rests on it (`tips.rs`)
//!   any number or on/off line may say {NAME}: a script's value, read each frame (`live.rs`)
//! ```
//!
//! Every element has a one-word name; its path is `screen/parent/child`,
//! written out on its line, and its parent (a screen or panel) comes before
//! it. Names are unique within a screen, so `up`, `down`, `left` and `right`
//! may give a name or a whole path. A screen lays out its children like a
//! panel. Sizes are in pixels of a 1920x1080 picture; one factor per screen
//! scales them to the real picture (its height over 1080, or its width over
//! 1920), and text is measured at the scaled size. `align` on a text or button
//! places the text inside it; on a screen or panel it places the children
//! across the layout's direction (`stretch` fills it).
//!
//! Actions (a fixed list until scripts exist): `show SCREEN`, `hide SCREEN`,
//! `toggle SCREEN`, `back` (hide the screen it came from), `pause`, `resume`
//! (also hides the shown screens that pause), `restart`, `quit`, `scene
//! FILE.scene` (relative to this file), `text-size N|+N|-N` (percent, 100 to 200),
//! `camera NAME` (the scene's camera goes live), `sensitivity DEGREES` (per
//! mouse count), `invert-y on|off` (the mouse's up and down), `play CUE` (a
//! cue of this file), `volume master|music|effects|ui N|+N|-N` (percent,
//! 0 to 100; each bus starts at 100), and the game's commands (`set camera
//! NAME PROPERTY VALUE... [SECONDS]`, `add camera ...`, `play-track NAME`,
//! `stop-track NAME`; the forms are in `control::command`).
//! Values: `{score}`, `{time}` (M:SS of the game's own clock; `{time:h:mm:ss.ff}`
//! and the like for any other pattern, `layout::clock`), `{coins_left}`,
//! `{fps}` (the window's; 0 in headless commands), `{text_size}` (like 125%),
//! and `{NAME}`: a script's named value (`set_value`; shown as written until it is set).
//! `lumel help ui` prints every line, with ranges (from `help.rs`).
//!
//! Files: `mod.rs` (UiFile, Element, Kind, Prop: every keyword and its save
//! order, Action, VALUES, read), `parse.rs` (lines, header, fonts, elements,
//! checks: names, fonts, neighbours in the same screen), `props.rs` (one
//! line's values), `write.rs` (to_text, a byte-for-byte round trip),
//! `build.rs` (Ui: nodes with every property resolved, screens, fonts,
//! files; `across`: screen names over all of a scene's UI files;
//! `scene_fingerprint`: scene + UI files + font bytes + scenes a
//! `scene FILE` action loads, a scene with no `ui` line unchanged),
//! `layout.rs` (layout: authored at 1920x1080, one scale; `{fps}` sized as 3
//! digits so the frame rate never moves a hit area; Laid, Values),
//! `state.rs` (UiState: screen stack, focus, paused, text size, size, taken
//! keys; to_words and from_words for scripts; advance: the UI, then
//! `game::advance` unless paused; `input ui` gives the game no keys, toggles
//! or turns; a held key the UI took stays away until let go; a step's
//! `resize` sets the size; focus by direction, actions, Request), `draw.rs`
//! (Quad, blend: the 8-bit rectangle rule, paint, Frame: Parts, runs of
//! panels, text and shapes, saves and restores; draw_frame on the CPU),
//! `emit.rs` (frame: each element's shadow, fill, inner shadow, border,
//! text, then children; opacity and clip groups; a field's selection and
//! caret), `field.rs` (text fields: caret, selection, words, undo, the edit
//! keys as private-use chars, copy/cut/paste requests), `repeat.rs` (rows
//! built at load time, a fixed pool; `{item}`/`{index}` filled per row),
//! `look.rs` (the look and
//! text-style lines: Look, reading and writing them), `shape.rs` (rounded
//! boxes, rings, blurred shadows, gradients, images and restores in
//! whole-number maths the card repeats; why each method), `images.rs` (the
//! atlas of PNGs and icons, fit and 9-slice maps), `svg.rs` and `svg_draw.rs`
//! (the SVG subset, drawn at the element's size), `live.rs` (states, live
//! values, transitions, mouse events, layers), `text_adapter.rs` (the one place UI text meets
//! `text`: fonts read with `font::Font`, `text::layout` at the final px; a
//! missing or broken font file draws boxes, a built-in no-glyph font stands
//! in), `help.rs` (`lumel help ui`), `tests.rs` (round trip, every problem
//! kind, layout, focus, routing, mouse), `sound_tests.rs` (sound lines,
//! press-sound/focus-sound, play/volume actions, their problems, and the
//! Request::Sound/Volume a step makes). `tests/ui_gpu.rs` draws a UI frame on
//! the card and WARP against the CPU: 0 differing pixels.
//!
//! # How to add a menu or HUD to a game (no engine code)
//!
//! 1. Write `my.ui` next to the scene: `lumel ui 1`, then `font NAME FILE.ttf`
//!    lines (the game's own fonts; there is no built-in one), then `screen`
//!    blocks with `text`, `button`, `panel` and `image` children
//!    (`lumel help ui`; `scenes/menu.ui` and `scenes/hud.ui` show most of
//!    it). Use `min-width`/`min-height` rather than fixed sizes where text
//!    sits, so screens grow with the text-size setting; `share whole` on a
//!    row makes its `grow 1` buttons equal.
//! 2. Add `ui my.ui` to the scene above the first object (or run it with
//!    `--ui my.ui`, more than once for several).
//! 3. `check my.scene` (and `check my.ui`) until 0 errors; `shot out.png
//!    --scene my.scene --show SCREEN` (and `--gpu`) for each screen and look;
//!    `inspect --scene my.scene --show SCREEN` for exact rectangles.
//! 4. A play script with `press down`, `press enter`, `click PATH`,
//!    `ui-size W H` (the window was resized; recordings write it), `ui-dpi N`,
//!    `type "TEXT"` and `edit [ctrl+][shift+]KEY` (a focused text field),
//!    `expect focus PATH`, `expect visible NAME`, `expect text PATH "TEXT"`
//!    proves it works.
//!
//! # How to add a UI keyword or action
//!
//! 1. A `Prop` (or `Action`) variant here with its keyword in `KEYWORDS`
//!    (the order is the save order), which kinds take it, and a line in the
//!    format above; read it in `props.rs`, write it in `write.rs`, and add
//!    its line to `help.rs` (its test fails until the help and the parser
//!    name the same words).
//! 2. Resolve it in `build.rs` (`Node`), use it in `layout.rs`, `state.rs` or
//!    `draw.rs`. Tests in `tests.rs`: the round trip and its problems.

mod build;
mod draw;
mod emit;
pub mod field;
pub mod help;
pub mod images;
mod layout;
pub mod live;
pub mod look;
mod parse;
mod props;
mod repeat;
pub mod shape;
#[cfg(test)]
mod sound_tests;
mod state;
pub mod styles;
pub mod svg;
#[cfg(test)]
mod tests;
pub mod text_adapter;
pub mod tips;
pub mod view;
mod write;

pub use build::{across, scene_fingerprint, Ui};
pub use draw::{blend, draw_frame, on_picture, paint, Frame, Part, Quad, Text};
pub use emit::frame;
pub use layout::{first_row, layout, pins, Laid, Values};
pub use parse::parse;
pub use repeat::window_firsts;
pub use state::{advance, focus_path, run_action, set_line, step_values, Request, Stepped, UiState};

pub use crate::scene_file::{Notes, Placed, Problem};

/// The format version this engine reads and writes (`lumel ui 1`).
pub const VERSION: u32 = 1;

/// The picture the sizes in a UI file are written for.
pub const AUTHORED: (f32, f32) = (1920.0, 1080.0);

/// A parsed `.ui` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFile {
    /// Comments on the header line.
    pub header: Notes,
    pub fonts: Vec<Placed<FontLine>>,
    /// The `sound` lines: cues this file's buttons and actions play.
    pub sounds: Vec<Placed<crate::audio::CueLine>>,
    /// The `import FILE.ui` lines: files whose fonts and styles this one uses (`styles.rs`).
    pub imports: Vec<Placed<String>>,
    /// The `style NAME` blocks, each an element-like list of lines (its path is its name).
    pub styles: Vec<Element>,
    /// Every element, screens included, in file order.
    pub elements: Vec<Element>,
    /// Comments after the last line.
    pub tail: Vec<String>,
}

/// A `font NAME FILE` line.
#[derive(Clone, Debug, PartialEq)]
pub struct FontLine {
    pub name: String,
    /// As written, relative to the UI file.
    pub path: String,
}

/// What an element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Screen,
    Panel,
    Text,
    Button,
    Image,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Screen, Kind::Panel, Kind::Text, Kind::Button, Kind::Image];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Screen => "screen",
            Kind::Panel => "panel",
            Kind::Text => "text",
            Kind::Button => "button",
            Kind::Image => "image",
        }
    }

    /// It lays out children (a screen or a panel).
    pub fn holds(self) -> bool {
        matches!(self, Kind::Screen | Kind::Panel)
    }

    /// It shows a label (a text or a button).
    pub fn says(self) -> bool {
        matches!(self, Kind::Text | Kind::Button)
    }
}

/// One element block: its kind, path and lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub kind: Kind,
    /// `screen/parent/name`; a screen's path is its name.
    pub path: String,
    pub line: usize,
    pub notes: Notes,
    /// In file order; written back in [`Prop::rank`] order.
    pub props: Vec<Placed<Prop>>,
}

impl Element {
    /// The last part of the path.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The screen it belongs to (the first part of the path).
    pub fn screen(&self) -> &str {
        self.path.split('/').next().unwrap_or(&self.path)
    }

    /// The parent's path (`None` for a screen).
    pub fn parent(&self) -> Option<&str> {
        self.path.rsplit_once('/').map(|(parent, _)| parent)
    }

    /// How deep it is: 0 for a screen.
    pub fn depth(&self) -> usize {
        self.path.matches('/').count()
    }

    /// The first property `pick` accepts.
    pub fn get<T>(&self, pick: impl Fn(&Prop) -> Option<T>) -> Option<T> {
        self.props.iter().find_map(|p| pick(&p.value))
    }
}

/// One of the nine points a screen is placed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::Top,
        Anchor::TopRight,
        Anchor::Left,
        Anchor::Center,
        Anchor::Right,
        Anchor::BottomLeft,
        Anchor::Bottom,
        Anchor::BottomRight,
    ];

    pub fn name(self) -> &'static str {
        ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"]
            [self as usize]
    }

    /// Where the point is across and down a box, 0 to 1.
    pub fn fraction(self) -> (f32, f32) {
        let i = self as usize;
        ((i % 3) as f32 * 0.5, (i / 3) as f32 * 0.5)
    }
}

/// Who gets the keys while a screen is the top one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    /// The menu takes every key; the game gets none.
    Ui,
    /// The game gets every key (a HUD).
    Game,
    /// The menu takes the keys it uses (arrows, Enter, Escape); the game gets the rest.
    Both,
}

/// The way a container lays out its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Column,
    Row,
    /// A grid: rows of as many cells as fit the first child's width, each growing child
    /// widened to its cell (tiles, swatches, icon pickers).
    Wrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// A direction focus moves in (and its neighbour lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Up,
    Down,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Up, Side::Down, Side::Left, Side::Right];

    pub fn name(self) -> &'static str {
        ["up", "down", "left", "right"][self as usize]
    }
}

/// What a button or Escape does (the fixed list in the module notes).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Show(String),
    Hide(String),
    Toggle(String),
    Back,
    Pause,
    Resume,
    Restart,
    Quit,
    /// A scene file, relative to the UI file.
    Scene(String),
    /// Percent: set to it, or change by it.
    TextSize {
        percent: i32,
        relative: bool,
    },
    /// The UI scale setting in percent: set to it, or change by it.
    UiScale {
        percent: i32,
        relative: bool,
    },
    /// A cue of the same UI file.
    Play(String),
    /// A bus's volume in percent: set to it, or change by it.
    Volume {
        bus: crate::audio::Bus,
        percent: i32,
        relative: bool,
    },
    /// Makes the scene's camera with this name live.
    Camera(String),
    /// Degrees the view turns per mouse count.
    Sensitivity(f32),
    /// Swaps looking up and down (on) or not.
    InvertY(bool),
    /// A game command: `set ...`, `add ...`, `play-track NAME`, `stop-track NAME`.
    Do(crate::control::command::Command),
}

/// Text size limits, in percent.
pub const TEXT_SIZES: (i32, i32) = (100, 200);
/// UI scale setting limits, in percent.
pub const UI_SCALES: (i32, i32) = (50, 300);
/// Screen dots-per-inch limits (96 is Windows' 100%).
pub const DPIS: (u16, u16) = (48, 480);

/// What a screen's sizes follow: the picture's height over 1080, its width
/// over 1920, nothing (1920x1080 pixels are picture pixels), or the screen's
/// dots per inch over 96 (the system's display scale); every one times the
/// UI scale setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Height,
    Width,
    Fixed,
    Dpi,
}

/// One property line of an element.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Anchor {
        point: Anchor,
        x: f32,
        y: f32,
    },
    Scale(Scale),
    Input(InputMode),
    Pause(bool),
    Shown,
    Back(Action),
    Layout(Direction),
    Width(f32),
    Height(f32),
    /// `width N%` (0) or `height N%` (1): of the parent's inside (a screen's: the picture's).
    Percent(usize, f32),
    /// Shown only while the picture is MIN to MAX pixels wide.
    ShowWidth([f32; 2]),
    /// At least this wide or tall; bigger content still grows it.
    MinWidth(f32),
    MinHeight(f32),
    /// `share whole` (true): growing children split the whole row or column
    /// by `grow`, not only the room left over, never below a child's natural size.
    ShareWhole(bool),
    /// Top, right, bottom, left.
    Padding([f32; 4]),
    Gap(f32),
    Align(Align),
    Grow(f32),
    Color([f32; 4]),
    FocusColor([f32; 4]),
    /// A text field's hint (its label while empty): this colour instead of a fainter text colour.
    HintColor([f32; 4]),
    /// A text field's hint in this font (a font line's name) instead of its own.
    HintFont(String),
    TextColor([f32; 4]),
    Font(String),
    Size(f32),
    Label(String),
    Press(Action),
    Neighbour(Side, String),
    File(String),
    PressSound(String),
    FocusSound(String),
    /// Corner radii: top-left, top-right, bottom-right, bottom-left.
    Radius([f32; 4]),
    /// A border's width and color: on every side (`None`) or one (0 top .. 3 left).
    Border(Option<usize>, f32, [f32; 4]),
    Shadow(look::Shadow),
    InnerShadow(look::Shadow),
    /// A gradient's angle in degrees (its colors are `stop` lines).
    Gradient(f32),
    /// A gradient stop: place 0..1 and color (several lines).
    Stop(f32, [f32; 4]),
    Opacity(f32),
    Clip(bool),
    Fit(look::Fit),
    Tint([f32; 4]),
    Slice([f32; 4]),
    /// A line drawn in the element.
    Line(look::Line),
    LineHeight(f32),
    LetterSpacing(f32),
    Wrap(bool),
    MaxLines(f32),
    Ellipsis(bool),
    /// A line that holds while a state does (`hover color 1 0 0`).
    When(live::State, Box<Prop>),
    /// A line with `{NAME}` values, read again each frame: its keyword and words.
    Live(&'static str, Vec<String>),
    Selected(bool),
    Disabled(bool),
    /// Seconds and ease of the blend between states.
    Transition(f32, crate::control::object_value::Ease),
    /// A mouse event's action (several lines).
    On(live::Event, Action),
    /// A screen's layer: higher ones draw above and get the mouse and keys first.
    Layer(f32),
    /// Its children scroll along its layout (clipped to it); the wheel and a drag move them.
    Scroll(bool),
    /// The scroll bar's color.
    Scrollbar([f32; 4]),
    /// The arrows and the mouse focus it as they focus a button; Enter runs its `on submit`.
    Focusable(bool),
    /// A screen's anchor point sits where this scene object (moved by X Y Z
    /// metres) is on the picture; hidden while it is behind the camera.
    Pin(String, [f32; 3]),
    /// A panel's children are drawn once per item of the list value NAME,
    /// at most N times (`repeat.rs`).
    Repeat(String, u16),
    /// A scrolling repeat stands for ROWS rows of HEIGHT pixels, though it
    /// builds only its pool: it scrolls the whole length and the game fills
    /// the rows in sight (`{LIST_first}` rows are scrolled past; `repeat.rs`).
    Window([f32; 2]),
    /// A button is a text field editing the named value NAME (`field.rs`).
    Edit(String),
    /// The lines of the style NAME go on this element (its own lines win; `styles.rs`).
    Use(String),
    /// Not shown, and takes no room (a live line may switch it).
    Hidden(bool),
    /// The game's picture (every camera of the frame) draws into this element's box (`view.rs`).
    View(bool),
    /// The text `{tip}` holds while the mouse rests on it (`tips.rs`).
    Tip(String),
    /// Seconds the mouse rests on it before its tip shows.
    TipDelay(f32),
    /// Seconds a second click on it may come after the first to make a double click.
    DoubleClick(f32),
}

impl Prop {
    /// Every keyword, in the order a saved element lists them.
    pub const KEYWORDS: [&'static str; 75] = [
        "use",
        "anchor",
        "pin",
        "repeat",
        "window",
        "edit",
        "view",
        "width",
        "height",
        "min-width",
        "min-height",
        "show-width",
        "hidden",
        "scale",
        "input",
        "pause",
        "shown",
        "layer",
        "back",
        "layout",
        "padding",
        "gap",
        "share",
        "align",
        "grow",
        "color",
        "gradient",
        "stop",
        "radius",
        "border",
        "border-top",
        "border-right",
        "border-bottom",
        "border-left",
        "shadow",
        "inner-shadow",
        "line",
        "opacity",
        "clip",
        "scroll",
        "scrollbar",
        "focusable",
        "focus-color",
        "hint-color",
        "hint-font",
        "text-color",
        "font",
        "size",
        "line-height",
        "letter-spacing",
        "wrap",
        "max-lines",
        "ellipsis",
        "label",
        "tip",
        "file",
        "fit",
        "tint",
        "slice",
        "selected",
        "disabled",
        "transition",
        "hover",
        "pressed",
        "focused",
        "press",
        "on",
        "up",
        "down",
        "left",
        "right",
        "press-sound",
        "focus-sound",
        "tip-delay",
        "double-click",
    ];

    /// Where this line goes in a saved element (its place in [`Prop::KEYWORDS`]).
    pub fn rank(&self) -> usize {
        let word = self.keyword();
        Prop::KEYWORDS.iter().position(|k| *k == word).expect("every keyword is listed")
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            Prop::Anchor { .. } => "anchor",
            Prop::Width(_) => "width",
            Prop::Height(_) => "height",
            Prop::MinWidth(_) => "min-width",
            Prop::MinHeight(_) => "min-height",
            Prop::Scale(_) => "scale",
            Prop::Percent(0, _) => "width",
            Prop::Percent(..) => "height",
            Prop::ShowWidth(_) => "show-width",
            Prop::Input(_) => "input",
            Prop::Pause(_) => "pause",
            Prop::Shown => "shown",
            Prop::Back(_) => "back",
            Prop::Layout(_) => "layout",
            Prop::Padding(_) => "padding",
            Prop::Gap(_) => "gap",
            Prop::ShareWhole(_) => "share",
            Prop::Align(_) => "align",
            Prop::Grow(_) => "grow",
            Prop::Color(_) => "color",
            Prop::FocusColor(_) => "focus-color",
            Prop::HintColor(_) => "hint-color",
            Prop::HintFont(_) => "hint-font",
            Prop::TextColor(_) => "text-color",
            Prop::Font(_) => "font",
            Prop::Size(_) => "size",
            Prop::Label(_) => "label",
            Prop::File(_) => "file",
            Prop::Press(_) => "press",
            Prop::Neighbour(side, _) => side.name(),
            Prop::PressSound(_) => "press-sound",
            Prop::FocusSound(_) => "focus-sound",
            Prop::Radius(_) => "radius",
            Prop::Border(None, ..) => "border",
            Prop::Border(Some(side), ..) => look::SIDES[*side],
            Prop::Shadow(_) => "shadow",
            Prop::InnerShadow(_) => "inner-shadow",
            Prop::Gradient(_) => "gradient",
            Prop::Stop(..) => "stop",
            Prop::Opacity(_) => "opacity",
            Prop::Clip(_) => "clip",
            Prop::Fit(_) => "fit",
            Prop::Tint(_) => "tint",
            Prop::Slice(_) => "slice",
            Prop::Line(_) => "line",
            Prop::LineHeight(_) => "line-height",
            Prop::LetterSpacing(_) => "letter-spacing",
            Prop::Wrap(_) => "wrap",
            Prop::MaxLines(_) => "max-lines",
            Prop::Ellipsis(_) => "ellipsis",
            Prop::When(state, _) => state.name(),
            Prop::Live(keyword, _) => keyword,
            Prop::Selected(_) => "selected",
            Prop::Disabled(_) => "disabled",
            Prop::Transition(..) => "transition",
            Prop::On(..) => "on",
            Prop::Layer(_) => "layer",
            Prop::Scroll(_) => "scroll",
            Prop::Scrollbar(_) => "scrollbar",
            Prop::Focusable(_) => "focusable",
            Prop::Pin(..) => "pin",
            Prop::Repeat(..) => "repeat",
            Prop::Window(_) => "window",
            Prop::Edit(_) => "edit",
            Prop::Use(_) => "use",
            Prop::Hidden(_) => "hidden",
            Prop::View(_) => "view",
            Prop::Tip(_) => "tip",
            Prop::TipDelay(_) => "tip-delay",
            Prop::DoubleClick(_) => "double-click",
        }
    }

    /// Lines an element may have several of.
    pub fn repeats(&self) -> bool {
        matches!(self, Prop::Press(_) | Prop::Back(_) | Prop::Stop(..) | Prop::On(..) | Prop::Use(_))
    }

    /// Whether this line and `other` can't both be in one element: the same
    /// keyword once (a state's lines: the same state and keyword once).
    pub fn clashes(&self, other: &Prop) -> bool {
        match (self, other) {
            (Prop::When(a, p), Prop::When(b, q)) => a == b && p.clashes(q),
            (Prop::When(..), _) | (_, Prop::When(..)) => false,
            _ => self.rank() == other.rank() && !self.repeats(),
        }
    }

    /// The kinds of element this line may go on.
    pub fn kinds(&self) -> &'static [Kind] {
        use Kind::*;
        match self {
            Prop::Anchor { .. } | Prop::Scale(_) | Prop::Input(_) | Prop::Pause(_) | Prop::Shown | Prop::Back(_) => {
                &[Screen]
            }
            Prop::Layout(_) | Prop::Gap(_) | Prop::ShareWhole(_) => &[Screen, Panel],
            Prop::Width(_)
            | Prop::Height(_)
            | Prop::Percent(..)
            | Prop::ShowWidth(_)
            | Prop::MinWidth(_)
            | Prop::MinHeight(_)
            | Prop::Grow(_)
            | Prop::Color(_) => &[Screen, Panel, Text, Button, Image],
            Prop::Padding(_) | Prop::Align(_) => &[Screen, Panel, Text, Button],
            Prop::FocusColor(_)
            | Prop::HintColor(_)
            | Prop::HintFont(_)
            | Prop::Press(_)
            | Prop::Neighbour(..)
            | Prop::PressSound(_)
            | Prop::FocusSound(_) => &[Button],
            Prop::TextColor(_) | Prop::Font(_) | Prop::Size(_) => &[Screen, Panel, Text, Button],
            Prop::Label(_) => &[Text, Button],
            Prop::File(_) | Prop::Fit(_) | Prop::Tint(_) | Prop::Slice(_) => &[Image],
            Prop::Radius(_)
            | Prop::Border(..)
            | Prop::Shadow(_)
            | Prop::InnerShadow(_)
            | Prop::Gradient(_)
            | Prop::Stop(..)
            | Prop::Opacity(_)
            | Prop::Line(_)
            | Prop::Clip(_) => &[Screen, Panel, Text, Button, Image],
            Prop::LineHeight(_) | Prop::LetterSpacing(_) => &[Screen, Panel, Text, Button],
            Prop::Wrap(_) | Prop::MaxLines(_) | Prop::Ellipsis(_) => &[Text, Button],
            Prop::When(_, p) => p.kinds(),
            Prop::Live(keyword, args) => live::sample_of(keyword, args).map_or(&Kind::ALL, |p| p.kinds()),
            Prop::Selected(_) | Prop::Disabled(_) | Prop::Transition(..) | Prop::On(..) => &Kind::ALL,
            Prop::Layer(_) | Prop::Pin(..) => &[Screen],
            Prop::Scroll(_) | Prop::Scrollbar(_) => &[Screen, Panel],
            Prop::Focusable(_) => &[Panel, Text, Image],
            Prop::Repeat(..) | Prop::Window(_) => &[Panel],
            Prop::Edit(_) => &[Button],
            Prop::Use(_) | Prop::Hidden(_) | Prop::Tip(_) | Prop::TipDelay(_) | Prop::DoubleClick(_) => &Kind::ALL,
            Prop::View(_) => &[Panel],
        }
    }
}

/// The values a label may show, in braces (the fixed list in the module notes).
pub const VALUES: [&str; 5] = ["score", "time", "coins_left", "fps", "text_size"];

/// Reads and parses a UI file and checks the files it names (fonts, images,
/// scenes). `Err` only if the file itself can't be read.
pub fn read(path: &str) -> Result<(UiFile, Vec<Problem>), String> {
    let text = crate::assets::read_to_string(path).map_err(|e| format!("can't read UI file {path}: {e}"))?;
    let (mut file, mut problems) = parse(&text);
    if !file.imports.is_empty() && !problems.iter().any(|p| p.error) {
        problems.extend(styles::import(&mut file, dir(path)));
    }
    if !problems.iter().any(|p| p.error) {
        problems.extend(build::file_problems(&file, dir(path)));
        problems.sort_by_key(|p| p.line);
    }
    Ok((file, problems))
}

/// One action's words (`show pause`, a scene's `bind` line's): the action,
/// or (kind, what, fix).
pub fn read_action(words: &[&str]) -> Result<Action, (&'static str, String, String)> {
    props::action(words)
}

/// The folder a file's paths are read from.
pub fn dir(path: &str) -> &std::path::Path {
    std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""))
}
