//! `lumel help scene`: every line a scene file can have, from the same
//! words the parser reads (tests below prove the two match).

use crate::help::{line, Section};

/// The notes above the tables.
pub const NOTES: &str = "\
A scene is plain text: one line each, `#` starts a comment (a `#` right before a digit is part of
a name: `coin #3`). Keywords and words like on/off ignore case; names are unique in any case.
File lines go above the first object; then `camera NAME` blocks (their lines follow), then
`object NAME` blocks (their lines follow, each keyword once except trigger and on). `lumel check FILE`
lists every problem with its line and a fix; `lumel format FILE` saves it in the fixed order.
Distances are metres, angles degrees, positions within 100000 of the centre.";

/// The lines above the first object.
pub const FILE: Section = Section {
    title: "File lines",
    lines: &[
        line("lumel", "lumel scene 1", "the header with the format's version, always the first line", "lumel scene 1"),
        line(
            "start",
            "start X Y Z YAW PITCH | start X Y Z look X Y Z",
            "where the camera starts (pitch within 85 degrees), or looking at a point",
            "start 0 1.6 8 0 -10",
        ),
        line("player", "player walk|fly", "how the player moves unless a script says (default fly)", "player walk"),
        line(
            "gravity",
            "gravity X Y Z",
            "what pulls physics bodies, metres a second squared, each within 1000 (default 0 -9.81 0)",
            "gravity 0 -3.7 0",
        ),
        line(
            "push",
            "push NEWTONS",
            "how hard the walking player pushes bodies, 0 to 1000000 (default 800; 0: never)",
            "push 400",
        ),
        line("ui", "ui FILE.ui", "a UI file (menus, HUD) relative to the scene; any number", "ui hud.ui"),
        line(
            "sound",
            "sound NAME FILE.wav|FILE.qoa... [OPTIONS]",
            "a sound cue, files relative to the scene (several: one picked per play); options below",
            "sound chime chime.wav pitch 0.9 1.1",
        ),
        line(
            "bus",
            "bus NAME [PARENT] [volume V] [muted]",
            "a bus of the sound tree under PARENT (default master; master, music, effects and ui are always \
             there), starting at volume V 0 to 1 (default 1); sound lines and commands name it",
            "bus voice effects volume 0.8",
        ),
        line("music", "music CUE", "the cue the scene plays as music, once", "music coin"),
        line(
            "mouse",
            "mouse X [Y] [invert-x] [invert-y]",
            "degrees the view turns per mouse count across (X) and up and down (Y, default X), above 0 to 100 \
             (default about 0.29); where the mouse-sensitivity, mouse-invert-x and mouse-invert-y values start",
            "mouse 0.2 0.15 invert-y",
        ),
        line(
            "blend",
            "blend SECONDS [CURVE] | blend FROM TO SECONDS [CURVE]",
            "how long a switch between cameras takes, 0 to 60 (default 0.5; 0 cuts); FROM/TO name cameras \
             or * for any, the most specific rule wins; CURVE: smooth (default), linear, in, out, in-out (the \
             arriving camera's blend-exp is their power) or cut (at once); the arriving camera's blend-space \
             says what it moves through",
            "blend follow * 1 out",
        ),
        line(
            "bind",
            "bind INPUT [release] ACTION... | bind KEY move MOVE | bind KEY none",
            "INPUT (a key a-z 0-9 f1-f12 space enter tab backspace shift ctrl alt up down left right, mouse-left \
             mouse-right mouse-middle mouse-4 mouse-5, wheel, mouse-x, mouse-y) runs ACTION: a command (object \
             lines set to stop-track), camera NAME, or a UI action; axes take only add (scaled by notches or \
             counts); move: while KEY is held the player makes MOVE (forward back left right jump down run \
             turn-left turn-right look-up look-down; by default W S A D Space Q Shift and the arrows; jump rises \
             while flying); none: KEY does nothing; a bound key loses its default job; repeatable",
            "bind e move jump",
        ),
        line(
            "cursor",
            "cursor locked|free",
            "locked: hidden and kept in the window, every move turns the view (default free)",
            "cursor locked",
        ),
        line(
            "timer",
            "timer NAME SECONDS [repeat]",
            "fires SECONDS (above 0 to 3600) after the start, and again every SECONDS with repeat; one-word name",
            "timer drop 2 repeat",
        ),
        line(
            "on",
            "on start|timer NAME|event NAME COMMAND",
            "a rule of the scene: runs COMMAND when the scene begins, the timer fires or the event is sent",
            "on timer clock spawn door",
        ),
        line(
            "script",
            "script FILE.script",
            "the scene's own script (relative to the scene file; lumel help script): it hears every event",
            "script scripts/game.script",
        ),
        line(
            "script-budget",
            "script-budget INSTRUCTIONS",
            "what all scripts may run in one step, 1000 to 100000000 (default 200000); past it a handler stops \
             with an error and the game goes on",
            "script-budget 500000",
        ),
        line(
            "game",
            "game NAME",
            "the game this scene is part of: its saves go in Saved Games\\Lumel\\NAME (default: the scene's folder \
             name); the first scene's line decides",
            "game Coin Hunt",
        ),
        line(
            "save-version",
            "save-version N",
            "the version saves written in this scene get (whole number, default 0); on_save_loaded hands a loaded \
             file's, so a script can upgrade an old save",
            "save-version 2",
        ),
        line(
            "value",
            "value NAME START [keep]",
            "a named game value at the start (number, \"text\" or true/false; UI labels show {NAME}); keep: it \
             carries over to every scene loaded after this one, and through restarts",
            "value coins 0 keep",
        ),
        line(
            "walkmap",
            "walkmap [radius R] [height H] [climb C] [slope DEGREES] [cell C] | walkmap avoid TAG... | walkmap cost \
             TAG N",
            "the scene's walk map, for route(), reachable() and closest_walkable(): built from its solids (not \
             walkers or bodies) for a walker this size, in columns C wide (defaults 0.35 1.8 0.3 45 0.25); rebuilt \
             where a solid tagged blocker moves, between steps; routes never step on avoid tags and pay N times \
             plain ground (2 to 255) on cost tags; shot --view walkmap draws it",
            "walkmap radius 0.4 cell 0.2",
        ),
        line(
            "camera",
            "camera NAME",
            "starts a camera block (one-word name); the live camera is the highest priority, ties the first",
            "camera room",
        ),
        line(
            "track",
            "track NAME",
            "starts a track block (one-word name, track lines below) after the cameras: keyframes moving one \
             camera's numbers",
            "track intro",
        ),
        line(
            "path",
            "path NAME",
            "starts a path block above the cameras (one-word name, point lines below): a smooth curve through its \
             points that a fixed camera with path NAME rides; within a camera block path NAME is that camera's line",
            "path rail",
        ),
        line(
            "noise",
            "noise NAME",
            "starts a noise block above the objects (one-word name, noise lines below): smooth noise added on top \
             of one number property of a camera, an object or the scene; camera shake, a light's flicker, sway",
            "noise hit",
        ),
        line(
            "point",
            "point X Y Z [ROLL]",
            "inside a path: the next point the curve passes through, and the roll in degrees a camera there takes, \
             -360 to 360 (default 0); two or more a path",
            "point 0 4 -12 10",
        ),
        line(
            "object",
            "object NAME",
            "starts an object block; the name may have spaces but not be only digits",
            "object red ball",
        ),
    ],
};

