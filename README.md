# Lumel

*A lumel is one pixel of stored light in a 3D scene.*

A 3D engine written from scratch in Rust that draws everything on the CPU,
with no graphics card code and no graphics library.

![The demo world: a spinning cube, a red sphere, a gold ring and a mirror ball on a checkered floor, with sun shadows and a hazy sky](docs/screenshot.png)

It runs the demo world above at **about 60 frames per second at 1280x720**
on an Intel i5-12600KF (10 cores, 16 threads). On a single thread it does
about 9 frames per second.

Every pixel comes from the engine's own code: soft sun shadows, shiny and
mirror-like surfaces that reflect the sky, distance fog, a sky with a sun
disc, and smoothed edges. The only dependency, [`minifb`](https://crates.io/crates/minifb),
opens the window and shows the finished picture.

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
| Space / Q | up / down |
| Shift | move faster |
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

## Without a window

```
cargo run --release -- shot picture.png      # save one picture
cargo run --release -- shot picture.png --camera 2.5,1.2,4.5 --look 0,1.2,-1.8
cargo run --release -- bench                 # measure the speed
cargo run --release -- help                  # every command and option
```

Each command prints one line of JSON, so a script can read the result:

```json
{"command":"bench","frames":120,"width":1280,"height":720,"threads":16,"shadows":true,"antialias":true,"view":"lit","boxes":false,"triangles":16892,"ms_per_frame":16.62,"fps":60.18,"ms_shadow":2.40,"ms_geometry":0.56,"ms_pixels":10.76,"ms_post":2.89}
```

The `ms_` numbers show how long each step of a frame took, in milliseconds.
Exit codes: 0 = it worked, 1 = something failed while running (for example a
model file that can't be read), 2 = a wrong argument.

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

Also: `camera X Y Z YAW PITCH`, `time SECONDS`, `paused`, `view NAME` and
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
it exactly, down to the last bit.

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
   work on at once. For each pixel a depth buffer keeps only the nearest
   surface, which then gets its light: sun, sky light, a highlight, sky
   reflections and fog. Neighbouring triangles share their edges exactly, so
   there are no gaps or doubled pixels along the seams. Anything nothing covers
   becomes sky.
5. **Smooth edges.** A final pass (FXAA) softens the stair-stepping along edges.

The picture is the same for any number of threads, down to the last pixel.

## Code layout

| Folder or file | What it does |
|---|---|
| `src/math/` | vectors, matrices and boxes |
| `src/mesh/` | triangle meshes: built-in shapes and the `.obj` loader |
| `src/scene/` | what to draw: objects, materials, sun, sky and fog |
| `src/camera.rs` | where the view comes from |
| `src/render/` | the frame steps above, one file per step, plus debug views and `inspect` |
| `src/canvas/` | lines and number labels drawn on finished pictures |
| `src/doctor.rs` | the scene warnings |
| `src/framing.rs` | pointing the camera at one object |
| `src/control/` | moving the camera in fixed steps, input scripts, the motion check |
| `src/png/` | saving and reading compressed pictures |
| `src/compare.rs` | how two pictures differ |
| `src/demo.rs` | the demo world |
| `src/main.rs` and the rest of `src/*.rs` | the app: the window and every command |

Tests: `cargo test --release`

## License

MIT, see [LICENSE](LICENSE).
