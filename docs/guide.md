# Lumel guide

A tour of what Lumel can do, for after the [README](../README.md). It says
what exists and which example shows it. The exact form of every line is in
`lumel help scene`, `lumel help script`, `lumel help ui` and `lumel help
play`, which are generated from the parsers. Here `lumel` stands for
`cargo run --release --`.

## A first game

A game is a folder of text files: scenes list the objects, scripts hold the
rules, and `.ui` files draw menus and the HUD. The window reloads a file as
soon as you save it. Here is a complete game with one coin to pick up:

```
# coins.scene
lumel scene 1
start 0 1.6 4 0 0            # where the player starts: X Y Z, turn, tilt
player walk
script coins.script

object floor
  shape box
  at 0 -0.5 0
  size 20 1 20

object coin
  shape ring
  at 0 0.8 -2
  color 0.95 0.58 0.1
  spin 0 2 0
  collectible
```

```
-- coins.script
local coins = 0

function on_collected(coin)
  coins = coins + 1
  print("coins: " .. coins)
end
```

An input script holds keys down for a number of steps and then checks the
world:

```
# run.txt
scene coins.scene
hold W 90                    # hold W for 90 steps (1.5 seconds)
expect score 1
expect gone coin
expect log "coins: 1"
expect no-errors
```

`lumel play run.txt` runs it. If any `expect` is false, it exits with 1 and
says which one. Most examples in `scenes` come with a `-run.txt` like it.
`playground.scene` is a larger one: push a crate onto a plate to open a gate,
then take the gems behind it while a HUD counts the points.

Every command except the window prints one line of JSON and exits with 0 when
it worked, 1 when something failed and 2 for a wrong argument.

| Command | Answers |
|---|---|
| `shot` | a picture, from any camera, or aimed at one object with `--frame` |
| `inspect` | how much of each object is on screen, hidden or in sunlight |
| `doctor` | things that will silently draw wrong, each with a fix |
| `check` | every problem in a scene, script or UI file, with its line |
| `play` | runs an input script and checks its `expect` lines |
| `diff` | how two pictures differ, with the changed pixels marked in red |
| `bench` | how long each step of a frame takes |

`cargo test --release` runs every test, including picture tests that compare
eight fixed views against reference images in `tests/pictures`.

## The window

```
cargo run --release
cargo run --release -- --scene scenes/obby.scene
```

| Key | Does |
|---|---|
| W A S D | move |
| Space / Q | up / down (walking: Space jumps) |
| Shift | move faster |
| G | walk or fly |
| Mouse drag or arrow keys | look around |
| F | shadows on/off |
| T | smooth edges on/off |
| V | next debug view |
| B | numbered boxes around every object on/off |
| P | pause the animation |
| R | start/stop recording your run to `recording.txt` |
| F2 | save `screenshot.png` |
| Esc | quit |