/// The lines of a `camera NAME` block.
pub const CAMERA: Section = Section {
    title: "Camera lines (inside camera NAME; check warns about lines the mode doesn't use)",
    lines: &[
        line(
            "mode",
            "mode first-person|orbit|fixed|top-down",
            "required: at the eyes, behind the target, standing still, or an orbit looking down",
            "mode orbit",
        ),
        line(
            "target",
            "target player|NAME",
            "what orbit and top-down follow, or the object a fixed camera rides (default player)",
            "target player",
        ),
        line(
            "turn-with",
            "turn-with on|off",
            "turn with the target's heading: orbit stays behind it, a riding fixed camera turns with it",
            "turn-with on",
        ),
        line("at", "at X Y Z", "where a fixed camera stands (fixed: required)", "at 0 5 10"),
        line("look", "look X Y Z", "the point a fixed camera looks at (fixed: this or look-at)", "look 0 0 0"),
        line("look-at", "look-at NAME", "the object whose centre a fixed camera looks at", "look-at door"),
        line("distance", "distance D", "metres behind the pivot, 0 to 1000 (default 4; top-down 12)", "distance 5"),
        line("height", "height H", "pivot above the target's feet, -100 to 100 (default 1.6)", "height 1.8"),
        line("shoulder", "shoulder S", "metres to the side, -100 to 100 (default 0)", "shoulder 0.5"),
        line(
            "offset",
            "offset RIGHT UP BACK",
            "the pivot's place from the target in its own axes, each -100 to 100 (in place of shoulder and \
             height: offset S H 0)",
            "offset 0.5 1.6 0",
        ),
        line(
            "rotate",
            "rotate YAW PITCH ROLL",
            "turns the view on top of where it looks, degrees within 360 (roll tilts the picture)",
            "rotate 0 0 10",
        ),
        line(
            "pitch",
            "pitch [START] MIN MAX",
            "look limits in degrees, within 85 (default orbit -70 to 70; top-down a fixed -60); START is set \
             on going live",
            "pitch -10 -60 60",
        ),
        line("fov", "fov DEGREES", "vertical field of view, 1 to 170 (default 60)", "fov 70"),
        line(
            "smooth",
            "smooth HALF-LIFE | smooth RIGHT UP BACK",
            "seconds the pivot takes to close half the gap, 0 to 10 (default 0: exact); three numbers give the \
             view's right, up and back axes their own (a slow UP keeps jumps off the screen)",
            "smooth 0.1 0.4 0.1",
        ),
        line(
            "collide",
            "collide RADIUS",
            "ball swept for walls, 0 to 10 (default 0.2; fixed 0; 0 never pulls in)",
            "collide 0.3",
        ),
        line("ease-out", "ease-out SECONDS", "time to move back out after a wall, 0 to 60 (default 0.5)", "ease-out 1"),
        line("hold", "hold SECONDS", "time held in after a wall goes, 0 to 60 (default 0.2)", "hold 0.3"),
        line(
            "fade-near",
            "fade-near METRES",
            "the player's body hides when the view is this close, 0 to 100 (default 0.4)",
            "fade-near 0.5",
        ),
        line(
            "priority",
            "priority N",
            "whole number within 1000000; the highest starts live (default 0)",
            "priority 2",
        ),
        line(
            "projection",
            "projection perspective|orthographic",
            "orthographic: parallel rays, sizes don't shrink with distance (default perspective)",
            "projection orthographic",
        ),
        line(
            "ortho-size",
            "ortho-size HEIGHT",
            "metres an orthographic picture shows top to bottom, 0.01 to 100000 (default 10)",
            "ortho-size 24",
        ),
        line("near", "near METRES", "nothing closer is drawn, 0.001 to 1000, below far (default 0.1)", "near 0.05"),
        line("far", "far METRES", "nothing farther is drawn, 0.01 to 100000 (default 500)", "far 2000"),
        line(
            "viewport",
            "viewport X Y WIDTH HEIGHT",
            "the part of the window it draws in, fractions 0 to 1 from the top-left (default 0 0 1 1)",
            "viewport 0.7 0.05 0.25 0.35",
        ),
        line("show", "show on|off", "drawn every frame in its viewport even when not live (default off)", "show on"),
        line(
            "order",
            "order N",
            "which drawn camera goes on top: higher over lower, ties the live one then file order (default 0)",
            "order 1",
        ),
        line("hide", "hide LAYER...", "objects in these layers aren't drawn by this camera", "hide roof"),
    ],
};

