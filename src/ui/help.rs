//! `lumel help ui`: every line a UI file can have, from the same words the
//! parser reads (tests below prove the two match).

use crate::help::{line, Section};

/// The notes above the tables.
pub const NOTES: &str = "\
A UI file is plain text like a scene file: one line each, `#` starts a comment (not inside a
quoted label). Fonts and sounds go above the first screen. Each element line starts a block; its path
`screen/parent/name` is written out, its parent (a screen or panel) comes before it, and names
are unique within a screen. Sizes are pixels of a 1920x1080 picture; each screen scales them by
one factor to the real picture. `lumel check FILE.ui` lists every problem with its line and fix.";

/// The lines above and between element blocks.
pub const FILE: Section = Section {
    title: "File lines",
    lines: &[
        line("lumel", "lumel ui 1", "the header with the format's version, always the first line", "lumel ui 1"),
        line(
            "font",
            "font NAME FILE.ttf",
            "a font relative to this file, before the first screen (the engine ships none)",
            "font body body.ttf",
        ),
        line(
            "sound",
            "sound NAME FILE.wav|FILE.qoa... [OPTIONS]",
            "a sound cue as in scene files, before the first screen; a file's cue names are its own",
            "sound click click.wav bus ui",
        ),
        line(
            "bus",
            "bus NAME [PARENT] [volume V] [muted]",
            "a bus of the game's sound tree as in scene files, before the first screen; a cue names it",
            "bus menu ui volume 0.8",
        ),
        line(
            "import",
            "import FILE.ui",
            "before the first screen: that file's fonts and styles are this file's too (a theme in one file)",
            "import theme.ui",
        ),
        line(
            "style",
            "style NAME",
            "before the first screen: a named block of element lines (colors, type, corners, states...) that \
             elements take with use NAME",
            "style heading",
        ),
        line("screen", "screen NAME", "a screen: placed on the picture, shown or hidden as a whole", "screen options"),
        line("panel", "panel SCREEN/.../NAME", "a box that lays out its children", "panel menu/box"),
        line("text", "text SCREEN/.../NAME", "a line of text", "text menu/heading"),
        line("button", "button SCREEN/.../NAME", "a text that can be focused and pressed", "button menu/list/go"),
        line(
            "image",
            "image SCREEN/.../NAME",
            "a PNG picture (its file line; drawn as its color if the file doesn't read)",
            "image menu/picture",
        ),
    ],
};