`--cpu` draws on the processor instead of the graphics card, `--software`
uses WARP (Windows' built-in software driver) on PCs without a working
graphics card, `--no-vsync` draws as fast as it can instead of waiting for
the monitor, `--obj model.obj` adds a model, and `--seconds 10` closes the
window after 10 seconds and prints the frame rate and processor use.

On an RTX 3060 Ti the window has run the demo world at the monitor's full
120 frames per second using 1 to 3% of the processor.

## Commands without a window

Each command prints one JSON line. A `bench` line looks like this:

```json
{"command":"bench","frames":120,"width":1280,"height":720,"renderer":"cpu","adapter":null,"threads":16,"shadows":true,"antialias":true,"view":"lit","boxes":false,"triangles":16892,"ms_per_frame":9.92,"fps":100.85,"ms_shadow":1.56,"ms_geometry":0.68,"ms_pixels":6.45,"ms_post":1.21,"cpu_ms_per_frame":98.96,"wall_ms_per_frame":9.92,"scene":"demo","objects":25,"ms_step":0.01}
```

The `ms_` numbers are how long each step of a frame took. `cpu_ms_per_frame`
is the processor time of every thread added up, `wall_ms_per_frame` the time
on the clock. `shot` and `bench` draw on the processor unless given `--gpu`;
`renderer` and `adapter` say which one drew. What every key of every command
means is written in `src/json.rs`.

`--scene stress` swaps the demo for a world of 10,000 objects (`--objects N`
for another count) spread over 400 x 400 m, to see how both renderers cope
with a game-sized scene. `--scene textured` is the same world with images.

## What a game can use

Each part below is a set of lines in the game's files. The example scene
named in each part uses all of them, and most have a `-run.txt` that plays
them through and checks the result.

**Objects** have a look (`shape`, `at`, `size`, `turn`, `color`, `shiny` and
more) and parts that make them act: `spin`, `mover` (slides there and back,
or waits for a trigger), `collectible`, `kill` (sends you back to the start),
`trigger`, `spawner` and `template` (only there to be copied).
Example: `scenes/coins.scene`.

**Images on surfaces.** `texture FILE.png` and `tile N` put a PNG on any
object. Boxes, balls and floors need no setup; `.obj` models use their own
texture coordinates. A missing image draws as a magenta checker, and `check`
names the file. Example: `scenes/textured.scene`.

![Bricks on a cube and a pillar, wood on a ball, stone on a ring, blue tiles on the floor, and a magenta checker where an image is missing](textured.png)

**Cameras.** Without `camera` blocks you see through the player's eyes. A
camera can be first-person, orbit, fixed or top-down, with its own field of
view, smoothing, and blends between cameras. Orbit cameras slide in front of
walls. Zoom or a shoulder swap are not built in: they are `bind` lines that
`set` or `add` to a camera's settings, and `track` blocks animate any setting
over time. Cameras can also draw flat (`projection orthographic`) or into
part of the window, for split screens and minimaps. Examples:
`scenes/camera.scene`, `scenes/camera-blocks.scene`.

**Walking.** You are a body 1.8 m tall that walks at 5 m/s, runs at 9 m/s and
jumps 1.5 m (a tap gives a short hop). Steps up to 0.3 m and slopes up to 45
degrees walk up by themselves, and moving platforms carry you. `player walk`
starts a scene walking. Example: `scenes/obby.scene`, a short obstacle course.

**Physics.** `body` makes an object fall, stack, tip over and get pushed,
with `mass`, `bounce` and `friction`. The same walk pushes the same crates
the same way every time. Example: `scenes/physics.scene`.

**Rules** are one-line reactions in the scene file: `on EVENT` then a
command, such as `on touched set object door at 0 4.6 -2 1.5 in-out`, plus
`timer` lines. Example: `scenes/rules.scene`.

**Scripts** are for anything that needs counting, choosing or waiting. A
script belongs to the scene or to one object, reacts to events with
`on_EVENT` functions, and can read and change any property, spawn, destroy,
push bodies and run any command. All scripts share a fixed amount of work per
step (`script-budget`), so a runaway loop stops with an error instead of
freezing the game. Example: `scenes/playground.scene`.

**Menus and HUDs** come from `.ui` files: screens, buttons, labels that show
a script's values as `{name}`, and focus that works with keys. Example:
`scenes/menu.scene` with `menu.ui` and `hud.ui`.

**Several scenes and saving.** `load-scene NAME` switches to another scene
file, values marked `keep` carry over, and scripts `save` and `load` named
slots. Saves are short text files with a checksum in `Saved Games\Lumel\GAME`
(`--saves DIR` puts them elsewhere), and each write keeps the last save as a
`.bak` to fall back to. Example: `scenes/hub.scene` and `scenes/room.scene`.

**Tags and questions about the world.** Objects carry tags that scripts look
up (`tagged`, `has_tag`). Scripts ask `raycast`, `spherecast`, `boxcast`,
`overlap_sphere`, `overlap_box` and `nearest`, which test each object's real
shape and break ties by ID, so the same run gives the same answers. Example:
`scenes/queries.scene`.

**Lights.** Any object can be a point light or a spot, and moves with its
object. Up to 256 lights light one view, and the cost stays flat as lights
are added. Up to 8 spots can cast soft shadows (`light-shadows on`).
Every light setting is a property, so tracks and scripts can make flicker or
a sweeping searchlight. Example: `scenes/lights.scene`.

**Sound.** `sound` lines name cues (WAV or QOA files) with volume, pitch,
looping and 3D falloff; `music` crossfades between scenes. Sound runs inside
the fixed step, so `lumel listen` writes a run's sound to a WAV file and play
scripts can `expect sound CUE`. Example: `scenes/sound.scene`.

## Checking tools

**Debug views.** `--view depth`, `normals`, `shadow`, `objects` or
`cascades` (V in the window) shows one ingredient of the picture;
`cascades` colors each pixel by the sun shadow zone it reads. `--boxes` (B) draws each
object's box with its index number.

![Four debug views of the demo world: distance as gray, surface directions as colors, sunlight in white and shadow in dark blue, and every object in its own flat color with a numbered box](views.png)

**`inspect`** reports, for every object, how many of its pixels are on
screen, how much is hidden behind something, how much is in sunlight, and
where it is on screen. `--pixel X,Y` says what one pixel shows.

**`--frame NAME`** points the camera at an object from a side where nothing
is in front of it. It works with `shot`, `inspect`, `play` and the window.

**`doctor`** lists the ways a scene silently looks wrong, each with a fix:
objects past the camera's far limit, triangles facing inward, a zero scale,
two objects in the same place, the camera inside an object.

**`play`** runs an input script (`hold`, `turn`, `press`, `wait`, then
`expect` lines) exactly like the window would, and flags a jump, a snap of
more than 30 degrees in one step, being inside an object, or passing through
a floor. `--trace` writes the camera and events of every step, and `--film`
saves 12 frames as one picture with a red border where something was flagged:

![A filmstrip of 12 frames flying towards the red sphere and into it; the frames inside the sphere have a red border](film.png)

Press R in the window to record your own run; `play recording.txt` replays it
to the last bit, and refuses a scene that changed since it was recorded.
`replay recording.txt` checks the game state after every frame against the
hashes the recording kept and names the first frame that differs; `--at 130
--shot f.png --state` jumps there and looks. `--make-check` keeps it as a
saved play-through that `lumel checks` replays after every change, naming
the first frame whose state or picture differs (`lumel help replay`).

**`diff A.png B.png --out red.png`** says how many pixels differ and saves
the changed ones in red. The picture tests (`cargo test --release --test
pictures`) compare eight fixed views with `tests/pictures/`. When a change is
meant to alter them, look at the new pictures the failure points to, then
accept them with `UPDATE_PICTURES=1 cargo test --release --test pictures`.

## How a frame is drawn

1. Every object gets its position and spin for the current moment.
2. Shadows: the view out to `shadow-distance` is cut into up to four zones,
   near ones finer, and the scene is drawn from the sun once per zone,
   keeping only distance. A point is in shadow if something sits between it
   and the sun; samples are blended so edges are `shadow-softness` metres
   soft, and each zone moves by whole texels so edges never crawl.
3. Every triangle is moved into camera space, cut where it goes behind the
   camera, dropped if it faces away, and turned into pixel coordinates.
4. The image is split into strips that all processor threads work on at
   once. A depth buffer keeps the nearest surface per pixel, which then gets
   sun, sky light, highlights, sky reflections and fog. Neighbouring
   triangles share their edges exactly, so seams have no gaps.
5. A last pass (FXAA) smooths the stair steps along edges.

The picture is the same for any number of threads, down to the last pixel.

The graphics card follows the same steps as shaders (`src/gpu/shaders.hlsl`).
The processor only works out where each object is: it skips objects outside
the view or a sun shadow zone, and draws all objects that share a shape
with one call. In the 10,000-object world the bench camera sees about 3,000
of them, sent in at most 4 draw calls per pass. Each frame waits for the
monitor before reading the keys and mouse, so input reaches the screen about
17 ms later on a 120 Hz monitor.

## Where the code lives

[src/lib.rs](../src/lib.rs) has the map of the modules. Each module keeps its
notes and recipes at the top of its own source file.
