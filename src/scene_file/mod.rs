//! Scene files: a world as plain text that people and agents write, diff and
//! check. This module owns the format: reading it (`parse`, every problem with
//! its line and a fix), writing it back in one fixed order (`write`), and
//! turning it into a [`Scene`](crate::scene::Scene) and its cameras (`build`). What the parts do
//! while the game runs belongs to the engine's step, not here.
//!
//! ```text
//! # comments start with # and stay with the line below them (or the line they end)
//! lumel scene 1                        header with the format's version, always first
//! start X Y Z YAW PITCH                where the camera starts, angles in degrees, or
//! start X Y Z look X Y Z               ...looking at a point (optional, before the first object)
//! player walk | player fly             how the player moves by default (optional, before the first object)
//! gravity X Y Z                        what pulls physics bodies, m/s^2 (default 0 -9.81 0)
//! push NEWTONS                         how hard the walking player pushes bodies (default 800)
//! sun on|off   sun-angle TURN HEIGHT   sun-color R G B   sun-brightness N   sun-shadows on|off
//! ambient-color R G B   ambient-brightness N   sky-color R G B   horizon-color R G B
//! ground-color R G B   fog-density N   the scene's own properties, each once, before the first
//!                                      object (`control::scene_value` has their ranges; `set scene`
//!                                      changes them while it runs, `game::scene_props`)
//! ui FILE.ui                           a UI file (menus, HUD) relative to the scene; any number,
//!                                      before the first object (`crate::ui` owns the format)
//! sound NAME FILE.wav... [OPTIONS]     a sound cue (before the first object; options in
//!                                      `crate::audio`'s cues notes: volume, pitch, bus, 3d, loop...)
//! bus NAME [PARENT] [volume V] [muted] a bus of the sound tree under PARENT (default master;
//!                                      master, music, effects, ui always there; before the first object)
//! music CUE                            the cue the scene plays as music (before the first object)
//! mouse X [Y] [invert-x] [invert-y]    degrees the view turns per mouse count (default about 0.29)
//! blend SECONDS                        how long a switch between cameras takes (default 0.5; 0 cuts)
//! blend FROM TO SECONDS                for one pair of cameras (`*` = any); the most specific wins
//! bind INPUT [release] ACTION...       a key, mouse button, mouse-x, mouse-y or the wheel runs a
//!                                      command, `camera NAME` or a UI action (`control::bind`;
//!                                      no bind lines: the default controls, as always)
//! cursor locked|free                   locked: hidden and every mouse move turns the view
//! timer NAME SECONDS [repeat]          fires once (or every SECONDS) from the start (before the first object)
//! on start|timer NAME|event NAME COMMAND   a rule of the scene (before the first object; the
//!                                      events are in `rules.rs`, the commands in `control::command`)
//! script FILE.script                   the scene's own script (before the first object; `lumel help script`)
//! script-budget INSTRUCTIONS           what all scripts may run in one step (default 200000)
//! game NAME   save-version N   value NAME START [keep]   the game the scene is part of, its
//!                                      saves and named values (`game_lines.rs`; before the first object)
//! walkmap [radius R] [height H] [climb C] [slope DEGREES] [cell C]   walkmap avoid TAG...
//! walkmap cost TAG N                   the scene's walk map for route questions (`walkmap.rs`)
//!
//! noise NAME                           smooth noise on top of one number property (`noise.rs`)
//!   drives camera|object NAME PROPERTY | drives scene PROPERTY
//!   amount N  scale X [Y Z]  frequency HZ  decay SECONDS  seed N
//! path NAME                            a curve fixed cameras ride (`path.rs`; above the cameras)
//!   point X Y Z [ROLL]                 each point it passes through, in order, two or more
//! camera NAME                          a camera (one-word names; before the first object). The
//!   mode first-person|orbit|fixed|top-down    live one is the highest priority (ties: the first
//!   target player|NAME                 in the file) until a switch: `trigger camera NAME`, a UI
//!   at X Y Z   look X Y Z | look-at NAME      `camera NAME` action or a script's `use-camera`
//!   distance D   height H   shoulder S         (orbit and top-down: behind the target's feet + H)
//!   offset RIGHT UP BACK               metres from the target's feet (the general form of
//!                                      shoulder and height: `shoulder S` = offset S 1.6 0)
//!   rotate YAW PITCH ROLL              degrees the view turns from where it faces (roll banks it)
//!   turn-with on|off                   the offset and rotate turn with the target object's heading
//!                                      (a fixed camera with a target rides on it: no at needed,
//!                                      and without look lines it looks where the target faces)
//!   pitch [START] MIN MAX   fov DEGREES        (vertical; wider pictures see more to the sides)
//!   smooth HALF-LIFE   collide RADIUS   ease-out SECONDS   hold SECONDS   fade-near METRES
//!   priority N
//!   projection perspective|orthographic   ortho-size HEIGHT (metres shown, orthographic)
//!   near METRES   far METRES               (default 0.1 and 500)
//!   viewport X Y WIDTH HEIGHT              (fractions of the window from its top-left; default 0 0 1 1)
//!   show on|off   order N                  (drawn every frame, live or not; higher draws on top)
//!   hide LAYER...                          (objects in these layers aren't drawn by this camera)
//!
//! track NAME                          keyframes moving a camera's, an object's or the scene's
//!   camera NAME | moves NAME | scene  properties (before the first object; the lines are in `track`)
//!   loop   playing
//!   key SECONDS PROPERTY VALUE... [linear|in|out|in-out]
//!
//! object NAME                         starts an object; names are unique in any case
//!   shape box | ball [RINGS SEGMENTS] | ring [THICKNESS [RINGS SIDES]] | grid REACH CELLS
//!         | model FILE.obj | model FILE.gltf | model FILE.glb
//!   at X Y Z      size S | size X Y Z      turn X Y Z (degrees)
//!   color R G B   checker R G B R G B TILE   texture FILE.png   tile N | tile U V
//!   metallic N   roughness N   reflectance N   emissive R G B   emissive-brightness N
//!   normal-scale N   occlusion-strength N   cutout N   (the finish: each the object property of the
//!                                      same name, read by the property table; `scene::Finish`)
//!   normal-map FILE.png   occlusion-map FILE.png   metal-rough-map FILE.png
//!   emissive-map FILE.png              images that vary the finish (`textures.rs`)
//!   shiny STRENGTH POWER   reflect AMOUNT   (old highlight lines: still read, mapped onto
//!                                      roughness and reflectance; `check` suggests the new lines)
//!   shadow on|off
//!   opacity AMOUNT   shadow-opacity AMOUNT   order N   (see-through objects: each the object
//!                                      property of the same name, read by the property table)
//!   solid off|box
//!   layer NAME...   (any names, at most 15 in a scene; without one it is in `default`): the
//!                                      layers it is in; a camera's `hide` leaves them out, and a
//!                                      camera's `collides-with` without them looks through them
//!   collides-with LAYER...|all|none   touched-by LAYER...|all|none   (default all): two things
//!                                      collide only when each one's layers are in the other's
//!                                      collides-with (`collision::Filter`); touched-by: whose touch
//!                                      it feels   touch-reach METRES   max-speed M/S   push-out-speed M/S
//!                                      (each the object property of the same name: `game::layers`)
//!   spin X Y Z (radians a second)   mover X Y Z SECONDS [waiting]   collectible   kill
//!   trigger start|stop|remove NAME   trigger camera CAMERA   spawner SECONDS MAX NAME   template
//!   sound CUE (played when a collectible, kill or trigger is touched)   emitter CUE (plays while it lives)
//!   set camera NAME PROPERTY VALUE... [SECONDS]   add camera NAME PROPERTY AMOUNT...
//!   play-track NAME   stop-track NAME  commands touching it runs, in file order (any number;
//!                                      the forms are in `control::command`)
//!   body (falls, is pushed, bounces)   mass KG   bounce 0..1   friction 0..2 (bounce and friction
//!   also on still solids: what bodies feel there)
//!   on EVENT COMMAND   (touched, left, collected, spawned, destroyed, hit, finished...: `rules.rs`; repeatable)
//!   script FILE.script (its own script, self = it; each copy of it gets its own)
//!   tag NAME...   (any names, any case; repeatable; copies get them: `game::tags`)
//!   light point|spot   shine on|off   light-color R G B   brightness CANDELA   range METRES
//!   aim X Y Z   cone INNER OUTER   light-shadows on|off   (each the object property of the
//!                                      same name, read by the property table: `game::lights`)
//!   particles on|off|burst|none   particle-rate N   particle-burst N   particle-life MIN MAX
//!   particle-speed MIN MAX   particle-direction X Y Z   particle-spread DEGREES
//!   particle-gravity X Y Z   particle-drag N   particle-size A B C D   particle-color R G B
//!   particle-color-end R G B   particle-brightness N   particle-lit N   particle-opacity A B C D
//!   particle-blend N   particle-area X Y Z   particle-area-shape box|ball
//!   particle-space world|local   particle-max N   particle-seed N   particle-stretch SECONDS
//!   particle-soft METRES               (each the object property of the same name: `game::particles`)
//!   clip NAME [weight W] [speed S] [time T] [loop on|off]   (a clip of its glTF model, as it
//!                                      plays from the start; repeatable: `clips.rs`, `game::anim`)
//!   walker [height H] [radius R] [step S] [slope DEGREES] [gravity G]   it walks at the
//!                                      velocity a script sets (`control::walk_body`, `game::walkers`)
//!   visible on|off                     drawn or not (default on)
//!   parent NAME                        hangs from NAME: at and turn are measured from it, and it
//!                                      moves and turns with it while the game runs
//!   use FILE.piece                     the object is a placed piece (`pieces.rs`): its own lines
//!                                      go to the piece's root, and each part is NAME.PART
//!   PART.LINE                          an override: one line of one part of the piece (repeatable)
//! ```
//!
//! Cameras: a scene without `camera` lines is seen from the player's eyes,
//! as always. With them, the player's body is drawn (hidden while the live
//! camera is within `fade-near` of it) and switches blend in orbit space
//! (`game::cameras` runs them; `rig` holds every default). How and where
//! each draws (lens, viewport, shown cameras, layers) is `views`; a frame
//! draws the live camera and every `show on` camera (`game::panes`), and
//! the UI once over the whole window after them.
//!
//! Physics bodies (`crate::physics` runs them): a `body` collides as a ball
//! if a walking player would (a ball with one size), else as its turned box;
//! its `turn` is where it starts turned and its `spin` how fast it starts
//! turning. Without a `mass` line it weighs 100 kg a cubic metre. A body
//! can't also have a `mover` (both would move it).
//!
//! A box is 1 m on each side, a ball and a ring have radius 1, a grid reaches
//! REACH metres from its centre each way, and an .obj model is fitted to 1 m
//! on its longest side; a glTF model keeps its metres, origin and materials
//! (`models.rs`); `size` scales all of them. A model's path is relative to
//! the scene file. An object without a shape is not drawn (a spawner, say).
//!
//! `texture` puts a PNG (relative to the scene file) on the object; `color`
//! multiplies it, and it can't go with `checker`. `tile` is how often it
//! repeats (per metre, or per UV unit on a model; 1 when not given). An image
//! that is missing or can't be read is a warning, not an error: the object
//! draws a magenta and black checker instead (`textures` owns this).
//!
//! What a walking player collides with ([`SceneFileObject::collides_as`]): boxes,
//! balls, grids and models are solid; rings, collectibles and templates are
//! not. `solid off` makes an object not solid, `solid box` makes it collide
//! as its turned box (a ring to stand on). A ball with one size is a ball;
//! a stretched ball and a model collide as their box.
//! Numbers are written in their shortest form that reads back to the same
//! bits, so load then save gives the same bytes. `lumel help scene` prints
//! every line with its ranges (from `help.rs`).
//!
//! Files: `mod.rs` (SceneFile, SceneFileObject, Property: every keyword and its save
//! order, Shape, Mode: player walk|fly, Solid, collides_as: the solid rules,
//! Problem, read, errors; Names: every object name looked up once for the
//! checks, so a big file reads in time in step with its size), `parse.rs` (lines, comments, header, objects,
//! checks across objects: names), `bodies.rs` (physics lines that do
//! nothing), `values.rs` (the values on one line, with
//! ranges), `write.rs` (to_text, number, the fingerprint), `build.rs`
//! (SceneFile -> Scene: shared meshes, models; start/look/orbit cameras;
//! build_objects: every object with its parts, for `game`; loads the
//! scene's images into `Scene::textures` in `SceneFileTextures::scene_textures`
//! order and puts each texture line on its object, white unless colored),
//! `textures.rs` (SceneFileTextures: each image once, sorted by path; per object
//! a Surface: image index + tile, texture None = draw the missing checker;
//! load_keeping for live reload; the missing_texture and
//! too_many_texture_sizes warnings), `models.rs` (model files: .obj and glTF
//! into the scene, the model checks), `sounds.rs` (cue checks: duplicate,
//! unknown_cue, unused_sound; sound files: missing_sound, broken_sound),
//! `camera.rs` (camera blocks, blend and mouse lines: SceneFileCamera,
//! CameraMode, CameraProp with every keyword and its save order; one line's
//! values; which lines a mode uses; the checks across cameras: names,
//! triggers, blends), `rig.rs` (Rig: a camera with every default decided,
//! one line each with its reason; CameraSetup: blend_seconds, the most
//! specific rule; `SceneFile::camera_setup`), `tuning.rs` (Tuning: a camera's
//! building blocks with their defaults), `walk.rs` (walk-scene checks: start
//! inside a solid, nothing under it, models colliding as their box),
//! `rules.rs` (on and timer lines: Rule, When, Timer; their checks across
//! the file), `lights.rs` (the checks across light lines and lights),
//! `particles.rs` (the particle lines' help table and their checks), `game_lines.rs` (game, save-version and value lines), `walkmap.rs` (walkmap lines), `track.rs` (track blocks: camera or object keys, their
//! checks; `track_tests.rs`), `help.rs` (`lumel help scene`), `pieces.rs`
//! (the design of pieces and the helpers shared by reading, expanding, saving
//! and moving them), `parse_piece.rs` (.piece files: header and rules),
//! `expand.rs` (a scene with `use` lines -> the flat scene that runs; the
//! piece checks; templates for pieces scripts spawn), and tests: `piece_tests.rs`
//! (pieces: round trip, overrides, nesting, every piece problem), `physics_tests.rs`
//! (gravity, push and the body lines: round trip, ranges, checks),
//! `scene_line_tests.rs` (the sun, ambient, sky and fog lines and scene tracks),
//! `rule_tests.rs` (every rule line, round trip, every rule problem), `tests.rs` (round trips, exact
//! numbers, every problem kind, building), `texture_tests.rs` (texture/tile
//! lines, warnings, import, fingerprint, read once), `sound_tests.rs` (sound
//! lines, problems, fingerprint), `camera_tests.rs` (round trip,
//! fingerprint, defaults, every camera problem), `scale_tests.rs` (reading
//! time grows in step with the objects).
//!
//! # How to add a scene property or part
//!
//! 1. A `Property` variant with a doc comment, its keyword in
//!    `Property::KEYWORDS` at the place it should be saved, and the same
//!    number in `rank` (parts come after `spin`, see `is_part`). If it names
//!    another object, return that name from `names` (then `check` reports it
//!    when it is missing). Add it to the format above and to `help.rs` (its
//!    test fails until the help and the parser name the same words).
//! 2. Reading: an arm in `property` (`values.rs`) that checks the count of
//!    words and every range with `limit`, and its form in `usage`. A keyword
//!    may appear once per object unless `content` in `parse.rs` allows
//!    repeats (as for `trigger`).
//! 3. Writing: an arm in `property_text` (`write.rs`) that writes numbers
//!    with `number` (angles with `degrees`) so it reads back to the same bits.
//! 4. Using it: in `object_of` (`build.rs`) if it changes the scene; a part
//!    that acts while the game runs goes into `Thing::new` (`game/mod.rs`)
//!    and the step (`game/step.rs`), at its place in the step order, with a
//!    test in `game/tests.rs`; if touching it does something, add it to
//!    `Thing::touchable`.
//! 5. Tests in `tests.rs`: add it to `EXAMPLE` (the round trip then covers
//!    it) and its bad forms to `every_problem_names_its_line_kind_and_fix`.
//!
//! A scene with `player walk` also gets warnings from `walk.rs` (only such
//! scenes, so fly scenes print exactly what they did): `start_inside_solid`,
//! `nothing_under_start`, and `collides_as_box` for each model or stretched
//! ball without a `solid` line.