/// The lines of an `object NAME` block.
pub const OBJECT: Section = Section {
    title: "Object lines (inside object NAME; looks and places first, then parts from spin on)",
    lines: &[
        line("shape", "shape SHAPE", "what it looks like (shapes below); without one it is not drawn", "shape box"),
        line("at", "at X Y Z", "its centre", "at 0 1 -2"),
        line("size", "size S | size X Y Z", "scale, above 0 to 10000 (a box is 1 m a side)", "size 2 1 2"),
        line("turn", "turn X Y Z", "rotation in degrees about X, Y and Z", "turn 0 45 0"),
        line("color", "color R G B", "base color, each 0 to 1 (multiplies a texture)", "color 1 0.2 0.2"),
        line(
            "checker",
            "checker R G B R G B TILE",
            "world-space checkerboard of two colors, TILE metres a square (above 0 to 10000); not with \
             color or texture",
            "checker 1 1 1 0.2 0.2 0.2 1",
        ),
        line(
            "texture",
            "texture FILE.png",
            "an image relative to the scene (each side at most 4096); missing: a magenta checker and a warning",
            "texture bricks.png",
        ),
        line(
            "tile",
            "tile N | tile U V",
            "how often the texture and finish maps repeat per metre (or per UV unit), above 0 to 10000 (default 1)",
            "tile 2",
        ),
        line(
            "shiny",
            "shiny STRENGTH POWER",
            "old, still read: roughness (2 / (POWER + 2))^(1/4) and reflectance 0.5 x sqrt(STRENGTH), at most 1; \
             strength 0 to 100, power 1 to 10000 (check names the finish lines to write instead)",
            "shiny 0.5 32",
        ),
        line(
            "reflect",
            "reflect AMOUNT",
            "old, still read: raises reflectance to sqrt(AMOUNT / 0.16), at most 1; 0 to 1 (a mirror is metallic 1)",
            "reflect 0.1",
        ),
        line("shadow", "shadow on|off", "whether it casts a shadow (default on)", "shadow off"),
        // The look lines say what the property table says (a test holds them to it).
        line(
            "opacity",
            "opacity AMOUNT",
            "how much it covers what is behind it, 0 to 1 (default 1); below 1 it is drawn see-through, over \
             what is behind it",
            "opacity 0.4",
        ),
        line(
            "shadow-opacity",
            "shadow-opacity AMOUNT",
            "how dark its shadow is, 0 (none) to 1 (default: its opacity, following it until set)",
            "shadow-opacity 0.5",
        ),
        line(
            "order",
            "order N",
            "where it draws among see-through objects, -1000 to 1000: lower first, so higher shows in front; \
             the camera distance only breaks ties (default 0)",
            "order 1",
        ),
        line(
            "solid",
            "solid off|box",
            "not solid, or solid as its turned box (default: boxes, balls, grids, models solid; rings, \
             collectibles, templates not)",
            "solid off",
        ),
        line(
            "layer",
            "layer NAME...",
            "the layers it is in (any names, at most 15 in a scene; without one it is in default): a camera's \
             hide line leaves them out, and collides-with, touched-by and queries read them",
            "layer roof",
        ),
        line(
            "tag",
            "tag NAME...",
            "its tags (any one-word names, any case, at most 256 in a game; repeatable; copies get them): \
             scripts and queries pick objects by them",
            "tag enemy flying",
        ),
        line(
            "light",
            "light point|spot",
            "it gives light from its centre (with a shape or without), moving and turning with it: all round, or a \
             spot along its aim; the light lines below need it",
            "light spot",
        ),
        line("shine", "shine on|off", "whether its light shines (default on)", "shine off"),
        line("light-color", "light-color R G B", "its light's color, each 0 to 1 (default 1 1 1)", "light-color 1 0.8 0.6"),
        line(
            "brightness",
            "brightness CANDELA",
            "its light 1 m away, 0 to 1000000 (default 10); falls off with the distance squared",
            "brightness 40",
        ),
        line(
            "range",
            "range METRES",
            "how far its light reaches, 0 to 10000, fading smoothly to nothing there (default 10)",
            "range 8",
        ),
        line("aim", "aim X Y Z", "where a spot shines, in the object's own turn (default 0 -1 0)", "aim 0 -1 0.2"),
        line(
            "cone",
            "cone INNER OUTER",
            "a spot's full-strength cone and its soft edge, degrees from its aim, 0 to 90, inner at most outer \
             (default 30 45)",
            "cone 25 35",
        ),
        line(
            "light-shadows",
            "light-shadows on|off",
            "objects block a spot's light (at most 8 spots in a scene, cone at most 89; default off)",
            "light-shadows on",
        ),
        line(
            "volumetric",
            "volumetric N",
            "how strongly its light shows in the fog where the scene's fog-light is above 0: beams and glow in \
             the air, with its shadows, 0 to 100; 0 none (default 1)",
            "volumetric 2",
        ),
        line(
            "light-shape",
            "light-shape sphere|disk|rect|tube",
            "what a light with a size gives light from: a ball, a disk or rect panel shining along its aim, or a \
             tube; the light, its highlights on glossy surfaces and (on a spot with light-shadows) its shadows \
             take its shape and soften with its size (default sphere)",
            "light-shape rect",
        ),
        line(
            "light-size",
            "light-size A B",
            "metres: sphere or disk radius A; rect width A, height B; tube length A, radius B. 0 0 (default) is \
             a plain point or spot, drawn exactly as before; brightness stays the candela facing it",
            "light-size 1.2 0.6",
        ),
        line(
            "light-two-sided",
            "light-two-sided on|off",
            "a disk or rect shines from both faces (default off: only along its aim)",
            "light-two-sided on",
        ),
        line(
            "light-roll",
            "light-roll DEGREES",
            "turns a rect or tube round its aim (default 0: width level)",
            "light-roll 45",
        ),
        line(
            "clip",
            "clip NAME [weight 0..1] [speed -100..100] [time SECONDS] [loop on|off]",
            "a clip of its glTF model as it plays from the start: how much it counts in the pose, how fast \
             (negative: backwards), where, and whether it wraps (defaults: weight 1, speed 1, time 0, loop on; \
             clips without a line weigh 0); one line per clip; scripts change them with set_clip",
            "clip walk weight 0.5 speed 1.2",
        ),
        line("spin", "spin X Y Z", "radians a second about each axis, each within 100", "spin 0 1 0"),
        line(
            "mover",
            "mover X Y Z SECONDS [waiting]",
            "slides to X Y Z and back, SECONDS each way (above 0 to 3600); waiting: once, when a trigger \
             starts it",
            "mover 0 3 -2 2",
        ),
        line("collectible", "collectible", "touching it scores 1 and removes it", "collectible"),
        line("kill", "kill", "touching it sends the player back to the start (score kept)", "kill"),
        line(
            "trigger",
            "trigger start|stop|remove NAME | trigger camera CAMERA",
            "touching it starts or stops NAME's mover, removes NAME, or makes CAMERA live; repeatable",
            "trigger remove door",
        ),
        line(
            "spawner",
            "spawner SECONDS MAX NAME",
            "every SECONDS (above 0 to 3600) a copy of the template NAME (\"NAME #N\"), at most MAX (1 to 1000) alive",
            "spawner 2 5 door",
        ),
        line("template", "template", "not drawn or touched itself; spawners copy it", "template"),
        line(
            "sound",
            "sound CUE",
            "the cue played at the object when a collectible, kill or trigger is touched",
            "sound coin",
        ),
        line(
            "emitter",
            "emitter CUE [volume V] [pitch P] [range REF MAX] [bus BUS] [loop on|off]",
            "a cue that plays from the object, following it, while it lives (a copy's too): volume 0 to 4 and \
             pitch 0.25 to 4 times the cue's, range makes it 3D (full to REF m, quieter to MAX), on another bus, \
             looping or not instead of as the cue says",
            "emitter coin volume 0.5 range 2 20 loop on",
        ),
        line(
            "set",
            "set camera|object NAME PROPERTY VALUE... [SECONDS]",
            "touching it sets a property (an object's: below; self is this one), eased over SECONDS; a camera's: (fov, distance, offset, rotate, at, look, \
             smooth, collide, ease-out, hold, fade-near, target, look-at, turn-with, projection, ortho-size, near, \
             far, viewport, show, order, hide, exposure, tonemap, white-balance, tint, auto-exposure, \
             exposure-min, exposure-max, adapt-up, adapt-down, meter-target, bloom, bloom-radius, cdl-slope, \
             cdl-offset, cdl-power, contrast, lift, gamma, gain, shadows-tint, midtones-tint, highlights-tint, \
             shadows-end, highlights-start, split-shadows, split-highlights, split-balance, saturation, dither, \
             vignette, vignette-smoothness, vignette-roundness, vignette-center, natural-vignette, \
             chromatic-aberration, grain, grain-response, grain-size, distortion, distortion-tangential, \
             distortion-scale, panini, panini-squeeze, anti-aliasing, taa-feedback, taa-sharpen, depth-of-field, \
             f-stop, focus-distance, autofocus, autofocus-point, aperture-blades, blade-rotation, max-blur, \
             dof-rings, and every building-block line after the film lines; \
             values as its camera line takes them; a number set may end SECONDS EASE, EASE linear, in, out or \
             in-out, else smooth); repeatable",
            "set camera follow fov 40 0.5",
        ),
        line(
            "add",
            "add camera NAME PROPERTY AMOUNT...",
            "touching it adds to a number property (kept in its range); repeatable",
            "add camera follow distance 1",
        ),
        line("play-track", "play-track NAME", "touching it plays the track NAME from its start", "play-track sweep"),
        line("stop-track", "stop-track NAME", "touching it stops the track NAME where it is", "stop-track sweep"),
        line(
            "play-sound",
            "play-sound CUE [at X Y Z | at NAME] [volume V] [pitch P] [bus BUS] [loop on|off]",
            "touching it starts CUE (as a script's play_sound; at self: from the object)",
            "play-sound coin at self",
        ),
        line(
            "stop-sound",
            "stop-sound CUE [SECONDS]",
            "touching it fades every playing sound of CUE out over SECONDS (default 0) and ends it",
            "stop-sound coin 0.5",
        ),
        line(
            "body",
            "body",
            "a physics body: falls, stacks, is pushed (as a ball if it is one, else its turned box); turn and \
             spin set how it starts; not with mover",
            "body",
        ),
        line("mass", "mass KG", "a body's mass, above 0 to 1000000 (default 100 kg a cubic metre)", "mass 20"),
        line(
            "bounce",
            "bounce AMOUNT",
            "0 to 1: how much of a hit's speed comes back (default 0; a pair takes the higher)",
            "bounce 0.5",
        ),
        line(
            "friction",
            "friction AMOUNT",
            "0 to 2: grip against sliding, on bodies and solids (default 0.6; a pair takes sqrt(a x b))",
            "friction 0.1",
        ),
        line(
            "on",
            "on EVENT COMMAND",
            "runs COMMAND when EVENT happens to this object (events and commands below); repeatable, in order",
            "on touched set object self color 1 0 0",
        ),
        line(
            "script",
            "script FILE.script",
            "its own script (self = this object; each copy of it runs its own): it hears this object's events \
             and the scene-wide ones",
            "script scripts/door.script",
        ),
        line(
            "walker",
            "walker [height H] [radius R] [step S] [slope DEGREES] [gravity G]",
            "it walks: an upright capsule (centre at the object's) moved each step at the velocity its walk \
             property wants, sliding along walls, up steps to S, on slopes to DEGREES, falling at G; solid to the \
             player and other walkers (default height 1.8 radius 0.35 step 0.3 slope 45 gravity 20)",
            "walker height 1.2 radius 0.3",
        ),
        line(
            "visible",
            "visible on|off",
            "drawn or not (the property visible); hidden, it is still solid and touched. Hides a placed piece's \
             part: PART.visible off",
            "visible off",
        ),
        line(
            "parent",
            "parent NAME",
            "it hangs from NAME (an object, or a placed piece's part: door3.panel) and moves and turns with it; \
             its at and turn are measured from NAME, its size is its own. A physics body or walker is only \
             placed so at the start",
            "parent door",
        ),
        line(
            "use",
            "use FILE.piece",
            "it places that piece (relative to this file; Pieces below): its lines apply to the piece's root, \
             PART.LINE lines to its parts",
            "use pieces/door.piece",
        ),
    ],
};

