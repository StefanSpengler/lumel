//! `lumel help play`: every line an input script (`lumel play`) can have,
//! from the same words the parser reads (tests below prove the two match).

use crate::help::{line, Section};

/// The notes above the tables.
pub const NOTES: &str = "\
An input script says what is held, turned and pressed, frame by frame (60 frames a second);
`lumel play SCRIPT` runs it, checks its expect lines and the camera path, and the window's R
records one (`lumel replay FILE` replays a recording, checks each frame's state hash, jumps to
a frame; `lumel checks` replays every saved check). `#` starts a comment (a `#` right before a digit is part of a name: `coin #3`).
Start lines go at the top, before the first frame. A press, mouse, click or ui-size lands on the
next frame, so a wait, hold or turn line must follow it. Angles are degrees, kept to thousandths.
W moves where the camera looks and D to its right (yaw 0 looks down -Z, so D goes to +X), at
5 m/s flying or walking (Shift: 14 flying, 9 walking): 60 frames of W go 5 m. A play script is
a plain text file (the examples are scenes/*-run.txt); play checks it, `lumel check` doesn't.";

/// Lines that set up the start (before the first frame).
pub const START: Section = Section {
    title: "Start lines (at the top)",
    lines: &[
        line(
            "world",
            "world demo | world stress N | world textured N",
            "the built-in world it runs in (N objects, 1 to 1000000; default demo)",
            "world stress 500",
        ),
        line(
            "scene",
            "scene FILE.scene [FINGERPRINT]",
            "or the scene it runs in, relative to the script; recordings add the scene's fingerprint (16 hex \
             digits) and play refuses a scene changed since",
            "scene coins.scene",
        ),
        line("camera", "camera X Y Z YAW PITCH", "where the camera starts", "camera 0 1.6 8 0 -10"),
        line("time", "time SECONDS", "the animation time at the start", "time 2.5"),
        line("paused", "paused", "start with the world paused", "paused"),
        line("mode", "mode walk|fly", "start walking or flying (default: the scene's player line)", "mode walk"),
        line(
            "walk-state",
            "walk-state VX VY VZ ground|air COYOTE BUFFER held|free ON|- PX PY PZ SX SY SZ|-",
            "the walking body's exact state: velocity, on the ground, coyote and buffer steps left, jump held, \
             the object slot it stands on, its platform's velocity, the last safe place (recordings; needs \
             mode walk)",
            "walk-state 0 0 0 ground 0 0 free - 0 0 0 -",
        ),
        line(
            "view",
            "view lit|depth|normals|shadow|objects|cascades|roughness|motion|ao|contact",
            "start in this view",
            "view depth",
        ),
        line("shadows", "shadows on|off", "start with shadows on or off", "shadows off"),
        line("antialias", "antialias on|off", "start with anti-aliasing on or off", "antialias off"),
        line("boxes", "boxes on|off", "start with object boxes on or off", "boxes on"),
        line("ui", "ui FILE.ui", "also run this UI file, relative to the script", "ui hud.ui"),
        line("ui-state", "ui-state ...", "the UI's state at the start (recordings write it)", "ui-state shown menu"),
        line(
            "engine",
            "engine VERSION",
            "the lumel that recorded it (recordings write it; replay warns when another one plays it)",
            "engine 0.1.0",
        ),
        line(
            "check",
            "check",
            "a saved play-through: lumel checks replays it and compares state and pictures with what it kept \
             (replay FILE --make-check writes this line and what it keeps)",
            "check",
        ),
    ],
};

/// Lines that make frames or land on the next one.
pub const FRAMES: Section = Section {
    title: "Frame lines",
    lines: &[
        line("wait", "wait N", "nothing held for N frames (above 0; a script is at most one hour)", "wait 60"),
        line(
            "hold",
            "hold KEY... N | hold KEY... turn RIGHT UP N",
            "keys held for N frames (W A S D Space Q Shift Up Down Left Right), turning too if asked",
            "hold W Shift 30",
        ),
        line("turn", "turn RIGHT UP N", "turn by these degrees, spread evenly over N frames", "turn 90 -10 30"),
        line(
            "press",
            "press KEY",
            "on the next frame: F shadows, T anti-aliasing, V view, B boxes, P pause, G walk or fly; or a menu \
             key: up down left right enter (or space) escape click right-click release (the left button let \
             go: ends a drag)",
            "press G",
        ),
        line("mouse", "mouse X Y", "the mouse moves to pixel X Y on the next frame (menus: hover)", "mouse 640 360"),
        line(
            "hashes",
            "hashes FRAME HEX...",
            "the game state's hash after each frame from FRAME on, 8 hex digits each (recordings write them, \
             60 a line; replay names the first frame whose state differs)",
            "hashes 1 0a1b2c3d",
        ),
        line("click", "click PATH", "on the next frame, click the middle of the UI element PATH", "click menu/play"),
        line(
            "ui-size",
            "ui-size W H",
            "the window was resized to W by H pixels on the next frame (recordings write it)",
            "ui-size 1920 1080",
        ),
        line(
            "type",
            "type \"TEXT\"",
            "TEXT is typed on the next frame, into the focused text field (any characters; recordings write it, \
             pastes too)",
            "type \"Ada\"",
        ),
        line(
            "edit",
            "edit [ctrl+][shift+]KEY",
            "an edit key on the next frame in the focused text field: left, right, home, end, backspace, delete, \
             enter, select-all, copy, cut, undo, redo (shift extends the selection, ctrl goes by words)",
            "edit ctrl+shift+left",
        ),
        line(
            "ui-dpi",
            "ui-dpi N",
            "the screen's dots per inch are N from the next frame (96 is 100%; scale dpi screens follow; recordings write it)",
            "ui-dpi 144",
        ),
        line(
            "use-camera",
            "use-camera NAME",
            "the scene's camera NAME goes live at the next frame (blending as the scene says)",
            "use-camera follow",
        ),
        line(
            "key-down",
            "key-down KEY",
            "on the next frame a bound key or mouse button goes down (the scene's bind lines; names as bind takes)",
            "key-down mouse-right",
        ),
        line("key-up", "key-up KEY", "on the next frame a bound key or mouse button comes up", "key-up mouse-right"),
        line("wheel", "wheel N", "the wheel turns N whole notches on the next frame (up is +)", "wheel -2"),
        line(
            "mouse-move",
            "mouse-move DX DY",
            "the mouse moves DX DY counts on the next frame, for mouse-x and mouse-y bindings",
            "mouse-move 40 0",
        ),
        line(
            "set",
            "set camera|object|noise NAME PROPERTY VALUE... [SECONDS [EASE]] | set value NAME [TEXT...]",
            "runs before the next frame, as the command does in a scene (`lumel help scene` lists every command)",
            "set camera follow fov 40 0.5",
        ),
        line(
            "add",
            "add camera|object|noise NAME PROPERTY AMOUNT...",
            "runs before the next frame, adding",
            "add camera follow fov 5",
        ),
        line("play-track", "play-track NAME", "the scene's track NAME plays from its start", "play-track intro"),
        line("stop-track", "stop-track NAME", "the scene's track NAME stops where it is", "stop-track intro"),
        line(
            "spawn",
            "spawn TEMPLATE [at X Y Z | at NAME]",
            "a copy of TEMPLATE, before the next frame",
            "spawn crate",
        ),
        line("destroy", "destroy NAME", "NAME goes at the end of the next step", "destroy door"),
        line(
            "play-sound",
            "play-sound CUE [at X Y Z | at NAME] [volume V] [pitch P] [bus BUS] [loop on|off]",
            "starts CUE before the next frame, as the command does in a scene",
            "play-sound chime",
        ),
        line("stop-sound", "stop-sound CUE [SECONDS]", "every playing sound of CUE fades out and ends", "stop-sound hum"),
        line("attach", "attach NAME to PARENT", "NAME follows PARENT from now on", "attach lamp to cart"),
        line("detach", "detach NAME", "NAME moves on its own again", "detach lamp"),
        line("start", "start NAME", "NAME's mover slides on", "start lift"),
        line("stop", "stop NAME", "NAME's mover stops", "stop lift"),
        line(
            "emit",
            "emit EVENT",
            "sends EVENT to the scene's on event EVENT lines and scripts' on_EVENT",
            "emit open",
        ),
        line(
            "load-scene",
            "load-scene NAME",
            "the scene NAME (relative to the running one's folder) replaces it after the next frame's step",
            "load-scene rooms/cellar",
        ),
        line(
            "restart-scene",
            "restart-scene",
            "the running scene starts again after the next frame's step",
            "restart-scene",
        ),
        line("expect", "expect CHECK", "what must be true after the frames above (checks below)", "expect score 3"),
        line(
            "always",
            "always CHECK",
            "an expect that must stay true after every step from here to the end; a failure names the first step \
             (play also checks the world itself every step: no broken numbers, every animation in order)",
            "always score 0",
        ),
    ],
};

/// The words after `expect`.
pub const EXPECT: Section = Section {
    title: "Checks (after expect; play exits 1 naming the step when one fails)",
    lines: &[
        line("score", "score N", "the score is N", "expect score 3"),
        line(
            "gone",
            "gone NAME",
            "an object called NAME was in the world and is gone (a name none ever had fails)",
            "expect gone coin #2",
        ),
        line("exists", "exists NAME", "an object called NAME is alive", "expect exists door"),
        line("at-start", "at-start", "the camera is at the scene's start (after a kill, say)", "expect at-start"),
        line("on-ground", "on-ground", "the walking body stands on something", "expect on-ground"),
        line("in-air", "in-air", "the walking body stands on nothing (or the player flies)", "expect in-air"),
        line(
            "near",
            "near NAME R",
            "the eyes are within R metres of NAME's exact shape (its solid shape, or its turned box)",
            "expect near red door 1.5",
        ),
        line("standing-on", "standing-on NAME", "the walking body stands on NAME", "expect standing-on lift"),
        line("focus", "focus PATH", "the UI button PATH has the focus", "expect focus menu/play"),
        line("visible", "visible PATH", "the UI screen or element PATH is shown", "expect visible pause"),
        line("hidden", "hidden PATH", "the UI screen or element PATH is not shown", "expect hidden pause"),
        line(
            "text",
            "text PATH \"TEXT\"",
            "the UI element PATH shows TEXT (values filled in; runs of spaces read as one)",
            "expect text hud/score \"Score: 3\"",
        ),
        line(
            "sound",
            "sound CUE [within N]",
            "the cue started in this step, or in the last N steps (1 to 3600)",
            "expect sound coin within 30",
        ),
        line("silent", "silent", "no voice is playing", "expect silent"),
        line(
            "camera",
            "camera NAME | camera NAME PROPERTY VALUE...",
            "the scene's camera NAME is the live one, or its PROPERTY (as set takes it) is VALUE now",
            "expect camera follow fov 45",
        ),
        line(
            "camera-distance",
            "camera-distance MIN MAX",
            "the live camera is MIN to MAX metres from its target (after any pull-in by walls)",
            "expect camera-distance 1.5 4",
        ),
        line(
            "target-visible",
            "target-visible",
            "nothing solid in the live camera's collides-with layers is between it and its target",
            "expect target-visible",
        ),
        line(
            "object",
            "object NAME PROPERTY VALUE [TOLERANCE]",
            "the object's property (lumel help scene lists them) is VALUE as a scene file writes it; numbers within \
             TOLERANCE (default 0.001; angles in degrees)",
            "expect object door at 0 4.5 -6 0.01",
        ),
        line(
            "log",
            "log \"TEXT\"",
            "a script printed a line containing TEXT, at any step so far",
            "expect log \"gate open\"",
        ),
        line("no-errors", "no-errors", "no script or rule error so far in the run", "expect no-errors"),
        line(
            "value",
            "value NAME \"TEXT\"",
            "a script's named value (set_value) shows as TEXT now (numbers as print writes them)",
            "expect value crates \"2\"",
        ),
        line(
            "scene",
            "scene NAME",
            "the running scene is NAME (from the game's folder, without .scene; load-scene and load switch it)",
            "expect scene rooms/cellar",
        ),
        line(
            "tagged",
            "tagged TAG COUNT",
            "COUNT live objects carry the tag TAG now (templates and objects going this step don't count)",
            "expect tagged enemy 3",
        ),
        line(
            "noise",
            "noise NAME PROPERTY VALUE...",
            "the scene's noise block NAME has its amount, scale, frequency or decay at VALUE now (within 0.01)",
            "expect noise hit amount 0.5",
        ),
    ],
};

/// The whole `lumel help play` text.
pub fn text() -> String {
    crate::help::text("Play scripts (lumel play)", NOTES, &[&START, &FRAMES, &EXPECT])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::script::Script;
    use crate::help::{arms, same_words};

    #[test]
    fn the_help_lists_every_line_the_parser_reads() {
        let lines: Vec<&str> = START.lines.iter().chain(FRAMES.lines).map(|l| l.key).collect();
        same_words("script lines", &lines, &arms(include_str!("script.rs"), "parse"));
        let checks: Vec<&str> = EXPECT.lines.iter().map(|l| l.key).collect();
        same_words("expect checks", &checks, &arms(include_str!("expect.rs"), "parse"));
    }

    #[test]
    fn the_help_names_every_view_and_key() {
        let form = |key: &str| START.lines.iter().chain(FRAMES.lines).find(|l| l.key == key).unwrap();
        for view in crate::render::View::ALL {
            assert!(form("view").form.split(['|', ' ']).any(|w| w == view.name()), "view {}", view.name());
        }
        for toggle in crate::control::Toggle::ALL {
            let key = format!("{} ", toggle.key_name());
            assert!(form("press").meaning.contains(&key), "press {key}");
        }
        for key in crate::control::Key::ALL {
            assert!(form("hold").meaning.split([' ', '(', ')']).any(|w| w == key.name()), "hold {}", key.name());
        }
        for key in crate::control::UiKey::ALL {
            assert!(form("press").meaning.split([' ', '(', ')']).any(|w| w == key.name()), "press {}", key.name());
        }
    }

    #[test]
    fn every_example_reads_without_an_error() {
        for l in START.lines {
            let walk = if l.key == "walk-state" { "mode walk\n" } else { "" };
            let text = format!("{walk}{}\nwait 1\n", l.example);
            assert!(Script::parse(&text).is_ok(), "{text}: {:?}", Script::parse(&text));
        }
        for l in FRAMES.lines.iter().chain(EXPECT.lines) {
            let text = format!("wait 1\n{}\nwait 1\n", l.example);
            assert!(Script::parse(&text).is_ok(), "{text}: {:?}", Script::parse(&text));
            assert!(l.example.split(' ').any(|w| w == l.key), "{} shows {}", l.example, l.key);
        }
    }
}