mod bodies;
mod build;
pub mod camera;
#[cfg(test)]
mod camera_tests;
pub mod clips;
mod expand;
pub mod finish;
pub mod game_lines;
pub mod help;
mod lights;
pub mod models;
pub mod noise;
mod parse;
pub mod parse_piece;
pub mod particles;
pub mod path;
#[cfg(test)]
mod physics_tests;
#[cfg(test)]
mod piece_tests;
pub mod pieces;
mod rig;
#[cfg(test)]
mod rule_tests;
mod rules;
#[cfg(test)]
mod scale_tests;
#[cfg(test)]
mod scene_line_tests;
#[cfg(test)]
mod sound_tests;
mod sounds;
pub use sounds::bus_checks;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod texture_tests;
mod textures;
pub mod track;
#[cfg(test)]
mod track_tests;
pub mod tuning;
mod values;
pub mod views;
#[cfg(test)]
mod views_tests;
mod walk;
pub mod walkmap;
mod write;

pub use build::Built;
pub use camera::{Blend, BlendCurve, BlendSpace, CameraMode, CameraProp, Mouse, SceneFileCamera};
pub use expand::expand;
pub use parse::parse;
pub use path::{Path, PathFollow, PathPoint, SceneFilePath};
pub use rig::{CameraSetup, Look, Rig};
pub use rules::{rule, Rule, Timer, When, MAX_SECONDS as MAX_TIMER_SECONDS};
pub use textures::{image_reads, SceneFileImage, SceneFileTextures, Surface};
pub use track::{SceneFileTrack, TrackLine, TrackRig};
pub use tuning::{FramingAdjust, Tuning};
pub use views::CameraView;
pub use write::property_text;