/// The lines inside an element block.
pub const ELEMENT: Section = Section {
    title: "Element lines (each once, except press and back; check says which elements take which)",
    lines: &[
        line(
            "anchor",
            "anchor POINT [X Y]",
            "screen: top-left top top-right left center right bottom-left bottom bottom-right, moved X right \
             and Y down (default center); X and Y may be values ({tip_x}) that move it while it runs",
            "anchor top-left 24 24",
        ),
        line(
            "width",
            "width W | width N%",
            "any element: fixed width, 0 to 100000 (default: what it needs); N% of its parent's inside (a \
             screen's: the picture's)",
            "width 600",
        ),
        line("height", "height H | height N%", "any element: fixed height, 0 to 100000, or N% as width", "height 80"),
        line(
            "show-width",
            "show-width MIN [MAX]",
            "any element: shown only while the picture is MIN to MAX pixels wide (hidden, it takes no room)",
            "show-width 1280",
        ),
        line("min-width", "min-width W", "any element: at least this wide (content still grows it)", "min-width 400"),
        line("min-height", "min-height H", "any element: at least this tall", "min-height 60"),
        line(
            "scale",
            "scale height|width|fixed|dpi",
            "screen: which side of 1920x1080 it follows (default height); fixed: its pixels are the picture's; \
             dpi: the system's display scale (the screen's dots per inch over 96); every one times the ui-scale \
             setting",
            "scale width",
        ),
        line(
            "input",
            "input ui|game|both",
            "screen: who gets the keys while it is on top (default game; both: the menu takes arrows, Enter, Escape); screens side by side: the mouse works the one under it, a click gives it the keys",
            "input ui",
        ),
        line("pause", "pause on|off", "screen: the game step stops while it is shown (default off)", "pause on"),
        line("shown", "shown", "screen: shown when the game starts", "shown"),
        line(
            "back",
            "back ACTION",
            "screen: what Escape does, several run in order (default for ui and both screens: back)",
            "back hide pause",
        ),
        line(
            "layout",
            "layout column|row|wrap",
            "screen, panel: the direction children go (default column); wrap: a grid, as many columns as the \
             first child's width fits, growing children widened to their column, gap between rows and columns",
            "layout row",
        ),
        line(
            "padding",
            "padding N | padding V H | padding T R B L",
            "screen, panel, text, button: room inside the edge, 0 to 100000",
            "padding 12 24",
        ),
        line("gap", "gap N", "screen, panel: room between children, 0 to 100000 (default 0)", "gap 16"),
        line(
            "share",
            "share spare|whole",
            "screen, panel: growing children split the spare room (default) or the whole length, so grow 1 \
             children come out equal",
            "share whole",
        ),
        line(
            "align",
            "align start|center|end|stretch",
            "text, button: the text inside it; screen, panel: the children across the layout",
            "align center",
        ),
        line("grow", "grow N", "any element: its share of spare room, 0 to 1000 (default 0)", "grow 1"),
        line("color", "color R G B [A]", "any element: its fill, each 0 to 1", "color 0.1 0.1 0.2 0.8"),
        line("focus-color", "focus-color R G B [A]", "button: its fill while focused", "focus-color 0.3 0.3 0.6"),
        line(
            "hint-color",
            "hint-color R G B [A]",
            "button: a text field's hint (its label while empty) in this colour (default: its text colour, fainter)",
            "hint-color 0.61 0.61 0.61",
        ),
        line(
            "hint-font",
            "hint-font NAME",
            "button: a text field's hint in this font (a font line's name) while what is typed keeps its own",
            "hint-font main",
        ),
        line(
            "text-color",
            "text-color R G B [A]",
            "screen, panel, text, button: the text's color (children inherit it)",
            "text-color 1 1 1",
        ),
        line("font", "font NAME", "screen, panel, text, button: a font line's name (children inherit it)", "font main"),
        line(
            "size",
            "size PX",
            "screen, panel, text, button: text size at 1920x1080, above 0 to 1000 (children inherit it)",
            "size 48",
        ),
        line(
            "label",
            "label \"TEXT\"",
            "text, button: the text; values in braces (below) are filled in while it runs",
            "label \"Score: {score}\"",
        ),
        line(
            "tip",
            "tip \"TEXT\"",
            "any element: while the mouse rests on it half a second, {tip} is TEXT, {tip_on} is 1 and {tip_x} \
             {tip_y} are 16 picture pixels past the mouse; a screen with `anchor top-left {tip_x} {tip_y}` and \
             `hidden {tip_on} = 0` draws it",
            "tip \"Brightness (brightness)\"",
        ),
        line(
            "tip-delay",
            "tip-delay SECONDS",
            "on an element with a tip: how long the mouse rests on it before the tip shows, 0 to 60 (default 0.5)",
            "tip-delay 0.2",
        ),
        line(
            "double-click",
            "double-click SECONDS",
            "on an element with on double-click: how soon a second click must follow the first, 0 to 10 \
             (default 0.5)",
            "double-click 0.3",
        ),
        line(
            "gradient",
            "gradient ANGLE",
            "any element: fills it with a gradient instead of color, from its stop lines (0 goes up, 90 right)",
            "gradient 180",
        ),
        line(
            "stop",
            "stop AT R G B [A]",
            "any element: a gradient color at AT (0 to 1 along it); two or more, several lines",
            "stop 0 0.2 0.3 0.9",
        ),
        line(
            "radius",
            "radius R | radius TL TR BR BL",
            "any element: rounded corners in pixels, 0 to 1024, smooth edges (clamped to half its side)",
            "radius 8",
        ),
        line(
            "border",
            "border WIDTH R G B [A]",
            "any element: a border inside its edge on every side, width 0 to 1024",
            "border 1 1 1 1 0.2",
        ),
        line("border-top", "border-top WIDTH R G B [A]", "any element: the top border alone", "border-top 2 1 0.7 0.3"),
        line(
            "border-right",
            "border-right WIDTH R G B [A]",
            "any element: the right border alone",
            "border-right 1 0 0 0",
        ),
        line(
            "border-bottom",
            "border-bottom WIDTH R G B [A]",
            "any element: the bottom border alone",
            "border-bottom 1 0 0 0",
        ),
        line(
            "border-left",
            "border-left WIDTH R G B [A]",
            "any element: the left border alone",
            "border-left 4 1 0.7 0.3",
        ),
        line(
            "shadow",
            "shadow X Y BLUR SPREAD R G B [A]",
            "any element: a soft shadow outside it, moved X right and Y down, blur 0 to 400",
            "shadow 0 2 8 0 0 0 0 0.35",
        ),
        line(
            "inner-shadow",
            "inner-shadow X Y BLUR SPREAD R G B [A]",
            "any element: a soft shadow inside its edge",
            "inner-shadow 0 1 4 0 0 0 0 0.5",
        ),
        line(
            "line",
            "line X1 Y1 X2 Y2 WIDTH R G B [A]",
            "any element: a straight line with round ends, from X1 Y1 to X2 Y2 (pixels from its top-left corner, at most 2048 long), width 0 to 64; the numbers may be values ({x}) that move it while it runs: axes, graphs, connectors",
            "line 0 0 40 20 2 1 1 1",
        ),
        line("opacity", "opacity N", "any element: 0 to 1, it and its children fade as one (default 1)", "opacity 0.5"),
        line(
            "clip",
            "clip on|off",
            "any element: its children are cut to its shape, rounded corners too (default off)",
            "clip on",
        ),
        line(
            "line-height",
            "line-height PX",
            "screen, panel, text, button: room per line of text at 1920x1080 (children inherit it)",
            "line-height 18",
        ),
        line(
            "letter-spacing",
            "letter-spacing PX",
            "screen, panel, text, button: room added after each letter, -100 to 100 (children inherit it)",
            "letter-spacing 1",
        ),
        line("wrap", "wrap on|off", "text, button: lines break to fit its width (its own, or the column it fills); align sets each line (default off)", "wrap on"),
        line("max-lines", "max-lines N", "text, button: at most N lines, 1 to 1000; the rest is cut", "max-lines 2"),
        line(
            "ellipsis",
            "ellipsis on|off",
            "text, button: text that is cut ends with ... (default off)",
            "ellipsis on",
        ),
        line(
            "file",
            "file FILE.png|FILE.svg",
            "image: its file, relative to this file; an .svg icon is drawn sharp at its size (only <svg viewBox> \
             and <path> with M L H V C S Q T A Z, fill, stroke, stroke-width, -linecap, -linejoin; currentColor is \
             white, so tint colors it); a value (`file icons/{kind}.svg`, `file {thumb}`) picks the file while it \
             runs, read once per file",
            "file logo.png",
        ),
        line(
            "fit",
            "fit stretch|contain|cover|center",
            "image: how it fills the element (default stretch)",
            "fit cover",
        ),
        line("tint", "tint R G B [A]", "image: its pixels times this color (default 1 1 1)", "tint 1 0.8 0.6"),
        line(
            "slice",
            "slice N | slice V H | slice T R B L",
            "image: edges in image pixels that keep their size when it stretches (9-slice)",
            "slice 12",
        ),
        line(
            "selected",
            "selected on|off | selected A = B | selected A != B | selected LINE",
            "any element: whether it is selected (a live {NAME} may set it; A = B: while the two read the same, \
             as in selected {picked} = {index}; != while they differ; disabled and hidden read the same forms); \
             or a look, size or text line that holds while it is",
            "selected color 0.2 0.4 0.9",
        ),
        line(
            "disabled",
            "disabled on|off | disabled LINE",
            "any element: a disabled one can't be pressed or clicked; or a line that holds while it is",
            "disabled opacity 0.4",
        ),
        line(
            "hover",
            "hover LINE",
            "any element: a look, size or text line that holds while the mouse is over it or its children",
            "hover color 0.3 0.3 0.35",
        ),
        line(
            "pressed",
            "pressed LINE",
            "any element: a line that holds while the mouse button is down on it",
            "pressed radius 2",
        ),
        line("focused", "focused LINE", "any element: a line that holds while it has the focus", "focused border 2 1 1 1"),
        line(
            "transition",
            "transition SECONDS [linear|in|out|in-out]",
            "any element: its numbers (sizes, colors, corners, borders, shadows, opacity) blend over SECONDS \
             (0 to 60) when a state starts or ends",
            "transition 0.15 out",
        ),
        line("press", "press ACTION", "button: what pressing it does, several run in order", "press show options"),
        line(
            "on",
            "on click|double-click|right-click|enter|leave|drag|drop|change|submit|focus ACTION",
            "any element: an action for a mouse event, several run in order; the step reports it as \
             'click PATH', 'drag PATH DX DY' (pixels from where the button went down); change: a text field's \
             (edit); submit: Enter in a text field or on a focused element; focus: the focus came to it \
             (on focus play-sound tick)",
            "on right-click show menu",
        ),
        line(
            "pin",
            "pin OBJECT [X Y Z]",
            "screen: its anchor point sits where the scene object OBJECT (moved X Y Z metres) is on the picture; \
             hidden while it is behind the camera or gone",
            "pin crate 0 1.2 0",
        ),
        line(
            "edit",
            "edit NAME",
            "button: a one-line text field for the value NAME; focused (a click or the arrows), typing, \
             shift+arrows, ctrl+arrows (words), home, end, ctrl+a/c/x/v/z/y work in it; each change sets NAME as \
             text and runs on change, Enter runs on submit; while empty and not being typed in, its label shows \
             as a fainter hint",
            "edit player_name",
        ),
        line(
            "repeat",
            "repeat LIST [N]",
            "panel: its children are drawn once per item of the script's list value LIST (set_value), N at most \
             (1 to 500, default 50); in their lines {item} is the item and {index} its number from 1, also \
             inside a name ({kinds.{index}}: item K of another list, edit size_{index}); row K's paths end in @K \
             (list/row@2)",
            "repeat crates 20",
        ),
        line(
            "window",
            "window ROWS HEIGHT",
            "a scrolling repeat panel: it stands for ROWS rows of HEIGHT pixels (a list far longer than its \
             pool, thousands of items) and scrolls the whole length; each step the UI sets LIST_first, the rows \
             scrolled past, and the game sets LIST to the items from there, so row K shows item LIST_first + K; \
             LIST_below is the rows still under the last one in sight (to say there are more). ROWS may be \
             {NAME}; rows must be HEIGHT tall with no gap",
            "window {item_count} 32",
        ),
        line(
            "use",
            "use STYLE",
            "any element: the lines of the style block STYLE (this file's or an imported one's) go on it; its own \
             lines win, and of several use lines the first wins; lines its kind doesn't take are left off",
            "use heading",
        ),
        line(
            "hidden",
            "hidden on|off",
            "any element: not drawn and takes no room; `hidden {flag}` follows a value (0 or off shows it)",
            "hidden {paused}",
        ),
        line(
            "view",
            "view on|off",
            "panel: the game's picture (the live camera and every shown one, in their viewports) draws into this \
             panel's box instead of the whole picture; the first view shown wins",
            "view on",
        ),
        line(
            "scroll",
            "scroll on|off",
            "screen, panel: its children scroll along its layout, cut to it; the wheel, a drag and the focus move \
             them (give it a height or grow, or it is as big as nothing)",
            "scroll on",
        ),
        line(
            "focusable",
            "focusable on|off",
            "panel, text, image: the arrows and the mouse focus it as they focus a button (its `focused` lines \
             show it), a click presses it and Enter runs its `on submit`",
            "focusable on",
        ),
        line("scrollbar", "scrollbar R G B [A]", "screen, panel: the scroll bar's color (default 1 1 1 0.3)", "scrollbar 1 1 1 0.4"),
        line(
            "layer",
            "layer N",
            "screen: -100 to 100 (default 0); higher layers draw above and get the mouse and keys first (popups, \
             tooltips)",
            "layer 10",
        ),
        line("up", "up NAME|PATH", "button: the button focus goes to on up (default: the nearest)", "up play"),
        line("down", "down NAME|PATH", "button: the button focus goes to on down", "down play"),
        line("left", "left NAME|PATH", "button: the button focus goes to on left", "left play"),
        line("right", "right NAME|PATH", "button: the button focus goes to on right", "right play"),
    ],
};

