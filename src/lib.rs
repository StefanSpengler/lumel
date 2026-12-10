//! lumel: a small 3D engine written from scratch, with no dependencies. The
//! graphics card draws the window through Direct3D 12 (`gpu12`, Windows); the CPU
//! renderer ([`render`]) draws the same pictures exactly and on any machine,
//! and is the reference the card is tested against.
//!
//! Module map:
//! - [`math`]   vectors, matrices and boxes
//! - [`assets`] a game's files read through one door: from the disk, or from
//!   the pack a game made by `lumel export` carries
//! - [`font`]   TrueType fonts: reading `.ttf` files, glyph outlines, kerning,
//!   exact glyph coverage
//! - [`text`]   laying out text in a font (shaping step, wrapping, alignment),
//!   glyph atlases, and drawing text over finished pictures
//! - [`canvas`] 2D drawing on finished pictures: lines, labels, pasting
//! - [`mesh`]   triangle meshes: built-in shapes and the .obj loader
//! - [`texture`] images on surfaces: a texture and its mip levels, importing a PNG as one
//! - [`particles`] particle emitters' settings and their live particles, stepped in the fixed step
//! - [`gltf`]   glTF 2.0 models (.gltf, .glb) read by hand: meshes per material,
//!   node transforms baked in, looks and images
//! - [`jpeg`]   reading JPEG pictures (baseline), for glTF images
//! - [`scene`]  what to draw: objects, materials, textures, sun, sky and fog settings
//! - [`collision`] what solid objects collide as, and the player capsule's
//!   questions: overlap, sweep, push-out, and finding what is near
//! - [`camera`] where we look from
//! - [`doctor`] warnings for scenes that will silently draw wrong
//! - [`render`] how it becomes pixels: shadows, rasterizer, shading, sky, post,
//!   debug views, and `inspect` (what the camera sees of each object)
//! - [`framing`] pointing the camera at one object from a clear side
//! - [`control`] moving the camera from input in fixed steps, input scripts,
//!   and the motion check
//! - [`scene_file`] scene files: reading, checking and writing them, and building
//!   their scene and cameras
//! - [`game`]   the running world: objects in slots, their parts, the step, the score
//! - [`ui`]     menus and HUDs from `.ui` files: reading, checking, writing, layout,
//!   screens and focus inside the step, and what they draw
//! - [`sound`]  a game's sound: cues from scene and UI files turned into timed
//!   mixer events in the step (touches, emitters, music, UI sounds)
//! - [`png`]    saving and reading pictures
//! - [`audio`]  sound: reading WAV and QOA, the mixer (a pure function of
//!   timed events), offline renders to WAV, and the live device (Windows)
//! - [`compare`] how two pictures differ, for picture tests and `diff`
//! - [`demo`]   the demo world used by the app and the tests
//! - `gpu`      what the graphics card renderers share on the processor (Windows):
//!   plans, constant layouts, and the shaders in `gpu/shaders.hlsl`
//! - `gpu12`    the graphics card renderer on Direct3D 12 (Windows): the same frame
//!   as `render`, plus hardware ray tracing: acceleration structures and the
//!   traced sun shadow (`sun-shadow-rays`)
//! - `gpuvk`    the same passes on Vulkan (`--vulkan`)
//! - `sys`     hand-written bindings to Windows: the window, Direct3D 12, Vulkan,
//!   DXGI and the shader compiler (Windows)
//! - [`help`]   the shape of `lumel help TOPIC`; each file format's table lives
//!   next to its parser
//! - [`script`] game rules in `.script` files: the language, its check and its VM
//! - [`anim`]   playing glTF clips on objects: per-clip time, speed, loop and
//!   weight, blending, the pose of a step (skinning in `gltf/rig.rs`)
//! - [`save`]   save files: a game's named values in readable text, written
//!   safely, read with a fallback, and which folder they go in
//!
//! Each module's own doc (its `mod.rs`, or the file) says what it owns, lists
//! its files, and holds its notes and recipes ("# How to ..."). The binary
//! (`main.rs` and the files it declares) has the commands; `json.rs` there
//! says what each command prints.
//!
//! # Imports
//!
//! A module may only import modules that come before it in this chain:
//! `math`, `mesh`, `texture`, `particles`, `gltf`, `scene`, `collision`, `camera`, `font`, `text`,
//! `canvas`, `render`, `doctor`, `framing`, `control`, `scene_file`, `game`, `ui`,
//! `sound`, `demo`, `gpu`, then the binary files. `png`, `jpeg`, `compare`, `font`,
//! `sys` and `help` import nothing from the crate, except that `texture` also
//! imports `png` and `gltf` imports `jpeg`; `text` imports only `font`. `audio` imports only `math`
//! and `help` (and `sys` for its device), so any module may import it
//! (`scene_file` and `ui` do, for the `sound` line). `script` comes after `control`
//! and imports only `help` and `control` (key names, the command parser); the
//! world reaches it through its `Host` trait, so `game` may import it. `anim`
//! comes after `script` (it uses `script::math`'s sines) and imports `math`,
//! `gltf` and `control` (eases); `game` imports it. `save` imports only `sys`, so
//! `scene_file` and `game` may import it. Any module may import `help`, and
//! `assets` (it imports nothing): loaders read game files only through it.
//! Tests may import anything.
//!
//! # Same input, same pixels
//!
//! Rendering is deterministic: the same scene, camera and time give the same
//! pixels for any thread count (test `same_picture_for_any_thread_count`), so
//! there is no randomness and no clock read inside the pixel maths. The
//! camera only changes in `Player::advance`, one fixed step at a time; the
//! world (coins, triggers, spawners) only in the step that follows it
//! (`game::advance`); a scene's cameras (`game::cameras`) then place the view
//! from that step's state only (and may set the player's pitch when a camera
//! goes live). Both renderers draw the same picture: a change to how
//! anything looks goes into `render` and `gpu/shaders.hlsl` together, and
//! `tests/gpu.rs` fails when they drift apart.
//!
//! # Conventions
//!
//! - Right-handed world, +Y up, the camera looks down -Z. Angles in radians.
//! - Matrices are row-major and multiply column vectors: `m * v`.
//! - Triangle (a, b, c) faces along `(b - a).cross(c - a)`: counter-clockwise
//!   seen from outside. Vertex normals point outward. Wrong winding makes a
//!   shape invisible (back faces are culled); `Mesh::inward_triangles` finds
//!   it. For a fan around a centre `c` on a face with outward normal `n`,
//!   order each triangle `[c, p_i, p_next]` so `(p_i - c).cross(p_next - c)`
//!   points along `n`.
//! - Clip space is OpenGL style (z from -w to w). Depth buffer: 0 = near
//!   plane, 1 = far plane, infinity = nothing drawn (sky).
//! - Colors are linear RGB `Vec3` and may go above 1 until `color::encode`.
//! - Pixel buffers are row by row from the top-left, `0x00RRGGBB`.
//! - A `Band` owns rows `y0..y1` of an image `image_height` rows tall; pixel
//!   (x, y) is at `(y - y0) * width + x`. A task only touches its own band.
//! - Meshes are referred to by `MeshId` (from `Scene::add_mesh`), objects by
//!   their index in `scene.objects`; `ScreenTriangle.object` is that index.
//!   `Scene::find` takes an index or a name (any case); `Scene::label` gives
//!   the name or "object N".
//! - Errors: bad input (files, arguments, scripts) returns `Result<_, String>`
//!   with a message saying what and where. Programmer mistakes (wrong buffer
//!   sizes, empty images, an unknown mesh handle) panic with an `assert!`
//!   message. The binary prints `error: ...` and exits 1, or 2 for bad
//!   arguments.
//! - In scripts and scene files a `#` followed by a digit is part of a name,
//!   not a comment (`control::script::split_comment`): spawned copies are
//!   called "coin #3".
//!
//! # Example files
//!
//! `scenes/` holds the files the app, tests and pictures use (their formats:
//! `lumel help scene|ui|play`):
//! - `demo.scene`: the built-in demo world (built in with `include_str!`);
//!   `shapes.scene`: one of each shape; `coins.scene`: every part, with
//!   `coins-run.txt`, a play script that collects every coin; `rules.scene`:
//!   on, timer, set, spawn, destroy and attach lines only, with
//!   `rules-run.txt` (pinned in `tests/fly/`), which checks each with `expect object`.
//! - `obby.scene`: the walking course (gaps sized to the jump, a lift, a wall, a
//!   spinner) and `obby-run.txt` (mode walk: finishes it; `tests/cli.rs` pins
//!   it at 0 problems).
//! - `textured.scene`: images on every shape, one missing on purpose, with
//!   `bricks/planks/tiles/rings.png` (written and pinned by
//!   `tests/textured_scene.rs` from `demo::images`; `UPDATE_PICTURES=1`
//!   rewrites them).
//! - `fonts/strokes.ttf`: a round-stroke font made in code (`tests/font_file.rs`).
//! - `menu.scene` with `menu.ui` (start menu, options, pause) and `hud.ui`, both
//!   in strokes.ttf, and `menu-run.txt` (through every screen; `tests/cli.rs`
//!   pins it).
//! - `script-api.scene` with `script-api.ui` and `scripts/script-api.script`:
//!   every script built-in for the game around the world (sound, music, UI
//!   screens and focus, timers, tracks, score, settings, keys, chance) and
//!   the events that come back; `script-api-run.txt` checks each
//!   (`tests/script_api_cli.rs` pins it).
//! - `sound.scene` with `sound.ui` and `sounds/` (music, a 3D humming engine,
//!   chiming coins, menu ticks and clicks) and `sound-run.txt` (`expect sound`
//!   at every cue; `tests/sound_cli.rs` pins it and its listen hash).
//! - `sound-buses.scene` and `sound-buses-run.txt`: the game's own bus tree,
//!   `emitter` lines with their own volume, pitch, range and bus (on a
//!   spawned copy too), and `play-sound`, `stop-sound`, `set bus` from a
//!   rule, a binding and play lines (pinned in `tests/sound_cli.rs`).
//! - `camera.scene` (every camera mode on one walk: shoulder, tunnel pull-in, a
//!   room's fixed camera, a top-down plaza) and `camera-run.txt` (pinned).
//! - `camera-motion.scene`: the camera building blocks on a fast cart
//!   (per-axis smoothing, lead, lag-max, rotation lag, and the blocks each
//!   round adds); `camera-motion-run.txt` sets and expects them (pinned).
//!   With `scripts/recenter.script`: turning the view back after a rest,
//!   built by the game from `idle_time()`, `player_turn()` and a timed turn.
//! - `camera-paths.scene`: cameras riding paths (a rail level with a cart,
//!   a rolling crane move); `camera-paths-run.txt` (pinned).
//! - `scripts/`: example game rules (`door`, `coins`, `circler.script`) that
//!   `check` passes (`tests/script_cli.rs`) and that run in the fake world
//!   (`script` tests).
//! - `physics.scene` (a ten-crate stack, balls down a ramp, a light and a heavy
//!   crate) and `physics-run.txt` (pushes one, not the other; `tests/cli.rs`
//!   pins it, `game::physics_tests` pins its 10 s state hash).
//! - `playground.scene` with `playground.ui` and `scripts/playground`, `plate`
//!   and `gem.script`: a crate pushed onto a plate opens a gate (a hit, an
//!   object track), gems the script spawns are taken and counted, a timer
//!   counts down, the HUD shows the script's values; `playground-run.txt`
//!   walks through it all (`tests/cli.rs` pins it).
//! - `hub.scene` and `room.scene` with `rooms.ui` and `scripts/hub`, `room.script`:
//!   a door loads the other scene, a `keep` value counts coins across both,
//!   taking the coin saves; `hub-run.txt` switches, restarts, starts over and
//!   loads the save (`tests/saving_cli.rs` pins it).
//! - `queries.scene` with `queries.ui` and `scripts/turret` and
//!   `queries.script`: tags and questions only (a spinning turret's ray finds
//!   and retags targets, a wall hides one; a sliding sweeper counts the
//!   tagged coins near it and names the nearest); `queries-run.txt` (pinned).
//! - `layers.scene` with `scripts/layers.script`: one layer set for colliding,
//!   touching and asking (glass solid to crates only, a grate that holds
//!   crates and drops the rest, a coin with a long touch reach, a ray among
//!   crates only); `layers-run.txt` checks each (`tests/cli.rs` pins it).
//! - `patrol.scene` with `scripts/npc.script` and `patrol.script`: walkers
//!   on a walk map (guards walk their posts, a hunter routes to the player
//!   and goes round a door that closes one gap); `patrol-run.txt`
//!   (`tests/patrol_cli.rs` pins it and the `--view walkmap` shot).
//! - `lights.scene` with `scripts/lights.script`: a closed room lit by light
//!   lines only (a lamp attached to a sliding cart, a spot whose aim a track
//!   sweeps, a lamp a plate switches, a candle flickering by a track of
//!   brightness keys, a beacon the script recolors), its sun off and its
//!   ambient light dim; `lights-run.txt` (pinned).
//! - `sun.scene`: an open yard whose scene track moves the sun across the
//!   sky (long shadows low, short at noon) and a timer dims sun and sky with
//!   `set scene`; `sun-run.txt` expects each at exact times (`tests/cli.rs` pins it).
//! - `exposure.scene`: a sunlit yard and a dark room; the live camera's auto
//!   exposure adapts walking in, three shown cameras put the yard through
//!   three tone curves; `exposure-run.txt` walks in, adds a stop, switches the curve
//!   (`tests/exposure_cli.rs` pins it and its film).
//! - `anim.scene` with `scripts/walker.script` and `models/figure.gltf` (a
//!   skinned figure made in code, `gltf::figure`): a walk with a wave blended
//!   in, a rod riding the hand bone, a crossfade to the idle; `anim-run.txt`
//!   (pinned). `anim-crowd.scene` with `scripts/crowd.script`: 100 figures
//!   for `bench`.
//! - `glass.scene`: see-through panes of three opacities one behind the other
//!   in a tank of water drawn after them (`order`), balls with lighter or no
//!   shadows, a ball a track fades; `glass-run.txt` expects the fade and
//!   changes the rest by `set` and `add` (`tests/cli.rs` pins it).
//! - `far-shadows.scene`: an avenue of pillars from 2 m to 150 m under a low
//!   sun, its `shadow-...` lines setting the sun's zones; `far-shadows-run.txt`
//!   flies up it turning (`tests/cli.rs` pins it).
//! - `showcase.scene` with `showcase/` (CC0 stone textures with every finish
//!   map, credits in `CREDITS.txt`, a lathed urn, `lamps.script`): a courtyard
//!   through an 80 s day, the sun keyed by a scene track, the lamps turned by
//!   the sun's height; `showcase-run.txt` (`tests/cli.rs` pins it,
//!   `tests/gpu.rs` matches its morning, evening and night on the card).
//! - `renderer.scene` with `scripts/renderer.script`: the window's renderer
//!   switched while it runs (bindings for Direct3D 12 and Vulkan, a script's F9
//!   flipping them; `card_switch`); `renderer-run.txt` expects each (`tests/cli.rs` pins it).
//! - `fog.scene`: a misty clearing at dawn with every `fog-*` line: a ground
//!   fog, sun shafts between standing stones, a lantern and a shadowed spot
//!   glowing in it (`volumetric`); `tests/gpu12.rs` matches it on the cards.
//!
//! `build.rs` compiles `gpu/shaders.hlsl` at build time (Windows; in
//! parallel, through its own d3dcompiler bindings).

pub mod anim;
pub mod assets;
pub mod audio;
pub mod camera;
pub mod canvas;
#[cfg(windows)]
pub mod card_switch;
pub mod collision;
pub mod compare;
pub mod control;
pub mod demo;
pub mod doctor;
pub mod font;
pub mod framing;
pub mod game;
pub mod gltf;
#[cfg(windows)]
pub mod gpu;
#[cfg(windows)]
pub mod gpu12;
#[cfg(windows)]
pub mod gpuvk;
pub mod help;
pub mod jpeg;
pub mod math;
pub mod mesh;
pub mod nav;
pub mod particles;
pub mod physics;
pub mod png;
pub mod render;
pub mod save;
pub mod scene;
pub mod scene_file;
pub mod script;
pub mod sound;
#[cfg(windows)]
pub mod sys;
pub mod text;
pub mod texture;
pub mod ui;