use crate::collision::CollideAs;
use crate::control::command::{ObjectValue, SceneValue};
pub use crate::control::Mode;
use crate::math::Vec3;

/// The format version this engine reads and writes (`lumel scene 1`).
pub const VERSION: u32 = 1;

/// A parsed scene file: the starting state of a world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFile {
    /// Comments on the header line.
    pub header: Notes,
    pub start: Option<Placed<Start>>,
    /// The `player` line: how the player moves when nothing else says.
    pub player: Option<Placed<Mode>>,
    /// The `gravity` line: what pulls physics bodies, metres a second squared.
    pub gravity: Option<Placed<Vec3>>,
    /// The `push` line: how hard the walking player pushes bodies, newtons.
    pub push: Option<Placed<f32>>,
    /// The scene's property lines (`sun-angle 30 20`, `ambient-color 1 1 1`...),
    /// in file order; saved in [`SceneValue::ALL`] order (`game::scene_props` uses them).
    pub scene_lines: Vec<Placed<(SceneValue, crate::control::command::Value)>>,
    /// The `ui` lines: UI files as written, relative to the scene file.
    pub ui: Vec<Placed<String>>,
    /// The `sound` lines: cues, their files relative to the scene file.
    pub sounds: Vec<Placed<crate::audio::CueLine>>,
    /// The `bus` lines: the game's own buses (and the defaults' starts), in file order.
    pub buses: Vec<Placed<crate::audio::BusLine>>,
    /// The `music` line: the cue it plays as music.
    pub music: Option<Placed<String>>,
    /// The `mouse` line.
    pub mouse: Option<Placed<Mouse>>,
    /// The `blend` lines, in file order.
    pub blends: Vec<Placed<Blend>>,
    /// The `bind` lines, in file order (`control::bind`).
    pub binds: Vec<Placed<crate::control::bind::Binding>>,
    /// The `cursor` line.
    pub cursor: Option<Placed<crate::control::bind::Cursor>>,
    /// The `timer` lines and the scene's own `on` lines (`rules.rs`), in file order.
    pub timers: Vec<Placed<Timer>>,
    pub rules: Vec<Placed<Rule>>,
    pub cameras: Vec<SceneFileCamera>,
    /// The `path` blocks: curves cameras ride (`path.rs`).
    pub paths: Vec<SceneFilePath>,
    /// The `noise` blocks: noise on top of one property each (`noise.rs`).
    pub noises: Vec<noise::SceneFileNoise>,
    /// The `script` line above the objects: the scene's own script, relative to the scene file.
    pub script: Option<Placed<String>>,
    /// The `script-budget` line: instructions all scripts may use in one step.
    pub script_budget: Option<Placed<u64>>,
    /// The `game`, `save-version` and `value` lines (`game_lines.rs`).
    pub game_lines: game_lines::GameLines,
    /// The `walkmap` lines, in file order (`walkmap.rs`).
    pub walkmap: Vec<Placed<walkmap::WalkmapLine>>,
    /// The `track` blocks: keyframes that move cameras.
    pub tracks: Vec<SceneFileTrack>,
    pub objects: Vec<SceneFileObject>,
    /// Comments after the last line.
    pub tail: Vec<String>,
    /// What placing its pieces made (`pieces.rs`): empty as read; filled when expanded.
    pub pieces: pieces::Pieces,
}