/// Piece files and the lines that place them (`pieces.rs`).
pub const PIECES: Section = Section {
    title: "Pieces (.piece files: reusable objects, placed with use)",
    lines: &[
        line(
            "lumel",
            "lumel piece 1",
            "the header of a piece file, then only object blocks; the first is the root, where the piece is \
             placed; every other object hangs from the root or from the object its parent line names; names \
             are one word without dots; paths are relative to the piece file",
            "lumel piece 1",
        ),
        line(
            "use",
            "object NAME + use FILE.piece",
            "places the piece: the root is called NAME, its parts NAME.PART (door3.panel); NAME is one word \
             without dots; a piece's root may use another piece (a variant), any part may (nesting, at most 8 \
             deep, no loops). An edit to the piece file reaches every placement",
            "use pieces/door.piece",
        ),
        line(
            "PART.LINE",
            "PART.LINE VALUE...",
            "on an object with use: replaces that one line of the part (any object line but use and parent; a \
             line that may repeat, like tag or on, is added); a nested part by its path: door.panel.color. It \
             always wins, and is kept even if the piece says the same (check warns)",
            "panel.color 0.8 0.2 0.2",
        ),
        line(
            "spawn",
            "spawn FILE.piece [at X Y Z]",
            "a new copy while the game runs (a command, or spawn(\"FILE.piece\", at) in a script; the path from \
             the scene's folder, written out so the scene readies it): named STEM@N in spawn order (door@1, \
             door@1.panel); part(obj, \"hinge\") in a script reaches a part",
            "spawn pieces/door.piece at 0 0 -4",
        ),
        line(
            "move-piece",
            "lumel move-piece OLD.piece NEW.piece",
            "moves a piece file and rewrites every use line, spawn and path naming it in the scenes, pieces \
             and scripts under the current folder; one JSON line",
            "lumel move-piece pieces/door.piece parts/door.piece",
        ),
    ],
};

