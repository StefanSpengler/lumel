# Lumel

*A lumel is one pixel of stored light in a 3D scene.*

A 3D engine written from scratch in Rust, with no dependencies at all: no
graphics library, no math library, no window library. It talks to the
graphics card through its own Direct3D 11 bindings, and it has a second
renderer that draws the exact same picture on the processor alone.

![The demo world: a spinning cube, a red sphere, a gold ring and a mirror ball on a checkered floor, with sun shadows and a hazy sky](docs/screenshot.png)

On an RTX 3060 Ti the window runs the demo world above at **the monitor's full
refresh rate (120 frames per second) while using 1 to 3% of the processor**. Left
uncapped it draws about **4,700 frames per second at 1280x720**. A game-sized
world of **10,000 objects costs the graphics card 0.3 ms a frame and the
processor under 1 ms**. The processor renderer does about 120 frames per
second (8 ms a frame) on an Intel i5-12600KF using all 16 threads.

Every pixel comes from the engine's own code: soft sun shadows, shiny and
mirror-like surfaces that reflect the sky, distance fog, a sky with a sun
disc, and smoothed edges.

Worlds are plain text scene files, one block per object: coins to collect,
buttons that open doors, lava that sends you back, spawners that make more.
The window reloads a scene the moment you save it (see [Scenes](#scenes)).

It is also built to be checked without looking at a screen: every tool below
answers one question as a line of JSON, so a script or an AI coding agent can
tell whether a change worked.

![Close-up of the mirror ball reflecting the sky, with the red sphere and gold ring behind it](docs/close-up.png)

## Run it

You need [Rust](https://rustup.rs) 1.80 or newer.

```
cargo run --release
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
| V | next debug view (see below) |
| B | numbered boxes around every object on/off |
| P | pause the animation |
| R | start/stop recording your flight to `recording.txt` |
| F2 | save `screenshot.png` |
| Esc | quit |

To add your own model to the scene: `cargo run --release -- --obj model.obj`

The window needs Windows 10 or newer. `--cpu` draws on the processor instead
of the graphics card, `--software` uses Windows' built-in software driver
(WARP) for PCs without a working graphics card, `--no-vsync` draws as fast as
it can instead of waiting for the monitor, and `--seconds 10` closes the
window after 10 seconds and prints the frame rate and processor use as JSON.

## Without a window

```
cargo run --release -- shot picture.png      # save one picture
cargo run --release -- shot picture.png --camera 2.5,1.2,4.5 --look 0,1.2,-1.8
cargo run --release -- bench                 # measure the speed
cargo run --release -- bench --gpu           # the same on the graphics card
cargo run --release -- bench --gpu --scene stress   # a game-sized world: 10,000 objects
cargo run --release -- shot big.png --scene stress --objects 50000
cargo run --release -- help                  # every command and option
```

Each command prints one line of JSON, so a script can read the result:

```json
{"command":"bench","frames":120,"width":1280,"height":720,"renderer":"cpu","adapter":null,"threads":16,"shadows":true,"antialias":true,"view":"lit","boxes":false,"triangles":16892,"ms_per_frame":8.00,"fps":125.03,"ms_shadow":1.27,"ms_geometry":0.54,"ms_pixels":5.17,"ms_post":1.02,"cpu_ms_per_frame":84.90,"wall_ms_per_frame":8.00,"scene":"demo","objects":25}
```

The `ms_` numbers show how long each step of a frame took, in milliseconds.
`cpu_ms_per_frame` is how much processor time the whole program used per
frame (every thread added up), `wall_ms_per_frame` how long a frame took on
the clock. `shot` and `bench` draw on the processor unless given `--gpu`;
`renderer` and `adapter` say which one drew (the adapter is the graphics
card's name).

`--scene stress` swaps the small demo for a world of 10,000 objects
(`--objects N` for another count) made from a few shared shapes, spread over
400 x 400 m so that most of it is behind the camera or lost in the fog. It is
there to see how both renderers cope with a game-sized scene; shot, bench,
inspect, doctor and the window all take it.
Exit codes: 0 = it worked, 1 = something failed while running (for example a
model file that can't be read), 2 = a wrong argument.

## Scenes

A scene is a plain text file that lists the objects of a world, one block
per object and one setting per line. Lines starting with `#` are comments.
This is part of `scenes/coins.scene`:

```
lumel scene 1
start 0 0.6 8 0 -8          # where the camera starts: X Y Z, then turn and tilt in degrees

object coin 1
  shape ring
  at 0 0.8 4
  size 0.3
  color 0.95 0.58 0.1
  spin 0 2 0
  collectible

object lava
  shape box
  at 3 0.2 -9
  size 2 0.4 2
  color 1 0.25 0.05
  kill
```

Every object has a unique name. Besides its look (`shape`, `at`, `size`,
`turn`, `color`, `shiny` and more), an object can have parts that make it act:

- `spin X Y Z`: turns all the time, this many radians a second around each axis.
- `mover X Y Z SECONDS`: slides to X Y Z and back. With `waiting` at the end it waits for a trigger, then goes once.
- `collectible`: touching it removes it and adds 1 to the score.
- `kill`: touching it sends you back to the start (the score stays).
- `trigger start NAME` (or `stop`, `remove`): touching it starts or stops another object's mover, or removes that object.
- `spawner SECONDS MAX NAME`: makes a copy of the object NAME every SECONDS, at most MAX at a time. The copies are called "NAME #1", "NAME #2" and so on.
- `template`: the object is not in the world itself; it is only there for a spawner to copy.

### Images on surfaces

Put a PNG on any object with `texture`, and choose how often it repeats with `tile`:

```
object wall
  shape box
  size 4 2 0.5
  texture bricks.png     # path from the scene file
  tile 2                 # the image repeats twice per metre (or `tile U V`)
  color 1 0.9 0.9        # optional: tints the image
```

Boxes, balls and floors need no setup: the image is projected onto them from
three sides and sticks to the object when it moves or spins. Models (`.obj`)
use their own texture coordinates. A missing or broken image draws as a
magenta and black checker and `check` names the file, so a scene never
crashes on a bad image. Saving a changed image while the window runs shows it
right away. `scenes/textured.scene` shows each case:

![Bricks on a cube and a pillar, wood on a ball, stone on a ring, blue tiles on the floor, and a magenta checker where an image is missing](docs/textured.png)

```
cargo run --release -- check scenes/coins.scene     # every problem, with its line and a fix
cargo run --release -- format my.scene              # tidy it into the standard order
cargo run --release -- --scene scenes/coins.scene   # play it in the window
```

`check` exits with code 1 if the scene has an error. `format` keeps your
comments. `--scene FILE.scene` also works with `shot`, `bench`, `inspect`,
`doctor` and `play`; `--scene` also takes a built-in world (`demo`, `stress`,
`textured`). While the window runs, it reloads the scene every time you save
the file, keeping the camera where it is; if the file has an error, the old
scene stays and the error shows in the window title.

### Cameras

Without `camera` lines you see through the player's eyes. With them, the
scene picks how it is seen, all from the file:

```
mouse 0.25 invert-y      # degrees per mouse count; invert-y is optional
blend 0.5                # seconds to swing between cameras (0 cuts)
blend * top 1            # a slower swing into the camera "top"

camera follow
  mode orbit             # first-person, orbit, fixed or top-down
  distance 4
  shoulder 0.5           # sideways, over the shoulder
  pitch -15 -60 60       # start, lowest and highest look
  fov 60                 # up-down field of view in degrees
  smooth 0.05            # follow lag, as a half-life in seconds
  priority 10            # the highest priority starts live

camera room
  mode fixed
  at -5 3.6 -8
  look-at statue         # or `look X Y Z`
```

Orbit cameras slide in front of walls (a ball of `collide` radius, held
`hold` seconds, then eased back out over `ease-out` seconds) and ignore
objects marked `see-through`. Close to the camera the player's body is
hidden (`fade-near`). Switch cameras with a part `trigger camera NAME`, a
button `press camera NAME`, or `use-camera NAME` in a play script; look
through one with `shot out.png --scene FILE.scene --camera NAME`.
`scenes/camera.scene` has all four kinds on one walk.

### Building your own camera moves

There is no zoom button or shoulder swap built in. Instead a camera has
plain settings you can change while the game runs, and you build those
moves yourself:

```
cursor locked                                   # hide the mouse; every move turns the view
bind mouse-right set camera follow fov 40 0.2   # hold to zoom in over 0.2 s...
bind mouse-right release set camera follow fov 60 0.2   # ...let go to zoom out
bind q set camera follow offset -0.6 1.6 0 0.25 # swap shoulders
bind wheel add camera follow distance -0.5      # the wheel pulls the camera in

camera follow
  mode orbit
  target player          # or any object by name
  offset 0.6 1.6 0       # right, up, back from the target's feet
  rotate 0 0 0           # extra turn: yaw, pitch, roll (roll tilts the view)

track intro              # keyframes over time, for a camera or an object
  camera follow          # or `moves NAME` to move an object
  key 0 fov 70
  key 2 fov 50 smooth
```

`set` changes a setting (over some seconds, if you give them), `add` adds to
it, and `play-track NAME` plays a track. A camera can also draw flat with
`projection orthographic`, draw into part of the window with `viewport X Y
WIDTH HEIGHT` (with `show on` it draws even when it isn't the live one, so
you get split screens and minimaps), and skip objects with `hide LAYER`.
`scenes/camera-blocks.scene` uses the bindings, offsets and tracks.

## Walking

Press G to switch between flying and walking. Walking, you are a body 1.8 m
tall that stands on things, bumps into walls and slides along them:

- W A S D walk at 5 m/s, Shift runs at 9 m/s.
- Space jumps. Hold it for a full jump (1.5 m high, 0.4 s to the top), tap
  it for a short hop (about 0.6 m). A jump pressed just before landing, or
  just after walking off an edge, still counts.
- Steps up to 0.3 m and slopes up to 45 degrees walk up by themselves.
- Standing on something that moves or spins carries you with it.
- Falling below the world puts you back at the start.

Boxes, balls, grids and models are solid. Rings, collectibles and templates
are not. `solid off` makes an object one you walk through (a pressure
plate), and `solid box` makes a ring or model collide as its box. A line
`player walk` near the top of a scene starts it walking.

`scenes/obby.scene` is a short course to try it: steps, a ramp, a gap to
jump at a walk and a longer one that needs a run, a lift, a slanted wall to
slide along, a spinning platform, lava and a coin behind a door.
`scenes/obby-run.txt` finishes it:

```
cargo run --release -- --scene scenes/obby.scene
cargo run --release -- play scenes/obby-run.txt --film film.png
```

Play scripts can check walking too: `expect on-ground`, `expect in-air`,
`expect standing-on NAME` and `expect near NAME R` (your eyes within R metres
of the object's real shape, so a turned wall counts only where it really is).

### Things that fall and get pushed

Add `body` to an object and it falls, stacks, tips over and gets pushed
when you walk into it:

```
object crate
  shape box
  at 0 0.4 4
  size 0.8
  body
  mass 15          # kg (default: 100 kg a cubic metre)
  bounce 0.3       # 0 = lands dead, 1 = bounces all the way back
  friction 0.6     # 0 = ice, 2 = very grippy
```

Same input, same result: the same walk pushes the same crates the same way
every time. `gravity X Y Z` and `push NEWTONS` near the top of a scene change
the pull and how hard you push. While the game runs, rules and scripts can
read and change a body's `velocity`, `mass`, `bounce` and `friction`, read
whether it is `asleep` (resting), and get a `hit` event when two objects
start touching. `scenes/physics.scene` has a stack, a ramp and two crates.

## Rules

Small reactions go right in the scene file, with no code: when something
happens (`on EVENT`), do something (a command).

```
timer drop 1 repeat                 # fires every second
on start spawn lamp at platform     # scene-wide rules go above the objects
on timer drop spawn lantern at dropper

object button
  shape box
  on touched set object door at 0 4.6 -2 1.5 in-out   # slide the door up over 1.5 s
  on touched set object self color 0.9 0.8 0.2        # self is this object
  on finished at set object self color 0.3 0.7 0.3    # when its move is done
```

Events: `start`, `timer NAME`, `event NAME` (sent by an `emit NAME`
command), and per object `touched`, `left`, `collected`, `spawned`,
`destroyed`, `hit` and `finished PROPERTY`. Commands: `set` and `add` any
property, `spawn TEMPLATE [at X Y Z | at NAME]`, `destroy NAME`, `attach
NAME to PARENT`, `detach NAME`, `start`/`stop` a mover, `play-track`,
`emit NAME`. `lumel help scene` lists every property, and
`scenes/rules.scene` uses each kind of line.

## Scripts

When a game needs more than one-line rules (counting, choosing, waiting),
give it a script. A `script` line above the objects is the scene's own; one
inside an object belongs to that object, and `self` is that object (every
copy of a template gets its own):

```
script scripts/playground.script        # the scene's script

object gem
  shape ball
  template
  script scripts/gem.script             # each gem copy runs its own
```

```
-- gem.script
function on_touched(object, other)
  emit("gem_taken", self)               # tell the scene's script
  destroy(self)
end

-- playground.script
local gems = 0
function on_gem_taken(gem)
  gems = gems + 1
  set_value("gems", gems)               # a UI label "Gems: {gems}" shows it
end
```

A script reacts to the same events as rules, with `on_EVENT` functions,
plus `on_step` (every step) and any name it sends with `emit`. Scripts can
find objects, read and change any property, spawn and destroy, push bodies
(`impulse`), read keys and run any command. All scripts together get a fixed
amount of work per step (`script-budget`); a script that runs over stops with
an error naming its line, and the game carries on. Saving a script while the
window runs reloads it.

`lumel check` checks a scene's scripts with their file and line, `lumel help
script` lists the whole language, and play scripts can `expect log "TEXT"`,
`expect value NAME "TEXT"` and `expect no-errors`. `scenes/playground.scene`
is a small game made this way: push the crate onto the plate to open the
gate, then take the gems. `scenes/playground-run.txt` plays it through.

## Switching scenes

A game can be several scene files. `load-scene NAME` (a command, so it works
in an `on` line, a UI button, a `bind` and a play script) or `load_scene(NAME)`
in a script replaces the whole world with `NAME.scene` from the same folder,
at the end of the step; `restart-scene` loads the running one again. Values
marked `keep` carry over, everything else starts fresh from the file:

```
# hub.scene
value coins 0 keep                  # a value that lives across scenes

object door
  shape box
  solid off
  on touched load-scene room        # walk in: the room replaces the hub
```

The old scene hears `leaving(to)` (its scripts can still save), the new one
`start`, then `scene_loaded(from)`; `scene()` names the running scene. Step
count and random numbers go on, so a run across switches replays exactly,
and play scripts check where they are with `expect scene room`. `lumel check`
reports a `load-scene` whose scene file isn't there.

## Saving

Scripts save and load named slots. A save holds the game's values and the
scene it was made in; loading switches to that scene with those values:

```
-- room.script
function on_collected(coin)
  set_value("coins", value("coins") + 1)
  save("slot1")                      -- or save("slot1", ["coins"]) for some values
end

-- hub.script
function on_load_game()               -- a `bind l emit load_game` line sends it
  if not load("slot1") then print("no save yet") end
end
```

Also `has_save`, `delete_save` and `saves()`. A scene names its game and
format with `game Lumel Rooms` and `save-version 1`; after a load the scene
hears `save_loaded(version)`, so an old save can be brought up to date. Saves
are short text files with a checksum, in `Saved Games\Lumel\<game>` (`lumel
doctor` prints where; `--saves DIR` or `LUMEL_SAVES` puts them elsewhere).
Each write goes to a temp file first and keeps the last save as `.bak`; a
damaged save falls back to it. `play`, `shot` and the other commands without a
window save into a throwaway folder unless given `--saves`.
`scenes/hub.scene` and `scenes/room.scene` use all of it, and
`scenes/hub-run.txt` plays it through.

## Tags

A tag is a name an object carries, so scripts can treat a group alike
without listing names. `tag` lines go on objects and templates (copies get
the template's tags), and scripts change them while the game runs:

```
object coin
  shape ball
  template
  tag coin pickup                     # every spawned coin is a coin and a pickup
```

```
for c in tagged("coin") do set(c, "color", vec(1, 0.8, 0)) end   -- ID order
if has_tag(hit.object, "target") then
  untag(hit.object, "target")
  tag(hit.object, "found")
end
```

Also `first_tagged(NAME)` and `tags(object)`. `tags` is an object property
like any other: `set object crate tags enemy loot`, `expect object crate tags
enemy loot`, and `inspect` lists it. A play script counts them with `expect
tagged found 3`. A game can use up to 256 tag names. `lumel check` warns
about a tag a script asks for that nothing ever sets, and suggests the
closest one.

## Lights

Any object can give light, with a shape or without: a point light shines all
round, a spot along its aim. The light moves, turns and is copied with its
object, so attaching it to something makes it a headlight or a lantern:

```
object lamp
  at 2 1 0
  light point
  light-color 1 0.8 0.6
  brightness 8                        # the light 1 m away
  range 6                             # fades smoothly to nothing here
```

Every light line is an object property (`light`, `shine`, `light-color`,
`brightness`, `range`, `aim`, `cone`, `light-shadows`), so `set object lamp
shine off`, tweens, tracks and scripts (`lamp.brightness = 3`) all change it.
A flicker is a looping track of `brightness` keys; a sweeping searchlight a
track of `aim` keys (see `scenes/lights.scene`). Up to 256 lights light one
view (64 in any one part of it; the first in the file win), and drawing cost
stays flat as lights are added. Without `light-shadows on`, light passes
through walls. With it, a spot casts soft shadows like the sun's (up to 8
spots; point lights cast none), redrawn only when the spot or something near
it moves; a spot inside its own lamp shade is not shadowed by the shade.
`inspect --pixel X,Y` names the lights reaching a pixel.

## Asking the world questions

Scripts ask what is where. Every question looks at the world as it is right
now, including what moved, spawned or was destroyed earlier in the same step:

```
local hit = raycast(self.at, vec(0, 0, -1), 20, {ignore = [self], without = ["glass"]})
if hit != nil then print(hit.object.name .. " at " .. hit.distance) end

local near = overlap_sphere(find("sweeper").at, 2.5, {tags = ["coin"]})
local closest = nearest(self.at, 30, {tags = ["coin"]})
```

| Question | Answers |
|---|---|
| `raycast(from, dir, max)` | the first hit, or nil |
| `raycast_all(from, dir, max)` | every hit, nearest first |
| `spherecast(from, radius, dir, max)`, `boxcast(from, half, dir, max)` | the first thing a moving ball or box meets |
| `overlap_sphere(center, radius)`, `overlap_box(center, half)` | everything inside, in ID order |
| `nearest(point, max)` | the closest object, or nil |

A hit has `object`, `point`, `normal`, `distance` and `inside` (the question
started inside it: distance 0). Every question takes an optional filter as
its last value: `tags` (carries at least one), `without` (carries none), `solid`
(true or false) and `ignore` (a list of objects). Ties go to the lower ID, so
the same run gives the same answers every time. Objects are tested by their
real shape, turned and sized; meshes by their triangles. Every shape and
triangle tested counts toward the script budget. `scenes/queries.scene` is a turret that
finds targets with a ray and a sweeper that counts coins near it;
`scenes/queries-run.txt` plays it through.

## Sound

Sounds are set in the scene and UI files too. A `sound` line names a cue and
its files (WAV or QOA, relative to the file), with how it plays:

```
sound chime sounds/chime.wav pitch 0.95 1.05 copies 4
sound hum sounds/hum.wav volume 0.6 3d 2 30 loop
sound song sounds/song.qoa volume 0.4 bus music loop
music song
```

Options: `volume V`, `pitch LO HI` (picked per play), `priority N`, `copies N`
(at most N at once), `bus master|music|effects|ui`, `3d REF MAX` (full volume
up to REF metres, quieter out to MAX, panned from the camera) and `loop`.
Several files: each play picks one. `music CUE` plays from the start and
crossfades when a scene with other music loads. On an object, `sound CUE`
plays when it is collected, kills or triggers, and `emitter CUE` plays from it
for as long as it is there. In UI files, buttons take `press-sound CUE` and
`focus-sound CUE`, and the actions `play CUE` and `volume BUS -10` work like
`text-size`.

The sound is part of the fixed step, so a run always sounds the same:

```
cargo run --release -- listen scenes/sound.scene --script scenes/sound-run.txt --out run.wav
```

writes the run's sound to a WAV file and prints how loud it is. Play scripts
check it with `expect sound CUE` (it started in this frame), `expect sound
CUE within N` and `expect silent`. `--mute` (or `LUMEL_MUTE=1`) keeps the
window quiet. `scenes/sound.scene` has music, a humming engine, coins that
chime and a menu that clicks; its sounds are made in code by
`tests/sound_files.rs`.

## Tools for checking your work

### What is the picture made of? Debug views

`--view depth`, `normals`, `shadow` or `objects` (or V in the window) shows one
ingredient of the picture instead of the finished light. `--boxes` (or B)
draws each object's box with its index number.

![Four debug views of the demo world: distance as gray, surface directions as colors, sunlight in white and shadow in dark blue, and every object in its own flat color with a numbered box](docs/views.png)

From left to right: how far away each pixel is (lighter is farther), which way
each surface faces, where the sun reaches (white) and where it doesn't (dark),
and which object each pixel belongs to, with numbered boxes.

### Can the camera see it? `inspect`

```
cargo run --release -- inspect --pixel 640,360
```

For every object: how many pixels of it are on screen, how much of it is
hidden behind something else, how much of it is in sunlight, and where it is
on screen. `--pixel X,Y` also says which object that pixel shows, how far
away it is and whether it is in the sun. One object's entry:

```json
{"index":0,"name":"orange cube","visible_pixels":4876,"unblocked_pixels":4876,"blocked":0.00,"sunlit":0.58,"screen_box":[170,124,250,201],"center":[-3.40,1.60,0.00],"size":[2.67,2.17,2.66]}
```

### Show me that one thing: `--frame`

```
cargo run --release -- shot ring.png --frame "gold ring"
```

Points the camera at an object (by name or index) from a side where nothing
is in front of it. It tries views around the object and keeps the first one
that hides at most 5% of it. Works with `shot`, `inspect`, `play` and the window.

### Will anything draw wrong? `doctor`

```
cargo run --release -- doctor
```

Lists the ways a scene silently looks wrong, each with a fix: an object outside
the area that gets shadows, triangles facing inward (invisible from outside),
numbers that are not numbers, a mirroring or zero scale, two objects in exactly
the same place, the camera inside an object or too far away, a sun below the
horizon. `shot` and `inspect` count these warnings in their JSON and print them.

### Does moving around work? Input scripts and `play`

An input script says what is held, turned and pressed, frame by frame, 60
frames a second:

```
# fly in, drop low, turn around
hold W 60            # W held for 60 frames (1 second)
hold Q 25
hold W Shift 30
turn 180 0 60        # turn 180 degrees right, spread over 60 frames
press V              # next debug view, on the next frame
wait 1
```

Also: `camera X Y Z YAW PITCH`, `time SECONDS`, `paused`, `mode walk|fly`, `view NAME` and
`shadows on|off` (likewise `antialias` and `boxes`) at the top to set the
start, and `hold KEYS turn RIGHT UP N` to do both at once. A wrong line is
reported by its number.

```
cargo run --release -- play fly.txt --film film.png --trace trace.jsonl
```

`play` moves the camera exactly like the window does and checks the path: it
flags a **jump** (moved faster than flying allows), a **snap** (the view turned
more than 30 degrees in one frame), being **inside** an object's box, and
passing **through** a flat object like the floor. `--trace` writes where the
camera is at every frame. `--film` saves 12 frames of the run as one picture,
with a red border where something was flagged:

![A filmstrip of 12 frames flying towards the red sphere and into it; the frames inside the sphere have a red border](docs/film.png)

Press R in the window to record your own flight; `play recording.txt` replays
it exactly, down to the last bit. A recording made in a scene stores the
scene's fingerprint, and `play` refuses the scene if it has changed since
(comments and spacing don't count). With `--scene FILE.scene`, the window
reloads the scene file whenever you save it, keeping the camera where it is;
a file with an error keeps the old scene and shows the error in the title.

In a scene with coins, buttons and spawners, `expect` lines check the world
at that frame, and `play` exits with code 1 naming each one that failed:

```
scene coins.scene
hold W 120
expect score 3
expect gone coin 3
expect exists door
```

Also `expect at-start` (sent back by something deadly), and while walking
`expect on-ground`, `expect in-air`, `expect near NAME R` (eyes within R metres of its real shape)
and `expect standing-on NAME`. The JSON gives the
final `score`, and `--trace` lists what happened at every frame
(`"events":["collected coin 1"]`). `scenes/coins-run.txt` collects every coin
in `scenes/coins.scene`.

### Did my change alter the picture? `diff` and picture tests

```
cargo run --release -- diff before.png after.png --out changes.png
```

Says how many pixels differ, by how much and where, and with `--out` saves the
picture with every changed pixel in red.

`cargo test --release --test pictures` renders eight fixed views and compares
them with the reference pictures in `tests/pictures/`. When a change is meant
to alter them, look at the new pictures the failure points to, then accept them
with `UPDATE_PICTURES=1 cargo test --release --test pictures`.

## How a frame is drawn

1. **Place everything.** Each object gets its position and spin for the current moment.
2. **Shadows.** The scene is drawn once more from the sun's point of view, keeping
   only how far away each spot is. Later, a point is in shadow if something
   sits between it and the sun. Sixteen nearby samples are blended so shadow
   edges come out soft instead of jagged.
3. **Triangles to screen.** Every triangle is moved into camera space, cut where
   it goes behind the camera, dropped if it faces away, and turned into pixel
   coordinates.
4. **Pixels.** The image is split into horizontal strips that all CPU threads
   work on at once, and each thread lights four pixels at a time with exactly
   the same math as one at a time. For each pixel a depth buffer keeps only the nearest
   surface, which then gets its light: sun, sky light, a highlight, sky
   reflections and fog. Neighbouring triangles share their edges exactly, so
   there are no gaps or doubled pixels along the seams. Anything nothing covers
   becomes sky.
5. **Smooth edges.** A final pass (FXAA) softens the stair-stepping along edges.

The picture is the same for any number of threads, down to the last pixel.

### On the graphics card

The graphics card follows the same steps, written as shaders
(`src/gpu/shaders.hlsl`): a shadow pass from the sun, the scene with the same
lighting, the sky behind everything, and the same edge smoothing. The
processor only works out where each object is and hands that over, so it
stays almost idle: it skips every object that lies wholly outside the
camera's view (or, for shadows, outside the sun's shadow box), puts what is
left in one buffer, and draws all objects that share a shape with one call.
In the 10,000-object stress world the bench's camera sees about 3,000 of
them and the shadow box holds about 370, sent in at most 4 draw calls per
pass. The shaders are compiled while lumel is built, so the program doesn't
spend its start compiling them. Each frame waits until the monitor can take
it and only then reads the keys and mouse, so what you press is on screen about 17 ms
later on a 120 Hz monitor (42 ms without that wait). A fixed
60-steps-a-second clock moves the camera, so movement is the same at any
frame rate.

The processor renderer stays as the reference: `cargo test --release --test gpu`
draws every view on both and checks that at most 0.5% of the pixels differ by
more than 3 brightness levels (1.5% with the numbered boxes). Today 0.02%
differ, all along triangle edges. The test also runs on WARP, so it works on
a PC without a graphics card.

## Code layout

| Folder or file | What it does |
|---|---|
| `src/math/` | vectors, matrices and boxes |
| `src/mesh/` | triangle meshes: built-in shapes and the `.obj` loader |
| `src/scene/` | what to draw: objects, materials, sun, sky and fog |
| `src/scene_file/` | scene files: reading, checking and saving them, and building the world from one |
| `src/camera.rs` | where the view comes from |
| `src/render/` | the frame steps above, one file per step, plus debug views and `inspect` |
| `src/gpu/` | the same frame on the graphics card: passes, shaders and timing |
| `src/sys/` | hand-written bindings to Windows: Direct3D 11, the swap chain, the shader compiler, windows |
| `src/canvas/` | lines and number labels drawn on finished pictures |
| `src/doctor.rs` | the scene warnings |
| `src/framing.rs` | pointing the camera at one object |
| `src/control/` | moving the camera in fixed steps, input scripts, the motion check |
| `src/audio/` | sound files, the mixer and the sound device |
| `src/sound/` | a game's sounds: cues from scene and UI files, played in the step |
| `src/png/` | saving and reading compressed pictures |
| `src/compare.rs` | how two pictures differ |
| `src/demo.rs` | the demo world |
| `src/main.rs` and the rest of `src/*.rs` | the app: the window, its game loop and every command |

Tests: `cargo test --release`

## License

MIT, see [LICENSE](LICENSE).