/// Comments that belong to a line: the comment lines right above it, and one at its end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub above: Vec<String>,
    pub after: Option<String>,
}

/// A value and the line it was read from (0 for one made in code).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed<T> {
    pub line: usize,
    pub notes: Notes,
    pub value: T,
}

/// Where the camera starts. Angles are radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Angles { position: Vec3, yaw: f32, pitch: f32 },
    Look { position: Vec3, target: Vec3 },
}

/// One `object NAME` block.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileObject {
    pub name: String,
    pub line: usize,
    pub notes: Notes,
    /// In file order; written back in [`Property::rank`] order.
    pub properties: Vec<Placed<Property>>,
}

/// One property or part line inside an object.
#[derive(Clone, Debug, PartialEq)]
pub enum Property {
    Shape(Shape),
    At(Vec3),
    Size(Vec3),
    /// Radians (written in degrees).
    Turn(Vec3),
    Color(Vec3),
    /// Both colors of a checkerboard and the side of one square.
    Checker {
        a: Vec3,
        b: Vec3,
        tile: f32,
    },
    /// A PNG's path as written, relative to the scene file.
    Texture(String),
    /// How often the texture repeats across and down (`tile N` sets both).
    Tile {
        u: f32,
        v: f32,
    },
    /// The old highlight line (`scene::legacy_shiny` maps it onto the finish).
    Shiny {
        strength: f32,
        power: f32,
    },
    /// The old mirror line (`scene::legacy_reflect`).
    Reflect(f32),
    /// An image that varies the finish: its kind and its path as written,
    /// relative to the scene file (`textures.rs` loads it).
    Map {
        kind: MapKind,
        path: String,
    },
    Shadow(bool),
    /// A look line read by the property table (`opacity`, `shadow-opacity`,
    /// `order`): the object property of the same name and its value.
    Look {
        prop: ObjectValue,
        value: crate::control::command::Value,
    },
    /// `solid off` or `solid box`: what a walking player collides with.
    Solid(Solid),
    /// The layers it is in, as written (any names): a camera's `hide` line leaves them out.
    Layer(Vec<String>),
    /// Radians a second.
    Spin(Vec3),
    /// Slides to `to` over `seconds` and back; `waiting` until a trigger starts it.
    Mover {
        to: Vec3,
        seconds: f32,
        waiting: bool,
    },
    Collectible,
    Kill,
    Trigger {
        action: Action,
        target: String,
    },
    /// Every `seconds` a copy of `template`, at most `max` alive.
    Spawner {
        seconds: f32,
        max: u32,
        template: String,
    },
    Template,
    /// The cue played when it is touched (a collectible, kill or trigger).
    Sound(String),
    /// A cue that plays from it, following it, while it lives (with its own volume, pitch, range, bus, loop).
    Emitter(Box<crate::audio::EmitterLine>),
    /// A command touching it runs (`set ...`, `add ...`, `play-track`, `stop-track`).
    Do(crate::control::command::Command),
    /// It is a physics body: it falls, is pushed, bounces (`crate::physics`).
    Body,
    /// A body's mass in kilograms.
    Mass(f32),
    /// 0 to 1: how much of an impact's speed comes back.
    Bounce(f32),
    /// How hard it is to slide along (body or solid).
    Friction(f32),
    /// `on EVENT COMMAND`: what it does when something happens to it (`rules.rs`).
    On(Rule),
    /// `script FILE.script`: its script, relative to the scene file (`game::scripts`).
    Script(String),
    /// `tag NAME...`: its tags, lowercase (`game::tags`; repeatable, copies get them).
    Tag(Vec<String>),
    /// A light line (`light point|spot`, `shine`, `light-color`, `brightness`,
    /// `range`, `aim`, `cone`, `light-shadows`): the object property of the
    /// same name and its value, read and checked by the property table
    /// (`game::lights`).
    Light {
        prop: ObjectValue,
        value: crate::control::command::Value,
    },
    /// A particle line (`particles on|off|burst|none` and `particle-...`):
    /// the object property of the same name and its value, read and checked
    /// by the property table (`game::particles`).
    Particle {
        prop: ObjectValue,
        value: crate::control::command::Value,
    },
    /// `clip NAME ...`: how one clip of its glTF model plays from the start (`clips.rs`; repeatable).
    Clip(clips::ClipLine),
    /// `walker ...`: it walks (`control::walk_body`): its body's size and how it falls.
    Walker(crate::control::walk_body::WalkerPart),
    /// `visible on|off`: drawn or not (the object property `visible`); hidden, it is still solid and touched.
    Visible(bool),
    /// `parent NAME`: it hangs from NAME; its at and turn are measured from NAME, its size is its own (`pieces.rs`).
    Parent(String),
    /// `use FILE.piece`: it places that piece, relative to this file's folder (`pieces.rs`).
    Use(String),
    /// `PART.LINE ...` on an object with `use`: replaces that line of the piece's part PART
    /// (a dotted path reaches into nested pieces: `lock.bolt.color 1 0 0`).
    Override {
        path: String,
        line: Box<Property>,
    },
    /// A contact line (`collides-with`, `touched-by`, `touch-reach`,
    /// `max-speed`, `push-out-speed`): the object property of the same name
    /// and its value, read and checked by the property table (`game::layers`).
    Collide {
        prop: ObjectValue,
        value: crate::control::command::Value,
    },
}