/// The lines of a `track NAME` block.
pub const TRACK: Section = Section {
    title: "Track lines (inside track NAME; each property's keys in time order)",
    lines: &[
        line(
            "camera",
            "camera NAME",
            "the camera it moves (a track has this, a moves or a scene line)",
            "camera follow",
        ),
        line(
            "moves",
            "moves NAME",
            "the object it moves instead (above the keys; they take what set object sets: at, color, visible, \
             light...)",
            "moves lift",
        ),
        line(
            "scene",
            "scene",
            "it moves the scene's own properties instead (above the keys: sun-angle, sun-brightness, fog...)",
            "scene",
        ),
        line("loop", "loop", "start again at the end (else it plays once and stops)", "loop"),
        line("playing", "playing", "plays from the scene's start (else play-track starts it)", "playing"),
        line(
            "key",
            "key SECONDS PROPERTY VALUE... [EASE]",
            "at SECONDS (0 to 3600) PROPERTY is VALUE; numbers blend into it with EASE (linear, in, out, in-out), \
             a switch or a name changes at it",
            "key 2 fov 45 in-out",
        ),
    ],
};

/// The words after `on`: the one event table's events an `on` line can
/// wait for (`game::events`, which scripts' handlers read too), and `event NAME`.
pub fn events() -> Section {
    let table = crate::game::events::EVENTS.iter().filter(|e| e.line);
    let forms = table.map(|e| {
        let form = if e.narrow.is_empty() { e.name.to_string() } else { format!("{} {}", e.name, e.narrow) };
        let whose = if e.about == crate::game::events::About::Object { " (in its object)" } else { "" };
        let meaning = format!("{}{whose}", e.meaning);
        line(e.name, Box::leak(form.into_boxed_str()), Box::leak(meaning.into_boxed_str()), e.example)
    });
    let own = line(
        "event",
        "event NAME",
        "an emit NAME command (or a script, or the game's code) sent NAME",
        "on event open start door",
    );
    let lines: Vec<crate::help::Line> = forms.chain([own]).collect();
    let title = "Events (after on; the same events scripts handle as on_EVENT; self is the object the event is \
                 about, other the one that caused it)";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// Every command (`control::command`): what `on` lines, touching an object,
/// `bind` lines, UI actions and play scripts run.
pub const COMMANDS: Section = Section {
    title: "Commands (after on EVENT, in an object, a bind line or a UI action; NAME may be self in an object's \
            lines, other in on spawned/destroyed/event)",
    lines: &[
        line(
            "set",
            "set camera|object|noise NAME PROPERTY VALUE... [SECONDS [EASE]] | set scene PROPERTY VALUE... \
             [SECONDS [EASE]] | set value NAME [TEXT...] | set player at X Y Z | turn YAW PITCH | velocity X Y Z \
             | mode walk|fly | start X Y Z YAW PITCH | start here | set bus NAME volume V [SECONDS [EASE]] | set \
             bus NAME muted on|off",
            "sets a property (camera and noise ones above, the scene's and objects' below) now, or over SECONDS (0 \
             to 600); \
             an object's or the scene's with EASE linear (default), in, out or in-out, starting from where it is; \
             set value sets a named value (scripts' value(NAME), UI {NAME}), a number if TEXT reads as one; set \
             player acts at once: at puts the eyes there (a teleport), turn faces it (degrees), velocity is the \
             walking body's speed in m/s (upwards it leaves the ground), mode walks or flies, start is where a kill \
             or a fall sends it (here: where it is now, a checkpoint); how it moves is the scene's player-* \
             properties; set bus sets a sound bus's volume 0 to 1 (as scripts' set_bus) or mutes it, keeping \
             its volume",
            "set player start here",
        ),
        line(
            "add",
            "add camera|object|noise NAME PROPERTY AMOUNT... [from OBJECT INNER OUTER] | add scene PROPERTY \
             AMOUNT... | add player at|turn|velocity AMOUNT... | add bus NAME volume AMOUNT",
            "adds to a number property now, kept in its range (a bound wheel or mouse scales it); a camera's or \
             noise's from OBJECT INNER OUTER adds all of it within INNER m of the object, none past OUTER; add \
             player velocity 0 8 0 is a jump pad",
            "add object door turn 0 15 0",
        ),
        line("play-track", "play-track NAME", "plays the track NAME from its start", "play-track sweep"),
        line("stop-track", "stop-track NAME", "stops the track NAME where it is", "stop-track sweep"),
        line(
            "play-sound",
            "play-sound CUE [at X Y Z | at NAME] [volume V] [pitch P] [bus BUS] [loop on|off]",
            "starts CUE as a script's play_sound does (a handle scripts reach): from a point or where NAME is \
             (else as the cue says), volume 0 to 4 and pitch 0.25 to 4 times the cue's, on another bus, looping \
             or not",
            "play-sound coin at self pitch 1.2",
        ),
        line(
            "stop-sound",
            "stop-sound CUE [SECONDS]",
            "every playing sound of CUE fades out over SECONDS (0 to 600, default 0) and ends",
            "stop-sound coin 1",
        ),
        line(
            "spawn",
            "spawn TEMPLATE [at X Y Z | at NAME]",
            "a copy of TEMPLATE (\"TEMPLATE #N\") at its own place, a point or where NAME is",
            "spawn door at 0 5 0",
        ),
        line(
            "destroy",
            "destroy NAME",
            "removes NAME and what is attached to it, at the end of the step",
            "destroy door",
        ),
        line(
            "attach",
            "attach NAME to PARENT",
            "NAME moves, turns and scales with PARENT from now on, keeping where it is",
            "attach door to thing",
        ),
        line("detach", "detach NAME", "NAME stays where it is and moves on its own again", "detach door"),
        line("start", "start NAME", "starts NAME's mover", "start door"),
        line("stop", "stop NAME", "stops NAME's mover where it is", "stop door"),
        line("use-camera", "use-camera CAMERA", "makes the scene's camera CAMERA the live one", "use-camera follow"),
        line(
            "emit",
            "emit NAME",
            "sends the event NAME to every on event NAME line and script on_NAME (one word)",
            "emit open",
        ),
        line(
            "load-scene",
            "load-scene NAME",
            "at the end of the step, the scene NAME (relative to this scene's folder, .scene may be left off) \
             replaces this one; only keep values carry over (the last request in a step wins)",
            "load-scene rooms/cellar",
        ),
        line(
            "restart-scene",
            "restart-scene",
            "at the end of the step, this scene starts again from its file; only keep values carry over",
            "restart-scene",
        ),
        line(
            "bind",
            "bind INPUT [release] ACTION...",
            "a binding joins the scene's bind lines from now on (until the scene changes), as one would: an \
             options screen remaps a move with unbind move MOVE, then bind KEY move MOVE",
            "bind e move jump",
        ),
        line(
            "unbind",
            "unbind INPUT | unbind move MOVE",
            "INPUT's bind lines go and it does its default job again; move MOVE: no button makes MOVE, its default \
             one included",
            "unbind move jump",
        ),
        line(
            "start-timer",
            "start-timer NAME SECONDS [repeat]",
            "timer NAME sends timer NAME in SECONDS (0 to 3600; every SECONDS with repeat); a timer so \
             called, the scene's too, starts again",
            "start-timer wave 30 repeat",
        ),
        line("stop-timer", "stop-timer NAME", "timer NAME stops", "stop-timer wave"),
    ],
};

/// The camera block's lines: [`CAMERA`], then its film lines and its
/// building blocks from their lists (`control::film_value`, `control::rig_value`).
fn camera() -> Section {
    use crate::control::command::{FilmValue, RigValue};
    let film = FilmValue::ALL.iter().map(|p| {
        let (form, meaning, example) = p.help();
        line(p.name(), form, meaning, example)
    });
    let blocks = RigValue::ALL.iter().map(|p| {
        let (form, meaning, example) = p.help();
        line(p.name(), form, meaning, example)
    });
    let lines: Vec<crate::help::Line> = CAMERA.lines.iter().copied().chain(film).chain(blocks).collect();
    Section { title: CAMERA.title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// The properties `set object` changes and `expect object` checks, from the one list.
fn properties() -> Section {
    use crate::control::command::ObjectValue;
    let lines: Vec<crate::help::Line> =
        ObjectValue::ALL.iter().map(|p| line(p.name(), p.form(), p.meaning(), "")).collect();
    let title = "Object properties (set object NAME ..., expect object NAME ...; at, turn and spin are now)";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// The scene's own properties: file lines above the first object, `set scene`, `expect scene`, from the one list.
fn scene_properties() -> Section {
    use crate::control::command::SceneValue;
    let lines: Vec<crate::help::Line> =
        SceneValue::ALL.iter().map(|p| line(p.name(), p.form(), p.meaning(), "")).collect();
    let title = "Scene properties (file lines above the first object, each once; set scene PROPERTY VALUE... \
                 [SECONDS [EASE]], add scene, expect scene PROPERTY VALUE..., a track's scene keys; scripts: \
                 get_scene, set_scene)";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// The words after `shape`.
pub const SHAPES: Section = Section {
    title: "Shapes (after shape)",
    lines: &[
        line("box", "box", "a cube, 1 m a side", "shape box"),
        line(
            "ball",
            "ball [RINGS SEGMENTS]",
            "a ball of radius 1; detail rings 2 to 512, segments 3 to 1024 (default 32 64)",
            "shape ball 16 32",
        ),
        line(
            "ring",
            "ring [THICKNESS [RINGS SIDES]]",
            "a ring of radius 1, thickness above 0 below 1 (default 0.35); detail 3 to 1024 each (default 64 32)",
            "shape ring 0.2",
        ),
        line(
            "grid",
            "grid REACH CELLS",
            "a flat grid reaching REACH m each way (above 0 to 100000), CELLS 1 to 1024 a side",
            "shape grid 10 20",
        ),
        line(
            "model",
            "model FILE.obj|.gltf|.glb",
            "a model file relative to the scene. An .obj is fitted to 1 m on its longest side. A glTF (.glb, or \
             .gltf with its .bin and images) keeps its size in metres, its origin and its materials: base color \
             and PNG or JPEG image, metallic, roughness, emissive (with its strength), ior as reflectance, both \
             sides; color tints it, texture and finish lines replace its own; check lists what it draws without",
            "shape model ship.glb",
        ),
    ],
};

/// The lines of a `noise NAME` block, its numbers from the one list (`NoiseValue`).
fn noise() -> Section {
    use crate::control::noise_command::NoiseValue;
    let drives = line(
        "drives",
        "drives camera NAME PROPERTY | drives object NAME PROPERTY | drives scene PROPERTY",
        "the number property it moves (its first three numbers at most); the noise goes on top of whatever sets \
         that property, so set, tracks and scripts still move it; on a body's at or turn it places it as set does",
        "drives camera follow rotate",
    );
    let example = |p: NoiseValue| match p {
        NoiseValue::Amount => "amount 0",
        NoiseValue::Scale => "scale 2 2 4",
        NoiseValue::Frequency => "frequency 12",
        NoiseValue::Decay => "decay 0.3",
    };
    let values = NoiseValue::ALL.iter().map(|&p| line(p.name(), p.form(), p.meaning(), example(p)));
    let seed = line(
        "seed",
        "seed N",
        "which noise, a whole number (default 0): two blocks with one seed move alike",
        "seed 3",
    );
    let lines: Vec<crate::help::Line> = std::iter::once(drives).chain(values).chain(std::iter::once(seed)).collect();
    let title =
        "Noise lines (inside noise NAME; shown value = value + scale x amount x noise-scale x noise; set noise \
                 NAME PROPERTY VALUE... [SECONDS [EASE]], add noise NAME PROPERTY AMOUNT... [from OBJECT INNER OUTER]; \
                 scripts: get_noise, set_noise)";
    Section { title, lines: Box::leak(lines.into_boxed_slice()) }
}

/// The whole `lumel help scene` text.
pub fn text() -> String {
    // Made once: their lines live as long as the program, so each call would leak them again.
    static MADE: std::sync::OnceLock<(Section, Section, Section, Section, Section)> = std::sync::OnceLock::new();
    let &(props, scene, camera, noise, events) =
        MADE.get_or_init(|| (properties(), scene_properties(), camera(), noise(), events()));
    let particles = super::particles::help();
    let finish = super::finish::help();
    let contact = super::views::contact_help();
    let sections = [
        &FILE,
        &camera,
        &noise,
        &TRACK,
        &OBJECT,
        &finish,
        &particles,
        &contact,
        &events,
        &COMMANDS,
        &scene,
        &props,
        &SHAPES,
        &PIECES,
        &crate::audio::CUE_HELP,
    ];
    crate::help::text("Scene files (.scene)", NOTES, &sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::help::{arms, same_words};

    fn keys(section: &Section) -> Vec<&'static str> {
        section.lines.iter().map(|l| l.key).collect()
    }

    #[test]
    fn the_look_lines_say_what_the_property_table_says() {
        for p in crate::scene_file::LOOK_LINES {
            let l = OBJECT.lines.iter().find(|l| l.key == p.name()).expect("a help line");
            assert_eq!((l.form, l.meaning), (p.form(), p.meaning()), "{}", p.name());
        }
    }

    #[test]
    fn the_help_lists_every_line_the_parser_reads() {
        same_words("file lines", &keys(&FILE), &arms(include_str!("parse.rs"), "content"));
        // Film lines are read from their list (`FilmValue::from_name`), not by literal arms.
        let mut read = arms(include_str!("camera.rs"), "camera_prop");
        read.extend(crate::control::command::FilmValue::ALL.iter().map(|p| p.name().to_string()));
        // So are the building blocks (`RigValue::from_name`).
        let blocks: Vec<String> = crate::control::command::RigValue::ALL.iter().map(|p| p.name().to_string()).collect();
        read.extend(blocks.iter().cloned());
        same_words("camera lines", &keys(&camera()), &read);
        same_words("track lines", &keys(&TRACK), &arms(include_str!("track.rs"), "track_line"));
        let set = OBJECT.lines.iter().find(|l| l.key == "set").unwrap();
        for p in crate::control::command::CameraValue::ALL {
            // The building blocks are listed once, as camera lines; the set line points there.
            let listed = match p {
                crate::control::command::CameraValue::Rig(_) => keys(&camera()).contains(&p.name()),
                _ => set.meaning.split([' ', '(', ',', ';']).any(|w| w == p.name()),
            };
            assert!(listed, "set lists {}", p.name());
        }
        assert!(set.meaning.contains("every building-block line"), "the set line points to the building blocks");
        let saved: Vec<String> = crate::scene_file::track::KEYWORDS.iter().map(|k| k.to_string()).collect();
        same_words("track keywords", &keys(&TRACK), &saved);
        let saved: Vec<String> = crate::scene_file::noise::KEYWORDS.iter().map(|k| k.to_string()).collect();
        same_words("noise keywords", &keys(&noise()), &saved);
        same_words("object lines", &keys(&OBJECT), &arms(include_str!("values.rs"), "property"));
        same_words("shapes", &keys(&SHAPES), &arms(include_str!("values.rs"), "shape"));
        let saved: Vec<String> = crate::scene_file::Property::KEYWORDS.iter().map(|k| k.to_string()).collect();
        let object_lines = [
            keys(&OBJECT),
            keys(&super::super::finish::help()),
            keys(&super::super::particles::help()),
            keys(&super::super::views::contact_help()),
        ]
        .concat();
        same_words("object keywords", &object_lines, &saved);
        let saved: Vec<String> = crate::scene_file::CameraProp::every_keyword().map(|k| k.to_string()).collect();
        same_words("camera keywords", &keys(&camera()), &saved);
        // Events: the help is made from the one table, whose rows the parser
        // is checked against (`game::events` tests); each example reads below.
        let commands: Vec<String> = crate::control::command::KEYWORDS.iter().map(|k| k.to_string()).collect();
        same_words("command keywords", &keys(&COMMANDS), &commands);
        let table: Vec<String> = crate::control::command::ObjectValue::ALL.iter().map(|p| p.name().into()).collect();
        same_words("properties", &keys(&properties()), &table);
    }

    #[test]
    fn every_scene_property_is_listed_and_reads_as_a_line_and_a_command() {
        use crate::control::command::{Command, SceneValue};
        let table: Vec<String> = SceneValue::ALL.iter().map(|p| p.name().into()).collect();
        same_words("scene properties", &keys(&scene_properties()), &table);
        for p in SceneValue::ALL {
            let value = p.text(&crate::game::scene_props::default_value(p));
            let (_, problems) = crate::scene_file::parse(&format!("lumel scene 1\n{} {value}\n", p.name()));
            assert!(problems.is_empty(), "{}: {problems:?}", p.name());
            Command::parse_line(&format!("set scene {} {value}", p.name())).unwrap();
            assert!(text().contains(p.form()), "{}", p.form());
        }
    }

    /// A scene with every name the examples use, the example on its last line.
    fn with(section: &Section, example: &str) -> String {
        let head = "lumel scene 1\nsound coin coin.wav\ntimer clock 1\npath rail\npoint 0 1 0\npoint 4 1 0\n\
                    camera follow\nmode orbit\n";
        let (tracks, objects) = (
            "track sweep\ncamera follow\nkey 0 fov 60\n",
            "object door\nshape box\nobject cart\nobject statue\nobject yard\n",
        );
        let tail = format!("{tracks}{objects}");
        let mode = if example.starts_with("mode") { "" } else { "mode orbit\n" };
        match section.title {
            t if t == FILE.title && example.starts_with("lumel") => example.to_string(),
            t if t == FILE.title && example.starts_with("path") => {
                format!("lumel scene 1\n{example}\npoint 0 1 0\npoint 1 1 0\n")
            }
            t if t == FILE.title && example.starts_with("point") => {
                format!("lumel scene 1\npath other\npoint 5 5 5\n{example}\n")
            }
            t if t == FILE.title && example.starts_with("camera") => format!("{head}{example}\nmode orbit\n{tail}"),
            t if t == FILE.title && example.starts_with("track") => {
                format!("{head}{example}\ncamera follow\nkey 0 fov 60\n{tail}")
            }
            t if t == FILE.title && example.starts_with("noise") => {
                format!("{head}{example}\ndrives camera follow fov\n{tail}")
            }
            t if t == FILE.title && example.starts_with("object") => format!("{head}{tracks}{example}\n{objects}"),
            t if t.starts_with("Noise lines") => {
                let drives = if example.starts_with("drives") { "" } else { "drives scene sun-angle\n" };
                format!("{head}noise other\n{drives}{example}\n{tail}")
            }
            t if t == FILE.title => format!("{head}{example}\n{tail}"),
            t if t == CAMERA.title => format!("{head}camera other\n{mode}{example}\n{tail}"),
            t if t == TRACK.title && example.starts_with("moves") => {
                format!("{head}track other\n{example}\nkey 0 at 0 1 0\n{tail}object lift\nshape box\n")
            }
            t if t == TRACK.title && example == "scene" => {
                format!("{head}track other\n{example}\nkey 0 sun-brightness 1\n{tail}")
            }
            t if t == TRACK.title => {
                let camera = if example.starts_with("camera") { "" } else { "camera follow\n" };
                let key = if example.starts_with("key") { "" } else { "key 0 fov 60\n" };
                format!("{head}track other\n{camera}{key}{example}\n{tail}")
            }
            t if t == COMMANDS.title => format!("{head}{tail}object thing\non touched {example}\n"),
            _ => format!("{head}{tail}object thing\n{example}\n"),
        }
    }

    #[test]
    fn every_example_reads_without_an_error() {
        let (particles, finish) = (super::super::particles::help(), super::super::finish::help());
        let (contact, noise) = (super::super::views::contact_help(), noise());
        for section in
            [&FILE, &camera(), &noise, &TRACK, &OBJECT, &finish, &particles, &contact, &events(), &COMMANDS, &SHAPES]
        {
            for l in section.lines {
                assert!(l.form.split(['|', ' ', '[']).any(|w| w == l.key), "{}: the form shows the key", l.form);
                assert!(l.example.split(' ').any(|w| w.eq_ignore_ascii_case(l.key)), "{}: shows {}", l.example, l.key);
                let text = with(section, l.example);
                let (_, problems) = crate::scene_file::parse(&text);
                let errors: Vec<_> = problems.iter().filter(|p| p.error).collect();
                assert!(errors.is_empty(), "{:?} in\n{text}\n{errors:?}", l.example);
            }
        }
        assert!(text().contains("Sound options"), "the shared sound options are in the scene's help");
    }
}