/// The words after `press` or `back`.
pub const ACTIONS: Section = Section {
    title: "Actions (after press or back)",
    lines: &[
        line("show", "show SCREEN", "shows a screen (on top)", "show pause"),
        line("hide", "hide SCREEN", "hides a screen", "hide pause"),
        line("toggle", "toggle SCREEN", "shows it if hidden, else hides it", "toggle pause"),
        line("back", "back", "hides the screen it came from", "back"),
        line("pause", "pause", "pauses the game step", "pause"),
        line("resume", "resume", "runs the game step again and hides the shown screens that pause", "resume"),
        line("restart", "restart", "starts the scene again", "restart"),
        line("quit", "quit", "closes the game", "quit"),
        line("scene", "scene FILE.scene", "loads another scene, relative to this file", "scene next.scene"),
        line(
            "text-size",
            "text-size N|+N|-N",
            "text size in percent: set 100 to 200, or change by up to 100",
            "text-size +25",
        ),
        line(
            "ui-scale",
            "ui-scale N|+N|-N",
            "the UI scale setting in percent: set 50 to 300, or change by up to 250 (every screen's sizes)",
            "ui-scale +25",
        ),
        line("camera", "camera NAME", "the scene's camera NAME goes live", "camera follow"),
        line(
            "set",
            "set camera|object NAME PROPERTY VALUE... [SECONDS [EASE]]",
            "sets a camera's or an object's property in the scene, now or over SECONDS (every command: \
             lumel help scene)",
            "set camera follow fov 40 0.5",
        ),
        line(
            "add",
            "add camera|object NAME PROPERTY AMOUNT...",
            "adds to a camera's or an object's number property",
            "add camera follow fov 5",
        ),
        line("play-track", "play-track NAME", "the scene's track NAME plays from its start", "play-track intro"),
        line("stop-track", "stop-track NAME", "the scene's track NAME stops where it is", "stop-track intro"),
        line("spawn", "spawn TEMPLATE [at X Y Z | at NAME]", "a copy of the scene's object TEMPLATE", "spawn crate"),
        line("destroy", "destroy NAME", "the scene's object NAME goes", "destroy door"),
        line("attach", "attach NAME to PARENT", "NAME follows PARENT from now on", "attach lamp to cart"),
        line("detach", "detach NAME", "NAME moves on its own again", "detach lamp"),
        line("start", "start NAME", "NAME's mover slides on", "start lift"),
        line("stop", "stop NAME", "NAME's mover stops", "stop lift"),
        line("use-camera", "use-camera CAMERA", "the scene's camera CAMERA goes live", "use-camera follow"),
        line("emit", "emit EVENT", "sends EVENT to the scene's on event EVENT lines", "emit open"),
        line(
            "sensitivity",
            "sensitivity DEGREES",
            "degrees the view turns per mouse count, above 0 to 100",
            "sensitivity 0.3",
        ),
        line("invert-y", "invert-y on|off", "swaps the mouse's up and down", "invert-y on"),
        line(
            "play-sound",
            "play-sound CUE [volume V] [pitch P] [bus BUS] [loop on|off]",
            "starts a cue of this file (every option: lumel help scene)",
            "play-sound tick",
        ),
        line(
            "stop-sound",
            "stop-sound CUE [SECONDS]",
            "every playing sound of CUE fades out and ends",
            "stop-sound tick",
        ),
    ],
};