/// The look lines the property table reads, in their save order (after `shadow`).
pub const LOOK_LINES: [ObjectValue; 3] = [ObjectValue::Opacity, ObjectValue::ShadowOpacity, ObjectValue::Order];

/// The contact lines the property table reads, in their save order (last; the
/// layers an object is in are its `layer` lines).
pub const COLLIDE_LINES: [ObjectValue; 5] = [
    ObjectValue::CollidesWith,
    ObjectValue::TouchedBy,
    ObjectValue::TouchReach,
    ObjectValue::MaxSpeed,
    ObjectValue::PushOutSpeed,
];

/// Which finish image a map line names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapKind {
    /// Tangent-space normals, +Y up (OpenGL, glTF).
    Normal,
    /// Red: how much sky light reaches each point.
    Occlusion,
    /// glTF's: green times roughness, blue times metallic.
    MetalRough,
    /// Times the emissive color (a color image, sRGB).
    Emissive,
}

impl MapKind {
    pub const ALL: [MapKind; 4] = [MapKind::Normal, MapKind::Occlusion, MapKind::MetalRough, MapKind::Emissive];

    /// Its line's keyword.
    pub fn keyword(self) -> &'static str {
        ["normal-map", "occlusion-map", "metal-rough-map", "emissive-map"][self as usize]
    }

    pub fn from_keyword(k: &str) -> Option<MapKind> {
        MapKind::ALL.into_iter().find(|m| m.keyword() == k)
    }
}

/// Lines between `reflect` and `shadow`: the finish's numbers
/// (`control::object_value::MATERIAL_PROPERTIES`), then the map lines.
const FINISH_LINES: usize = crate::control::object_value::MATERIAL_PROPERTIES.len() + MapKind::ALL.len();

/// The light lines, in their save order (after `tag`).
pub const LIGHT_LINES: [ObjectValue; 13] = [
    ObjectValue::Light,
    ObjectValue::Shine,
    ObjectValue::LightColor,
    ObjectValue::Brightness,
    ObjectValue::Range,
    ObjectValue::Aim,
    ObjectValue::Cone,
    ObjectValue::LightShadows,
    ObjectValue::Volumetric,
    ObjectValue::LightShape,
    ObjectValue::LightSize,
    ObjectValue::LightTwoSided,
    ObjectValue::LightRoll,
];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box,
    Ball {
        rings: u32,
        segments: u32,
    },
    Ring {
        thickness: f32,
        rings: u32,
        sides: u32,
    },
    Grid {
        reach: f32,
        cells: u32,
    },
    /// Path as written, relative to the scene file.
    Model(String),
}

/// A `solid` line: not solid at all, or solid as the object's turned box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solid {
    Off,
    Box,
}

/// What a trigger does to the object it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Remove,
    /// Makes the camera it names the live one.
    Camera,
}

impl Action {
    pub const ALL: [Action; 4] = [Action::Start, Action::Stop, Action::Remove, Action::Camera];

    pub fn name(self) -> &'static str {
        match self {
            Action::Start => "start",
            Action::Stop => "stop",
            Action::Remove => "remove",
            Action::Camera => "camera",
        }
    }
}

/// Defaults of the shapes' detail numbers.
pub const BALL_DETAIL: (u32, u32) = (32, 64);
pub const RING_THICKNESS: f32 = 0.35;
pub const RING_DETAIL: (u32, u32) = (64, 32);

