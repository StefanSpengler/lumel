# rust3d

A 3D engine written from scratch in Rust that draws everything on the CPU,
with no graphics card code and no graphics library.

![The demo world: a spinning cube, a red sphere, a gold ring and a mirror ball on a checkered floor, with sun shadows and a hazy sky](docs/screenshot.png)

It runs the demo world above at **about 55 frames per second at 1280x720**
on an Intel i5-12600KF (10 cores, 16 threads). On a single thread it does
about 9 frames per second.

Every pixel comes from the engine's own code: soft sun shadows, shiny and
mirror-like surfaces that reflect the sky, distance fog, a sky with a sun
disc, and smoothed edges. The only dependency, [`minifb`](https://crates.io/crates/minifb),
opens the window and shows the finished picture.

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
| P | pause the animation |
| F2 | save `screenshot.png` |
| Esc | quit |

To add your own model to the scene: `cargo run --release -- --obj model.obj`

## Without a window

```
cargo run --release -- shot picture.png      # save one picture
cargo run --release -- shot picture.png --camera 2.5,1.2,4.5 --look 0,1.2,-1.8
cargo run --release -- bench                 # measure the speed
cargo run --release -- help                  # every option
```

`shot` and `bench` print one line of JSON, so a script can read the result:

```json
{"command":"bench","frames":120,"width":1280,"height":720,"threads":16,"shadows":true,"antialias":true,"triangles":16892,"ms_per_frame":17.99,"fps":55.58,"ms_shadow":2.61,"ms_geometry":0.60,"ms_pixels":11.64,"ms_post":3.15}
```

The `ms_` numbers show how long each step of a frame took, in milliseconds.
Exit codes: 0 = it worked, 1 = something failed while running (for example a
model file that can't be read), 2 = a wrong argument.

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
| `src/math/` | vectors and matrices |
| `src/mesh/` | triangle meshes: built-in shapes and the `.obj` loader |
| `src/scene/` | what to draw: objects, materials, sun, sky and fog |
| `src/camera.rs` | where the view comes from |
| `src/render/` | the frame steps above, one file per step |
| `src/png.rs` | saving pictures |
| `src/demo.rs` | the demo world |
| `src/main.rs`, `src/cli.rs`, `src/window.rs` | the app: window, `shot` and `bench` |

Tests: `cargo test --release`

## License

MIT, see [LICENSE](LICENSE).