/// The values a label can show.
pub const VALUES: Section = Section {
    title: "Values (inside a label, in braces)",
    lines: &[
        line("score", "{score}", "the world's score", "label \"{score}\""),
        line(
            "time",
            "{time} | {time:PATTERN}",
            "the game's own clock, as M:SS or as PATTERN writes it: h, m, s are hours, minutes, seconds (hh, mm, \
             ss: two digits), f, ff, fff tenths to thousandths; the largest unit written holds the rest",
            "label \"{time:m:ss.ff}\"",
        ),
        line("coins_left", "{coins_left}", "collectibles still in the world", "label \"{coins_left}\""),
        line("fps", "{fps}", "the window's frame rate (0 in headless commands; sized as 3 digits)", "label \"{fps}\""),
        line("text_size", "{text_size}", "the text size setting, like 125%", "label \"{text_size}\""),
        line(
            "U+HEX",
            "{U+HEX}",
            "the character with that code point in the label's font: any glyph, like an icon font's (sized and \
             colored like the text)",
            "label \"{U+2713} Saved\"",
        ),
        line(
            "NAME",
            "{NAME}",
            "a value a script set with set_value(\"NAME\", ...) (shown as {NAME} until it is set); also a whole \
             word of any number or on/off line (width {bar}, opacity {fade}), read again each frame",
            "label \"Crates: {crates}\"",
        ),
    ],
};