impl Property {
    /// Every keyword, in the order a saved object lists them.
    /// The commands (`set` to `stop-track`) all rank as `set` and keep their file order.
    pub const KEYWORDS: [&'static str; 96] = [
        "shape",
        "at",
        "size",
        "turn",
        "color",
        "checker",
        "texture",
        "tile",
        "shiny",
        "reflect",
        // The finish lines, in `MATERIAL_PROPERTIES` order, then the map lines in `MapKind` order.
        "metallic",
        "roughness",
        "reflectance",
        "emissive",
        "emissive-brightness",
        "normal-scale",
        "occlusion-strength",
        "cutout",
        "normal-map",
        "occlusion-map",
        "metal-rough-map",
        "emissive-map",
        "shadow",
        "opacity",
        "shadow-opacity",
        "order",
        "solid",
        "layer",
        "spin",
        "mover",
        "collectible",
        "kill",
        "trigger",
        "spawner",
        "template",
        "sound",
        "emitter",
        "set",
        "add",
        "play-track",
        "stop-track",
        "body",
        "mass",
        "bounce",
        "friction",
        "on",
        "script",
        "tag",
        "light",
        "shine",
        "light-color",
        "brightness",
        "range",
        "aim",
        "cone",
        "light-shadows",
        "volumetric",
        "light-shape",
        "light-size",
        "light-two-sided",
        "light-roll",
        // The particle lines, in `PARTICLE_PROPERTIES` order.
        "particles",
        "particle-rate",
        "particle-burst",
        "particle-life",
        "particle-speed",
        "particle-direction",
        "particle-spread",
        "particle-gravity",
        "particle-drag",
        "particle-size",
        "particle-color",
        "particle-color-end",
        "particle-brightness",
        "particle-lit",
        "particle-opacity",
        "particle-blend",
        "particle-area",
        "particle-area-shape",
        "particle-space",
        "particle-max",
        "particle-seed",
        "particle-stretch",
        "particle-soft",
        "clip",
        "walker",
        // Pieces (`pieces.rs`); a saved object writes `use` first and its overrides last.
        "visible",
        "parent",
        "use",
        // The contact lines, in `COLLIDE_LINES` order.
        "collides-with",
        "touched-by",
        "touch-reach",
        "max-speed",
        "push-out-speed",
        // Command lines added later (they rank as `set`).
        "play-sound",
        "stop-sound",
    ];

    /// Where this property goes in a saved object (its place in [`Property::KEYWORDS`]).
    pub fn rank(&self) -> usize {
        // Everything after `reflect` comes after the finish lines too.
        const F: usize = FINISH_LINES;
        let finish = &crate::control::object_value::MATERIAL_PROPERTIES;
        match self {
            Property::Shape(_) => 0,
            Property::At(_) => 1,
            Property::Size(_) => 2,
            Property::Turn(_) => 3,
            Property::Color(_) => 4,
            Property::Checker { .. } => 5,
            Property::Texture(_) => 6,
            Property::Tile { .. } => 7,
            Property::Shiny { .. } => 8,
            Property::Reflect(_) => 9,
            Property::Look { prop, .. } if prop.is_material() => {
                10 + finish.iter().position(|p| p == prop).unwrap_or(0)
            }
            Property::Map { kind, .. } => 10 + finish.len() + *kind as usize,
            Property::Shadow(_) => F + 10,
            Property::Look { prop, .. } => F + 11 + LOOK_LINES.iter().position(|p| p == prop).unwrap_or(0),
            Property::Solid(_) => F + 14,
            Property::Layer(_) => F + 15,
            Property::Spin(_) => F + 16,
            Property::Mover { .. } => F + 17,
            Property::Collectible => F + 18,
            Property::Kill => F + 19,
            Property::Trigger { .. } => F + 20,
            Property::Spawner { .. } => F + 21,
            Property::Template => F + 22,
            Property::Sound(_) => F + 23,
            Property::Emitter(_) => F + 24,
            Property::Do(_) => F + 25,
            // F + 26 to F + 28 are the other command keywords (they rank as `set`).
            Property::Body => F + 29,
            Property::Mass(_) => F + 30,
            Property::Bounce(_) => F + 31,
            Property::Friction(_) => F + 32,
            Property::On(_) => F + 33,
            Property::Script(_) => F + 34,
            Property::Tag(_) => F + 35,
            Property::Light { prop, .. } => F + 36 + LIGHT_LINES.iter().position(|p| p == prop).unwrap_or(0),
            Property::Particle { prop, .. } => {
                F + 49 + crate::control::object_value::PARTICLE_PROPERTIES.iter().position(|p| p == prop).unwrap_or(0)
            }
            Property::Clip(_) => F + 49 + crate::control::object_value::PARTICLE_PROPERTIES.len(),
            Property::Walker(_) => F + 50 + crate::control::object_value::PARTICLE_PROPERTIES.len(),
            Property::Visible(_) => F + 51 + crate::control::object_value::PARTICLE_PROPERTIES.len(),
            Property::Parent(_) => F + 52 + crate::control::object_value::PARTICLE_PROPERTIES.len(),
            Property::Use(_) => F + 53 + crate::control::object_value::PARTICLE_PROPERTIES.len(),
            Property::Collide { prop, .. } => {
                let at = COLLIDE_LINES.iter().position(|p| p == prop).unwrap_or(0);
                F + 54 + crate::control::object_value::PARTICLE_PROPERTIES.len() + at
            }
            Property::Override { .. } => Property::KEYWORDS.len(),
        }
    }

    /// Where this line goes in a saved object: `use` and `parent` first (what
    /// it is and what it hangs from), then [`Property::rank`] order,
    /// overrides last (in file order).
    pub fn save_order(&self) -> usize {
        match self {
            Property::Use(_) => 0,
            Property::Parent(_) => 1,
            _ => self.rank() + 2,
        }
    }

    /// The tag names on a `tag` line (none for any other line).
    pub fn tag_names(&self) -> Vec<String> {
        match self {
            Property::Tag(names) => names.clone(),
            _ => Vec::new(),
        }
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            Property::Do(command) => command.keyword(),
            Property::Override { .. } => "override",
            _ => Property::KEYWORDS[self.rank()],
        }
    }

    /// A part (a behaviour, from `spin` on) rather than a look or a place.
    pub fn is_part(&self) -> bool {
        self.rank() >= Property::Spin(Vec3::ZERO).rank()
    }

    /// The object this line names, if any (triggers and spawners; `trigger camera` names a camera).
    pub fn names(&self) -> Option<&str> {
        match self {
            Property::Trigger { action: Action::Camera, .. } => None,
            Property::Trigger { target, .. } => Some(target),
            Property::Spawner { template, .. } => Some(template),
            _ => None,
        }
    }
}

