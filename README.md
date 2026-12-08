# Lumel

A 3D game engine written from scratch in Rust, down to the renderer, the
window and the language its games are scripted in.

![Three scenes rendered by Lumel: spot light through a doorway, the demo world, and the shapes scene](docs/hero.png)

### Nothing borrowed

No crates. Direct3D 11 is reached through bindings written by hand, the
window is plain Win32, and the font reader, PNG codec, audio mixer, physics
and script language all live in this repository.

### Two renderers, one picture

Every frame can be drawn twice: on the graphics card for speed, and on the
processor as an exact reference. The tests draw each view both ways and fail
when more than 0.5% of pixels drift by more than 3 levels.

### Same input, same pixels

The world moves in fixed steps, sixty a second, with no clock and no
randomness in the drawing code. A recorded run plays back identically, frame
for frame.

### A game is a folder of text

Scenes describe the world, scripts carry the rules, and the running game
picks up a file the moment it is saved. A warm lamp is six lines:

```
object lamp
  shape ball
  at 0 2.4 -3
  light point
  light-color 1 0.8 0.6
  range 8
```

### Built to be checked

Every tool answers without a window, in one line of JSON. It can render a
picture from any angle, say what the camera sees, list every mistake in a
file by line, or play the game from a script and fail on the first `expect`
that doesn't hold. That is how changes here are proven, by people and by
coding agents alike.

### Numbers

On an RTX 3060 Ti at 1280×720, the demo world takes 0.16 ms a frame. Ten
thousand objects and two million triangles take 0.62 ms, and a scene lit by
256 point lights takes 0.64 ms. The processor reference draws the demo in
9.9 ms on 16 threads.

### Run it

Windows 10 or newer and [Rust](https://rustup.rs) 1.80 or newer.

```
git clone https://github.com/StefanSpengler/lumel
cd lumel
cargo run --release
```

The [guide](docs/guide.md) walks through a first game and every tool.
`lumel help scene`, `help script`, `help ui` and `help play` list every line
a file can hold.

### License

MIT, see [LICENSE](LICENSE).