/// The whole `lumel help ui` text.
pub fn text() -> String {
    crate::help::text("UI files (.ui)", NOTES, &[&FILE, &ELEMENT, &ACTIONS, &VALUES, &crate::audio::CUE_HELP])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::help::{arms, same_words};
    use crate::ui::{Kind, Prop};

    fn keys(section: &Section) -> Vec<&'static str> {
        section.lines.iter().map(|l| l.key).collect()
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn the_help_lists_every_line_the_parser_reads() {
        let mut file = arms(include_str!("parse.rs"), "content");
        file.extend(Kind::ALL.map(|k| k.name().to_string()));
        same_words("file lines", &keys(&FILE), &file);
        let mut element = arms(include_str!("props.rs"), "property");
        element.extend(arms(include_str!("look.rs"), "look"));
        element.extend(crate::ui::live::State::ALL.map(|s| s.name().to_string()));
        element.extend(strings(&["transition", "on", "layer"])); // live.rs reads these by tuple
        same_words("element lines", &keys(&ELEMENT), &element);
        same_words("element keywords", &keys(&ELEMENT), &strings(&Prop::KEYWORDS));
        same_words("actions", &keys(&ACTIONS), &arms(include_str!("props.rs"), "action"));
        let mut values = strings(&crate::ui::VALUES);
        values.push("NAME".into()); // a script's set_value
        values.push("U+HEX".into()); // a character by code point
        same_words("values", &keys(&VALUES), &values);
    }

    const HEAD: &str = "lumel ui 1\nfont main main.ttf\nsound tick tick.wav\nscreen menu\nfont main\n\
                        panel menu/list\nbutton menu/list/play\nlabel \"Play\"\nscreen pause\n";

    fn errors(text: &str) -> Vec<crate::ui::Problem> {
        crate::ui::parse(text).1.into_iter().filter(|p| p.error).collect()
    }

    #[test]
    fn every_example_reads_without_an_error() {
        for l in FILE.lines {
            let text = match l.key {
                "lumel" => l.example.to_string(),
                "font" | "sound" | "bus" | "import" | "style" => format!("lumel ui 1\n{}\nscreen menu\n", l.example),
                _ => format!("{HEAD}{}\n", l.example),
            };
            assert!(errors(&text).is_empty(), "{text}: {:?}", errors(&text));
        }
        // Each element line must read on at least one kind of element.
        let on_some_kind = |example: &str| {
            Kind::ALL.iter().any(|kind| {
                let path = if *kind == Kind::Screen { "thing".to_string() } else { "menu/thing".to_string() };
                errors(&format!("{HEAD}{} {path}\n{example}\n", kind.name())).is_empty()
            })
        };
        let styled = "lumel ui 1\nstyle heading\n  size 16\nscreen menu\n  panel menu/p\n    use heading\n";
        assert!(errors(styled).is_empty(), "{styled}");
        for l in ELEMENT.lines.iter().chain(VALUES.lines).filter(|l| l.key != "use") {
            // A gradient and its stops only read together.
            let example = match l.key {
                "gradient" => format!("{}\nstop 0 0 0 0\nstop 1 1 1 1", l.example),
                "stop" => format!("gradient 90\nstop 1 1 1 1\n{}", l.example),
                _ => l.example.to_string(),
            };
            assert!(on_some_kind(&example), "{} reads on no kind of element", l.example);
        }
        for l in ACTIONS.lines {
            assert!(on_some_kind(&format!("press {}", l.example)), "press {} doesn't read", l.example);
            assert!(l.example.split(' ').next() == Some(l.key), "{} starts with {}", l.example, l.key);
        }
        assert!(text().contains("Sound options"), "the shared sound options are in the UI's help");
    }
}