impl SceneFile {
    /// Every `script` line's file as written: the scene's first, then each object's in file order.
    pub fn script_paths(&self) -> impl Iterator<Item = &str> {
        let objects = self.objects.iter().filter_map(SceneFileObject::script);
        self.script.iter().map(|s| s.value.as_str()).chain(objects)
    }

    /// Whether the scene runs any script.
    pub fn has_scripts(&self) -> bool {
        self.script_paths().next().is_some()
    }
}

impl SceneFileObject {
    /// The first property `pick` accepts.
    pub fn get<T>(&self, pick: impl Fn(&Property) -> Option<T>) -> Option<T> {
        self.properties.iter().find_map(|p| pick(&p.value))
    }

    /// Whether a line with this keyword is in the object.
    pub fn has(&self, keyword: &str) -> bool {
        self.properties.iter().any(|p| p.value.keyword() == keyword)
    }

    /// Its `script` line's file, as written.
    pub fn script(&self) -> Option<&str> {
        self.properties.iter().find_map(|p| match &p.value {
            Property::Script(s) => Some(s.as_str()),
            _ => None,
        })
    }

    /// What a walking player collides with this object as, or `None` if it is
    /// not solid (the rules are in the module's notes).
    pub fn collides_as(&self) -> Option<CollideAs> {
        if self.has("template") {
            return None;
        }
        self.copies_collide_as()
    }

    /// What its copies collide as, for a template; for anything else, [`SceneFileObject::collides_as`].
    pub fn copies_collide_as(&self) -> Option<CollideAs> {
        let shape = self.get(|p| if let Property::Shape(s) = p { Some(s.clone()) } else { None })?;
        match self.get(|p| if let Property::Solid(s) = p { Some(*s) } else { None }) {
            Some(Solid::Off) => return None,
            Some(Solid::Box) => return Some(CollideAs::Box),
            None => {}
        }
        if self.has("collectible") {
            return None;
        }
        Some(match shape {
            Shape::Ring { .. } => return None,
            Shape::Box | Shape::Model(_) => CollideAs::Box,
            Shape::Grid { .. } => CollideAs::Rect,
            Shape::Ball { .. } if self.stretched() => CollideAs::Box,
            Shape::Ball { .. } => CollideAs::Sphere,
        })
    }

    /// Whether it is a model or a stretched ball that collides as its box
    /// without a `solid box` line asking for it (`check` notes these).
    pub fn collides_as_its_box(&self) -> bool {
        let rounded = self.get(|p| match p {
            Property::Shape(Shape::Model(_)) => Some(true),
            Property::Shape(Shape::Ball { .. }) => Some(self.stretched()),
            _ => None,
        });
        rounded == Some(true) && !self.has("solid") && self.collides_as() == Some(CollideAs::Box)
    }

    /// Whether its size differs along some axis.
    fn stretched(&self) -> bool {
        let size = self.get(|p| if let Property::Size(s) = p { Some(*s) } else { None });
        matches!(size, Some(s) if s.x != s.y || s.y != s.z)
    }
}

impl SceneFile {
    /// How the player moves unless a script says otherwise (its `player` line, else flying).
    pub fn mode(&self) -> Mode {
        self.player.as_ref().map_or(Mode::Fly, |p| p.value)
    }

    /// What pulls physics bodies (its `gravity` line, else real gravity).
    pub fn gravity(&self) -> Vec3 {
        self.gravity.as_ref().map_or(crate::physics::DEFAULT_GRAVITY, |g| g.value)
    }

    /// How hard the walking player pushes bodies, newtons (its `push` line).
    pub fn push(&self) -> f32 {
        self.push.as_ref().map_or(crate::physics::DEFAULT_PUSH, |p| p.value)
    }

    /// The cue called `name`, in any case.
    pub fn cue(&self, name: &str) -> Option<&Placed<crate::audio::CueLine>> {
        self.sounds.iter().find(|c| c.value.name.eq_ignore_ascii_case(name))
    }

    /// The object called `name`, in any case.
    pub fn find(&self, name: &str) -> Option<&SceneFileObject> {
        self.objects.iter().find(|o| o.name.eq_ignore_ascii_case(name))
    }

    /// Whether a line may name `name`: an object of this file or a part of
    /// a piece one places (`door3.panel`). Before the pieces are read, any
    /// dotted name under an object with a `use` line passes; once they are
    /// ([`pieces::Pieces::names`]), only what is really there. The templates
    /// of pieces to spawn are named by file, so a trigger or spawner never
    /// reaches them (a spawn command does, `expand` checks it).
    pub fn knows(&self, name: &str) -> bool {
        self.find(name).is_some() || self.piece_part(name, |n| self.find(n))
    }

    /// Whether `name` is a part of a piece an object places ([`SceneFile::knows`]),
    /// `find` finding objects by name.
    fn piece_part<'a>(&self, name: &str, find: impl Fn(&str) -> Option<&'a SceneFileObject>) -> bool {
        match &self.pieces.names {
            Some(names) => {
                let name = pieces::join("", name).to_ascii_lowercase();
                let template = name.ends_with(pieces::EXTENSION) || name.contains(".piece.");
                !template && names.iter().any(|n| n.eq_ignore_ascii_case(&name))
            }
            None => name.split_once('.').is_some_and(|(first, _)| find(first).is_some_and(|o| o.has("use"))),
        }
    }
}

/// Every object's name in lower case with the first object of that name,
/// and each template name with the objects whose spawner copies it: what
/// the checks look names up in, made once, so a file of many objects and
/// lines naming them costs no more per line than a small one.
pub(super) struct Names {
    first: std::collections::HashMap<String, usize>,
    spawners: std::collections::HashMap<String, Vec<usize>>,
}

impl Names {
    pub(super) fn new(scene_file: &SceneFile) -> Names {
        let mut first = std::collections::HashMap::with_capacity(scene_file.objects.len());
        let mut spawners = std::collections::HashMap::<String, Vec<usize>>::new();
        for (i, object) in scene_file.objects.iter().enumerate() {
            first.entry(object.name.to_ascii_lowercase()).or_insert(i);
            for p in &object.properties {
                if let Property::Spawner { template, .. } = &p.value {
                    let list = spawners.entry(template.to_ascii_lowercase()).or_default();
                    if list.last() != Some(&i) {
                        list.push(i);
                    }
                }
            }
        }
        Names { first, spawners }
    }

    /// The index of the first object called `name`, in any case ([`SceneFile::find`]).
    pub(super) fn first(&self, name: &str) -> Option<usize> {
        self.first.get(&name.to_ascii_lowercase()).copied()
    }

    /// The objects with a spawner copying the object called `name` (any case), in file order.
    pub(super) fn spawners(&self, name: &str) -> &[usize] {
        self.spawners.get(&name.to_ascii_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// Whether an object is called `name`, in any case.
    pub(super) fn has(&self, name: &str) -> bool {
        self.first(name).is_some()
    }

    /// [`SceneFile::knows`] for `scene_file` (the file these names are from), looked up here.
    pub(super) fn knows(&self, scene_file: &SceneFile, name: &str) -> bool {
        let find = |n: &str| self.first(n).map(|i| &scene_file.objects[i]);
        self.has(name) || scene_file.piece_part(name, find)
    }
}

/// One thing wrong with a scene file, and how to fix it.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub line: usize,
    /// Short stable code: "syntax", "unknown_property", "unknown_shape",
    /// "duplicate_property", "duplicate_name", "missing_object",
    /// "out_of_range", "version", "missing_ui", "missing_camera", "missing_track", "unknown_cue", "missing_sound",
    /// "broken_sound", "missing_timer", "too_many_shadowed_spots", "broken_model",
    /// "missing_piece", "broken_piece", "missing_part", "piece_cycle", "piece_depth",
    /// "piece_line", "piece_name", "no_piece", "parent_loop", "old_line"; warnings: "unused_template", "same_as_piece",
    /// "model_ignores", "model_image", "model_flat_normals", "model_heavy",
    /// "shared_template", "does_nothing", "unused_light_line", "too_many_lights",
    /// "unused_particle_line", "many_particles",
    /// "unused_camera_line", "unused_sound", "unused_bind", "unused_timer",
    /// "missing_texture", "too_many_texture_sizes", "unused_tile",
    /// and in walk scenes "start_inside_solid", "nothing_under_start", "collides_as_box";
    /// from `check` and `doctor` with the scripts read, "unset_tag" (`game::tag_check`).
    pub kind: &'static str,
    pub what: String,
    pub fix: String,
    /// Errors stop the scene from loading; warnings don't.
    pub error: bool,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "line {}: {} (fix: {})", self.line, self.what, self.fix)
    }
}

/// Reads and parses a scene file: the scene as written (its pieces placed
/// by `use` lines, not expanded: what an editor changes and saves) and
/// every problem in it, its pieces' included, with the image checks and the
/// walking checks for a scene that loads. `Err` only if the file can't be read.
pub fn read(path: &str) -> Result<(SceneFile, Vec<Problem>), String> {
    read_all(path).map(|(written, _, problems, _)| (written, problems))
}

/// The scene as it runs: every piece expanded into its objects
/// (`pieces.rs`), the problems of [`read`], and the scene's images (none for
/// a scene with errors), each file read once: build the world from them
/// with [`SceneFile::build_objects_with`]. Never save this one: it no longer
/// says `use`.
pub fn read_with_images(path: &str) -> Result<(SceneFile, Vec<Problem>, SceneFileTextures), String> {
    read_all(path).map(|(_, expanded, problems, images)| (expanded, problems, images))
}

/// The scene as written, as it runs, its problems and its images.
fn read_all(path: &str) -> Result<(SceneFile, SceneFile, Vec<Problem>, SceneFileTextures), String> {
    refuse_old_ending(path)?;
    let text = crate::assets::read_to_string(path).map_err(|e| format!("can't read scene {path}: {e}"))?;
    let (written, mut problems) = parse(&text);
    let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
    let (scene_file, found) = expand::expand(&written, dir);
    problems.extend(found);
    if written.objects.iter().any(|o| o.has("use")) {
        problems.extend(parse::recheck_names(&written, &scene_file));
    }
    let mut images = SceneFileTextures::default();
    if !problems.iter().any(|p| p.error) {
        images = SceneFileTextures::load(&scene_file, dir);
        images.models.open();
        problems.extend(textures::problems(&scene_file, &images));
        for ui in scene_file.ui.iter().filter(|u| !crate::assets::is_file(dir.join(&u.value))) {
            problems.push(Problem {
                line: ui.line,
                kind: "missing_ui",
                what: format!("the UI file {} is not there", ui.value),
                fix: "put the .ui file there (relative to this scene) or fix the path".into(),
                error: true,
            });
        }
        problems.extend(sounds::problems(&scene_file, dir));
        problems.extend(models::problems(&scene_file, dir, &images));
        problems.extend(clips::problems(&scene_file, dir, &images));
        problems.extend(walk::problems(&scene_file, dir, &images));
        // The checks read each model once between them; none stays in memory after.
        images.models.clear();
    }
    problems.sort_by_key(|p| p.line);
    Ok((written, scene_file, problems, images))
}

/// A path ending in `.lvl`, the old name of scene files, gets one plain
/// error saying what to use instead (every command reads scenes through here).
pub fn refuse_old_ending(path: &str) -> Result<(), String> {
    match path.to_ascii_lowercase().ends_with(".lvl") {
        true => Err(format!("levels are now scenes: rename {path} to end in .scene (first line 'lumel scene 1')")),
        false => Ok(()),
    }
}

/// The errors among `problems` as one message, one line each starting with
/// `path`, or `None` if there are none (the scene can be used).
pub fn errors(path: &str, problems: &[Problem]) -> Option<String> {
    let errors: Vec<String> = problems.iter().filter(|p| p.error).map(|p| format!("{path} {p}")).collect();
    (!errors.is_empty()).then(|| format!("{}\n(`lumel check {path}` lists them as JSON)", errors.join("\n")))
}
