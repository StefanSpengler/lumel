# Lumel

Lumel is a 3D game engine written from scratch in Rust, with no dependencies.
Games are made from plain text files, and every tool can answer without a
screen, so a script or an AI coding agent can check its own work.

![The demo world: a tilted orange cube, a red sphere, a gold ring and a mirror ball on a checkered floor, with soft sun shadows and a hazy sky](docs/screenshot.png)

## How it is built

Nothing is used beyond Rust's standard library. The window draws on the graphics card through
hand-written Direct3D 11 bindings (Direct3D is Windows' own graphics
interface), and the window itself is plain Win32 code.

A second renderer draws the same frame on the processor alone. It is the
exact reference: a test draws every view on both and fails if more than 0.5%
of the pixels differ by more than 3 brightness levels out of 255.

The world moves in fixed steps, 60 a second, with no randomness and no clock
reads in the drawing code. The same input gives the same pixels every time,
so a recorded run replays exactly.

Measured with `bench` at 1280x720 on an RTX 3060 Ti and an Intel i5-12600KF
(median of three runs): the demo world above takes 0.16 ms a frame on the
graphics card, about 6,000 frames per second. A world of 10,000 objects and
2 million triangles takes 0.62 ms, with under 1 ms of processor time per
frame. The processor renderer draws the demo in 9.9 ms using 16 threads.

## Making a game

A game is a folder of text files. A `.scene` file lists the objects, one
block each. A `.script` file holds the rules that need more than one line.
A `.ui` file draws menus and the HUD. The window reloads any of them when you
save it.

This is a complete game: a coin to walk to, and a script that counts it.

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

The [`scenes`](scenes) folder has larger examples. `playground.scene` is a
small puzzle: push a crate onto a plate to open a gate, then take the gems
behind it while a HUD counts the points.

## Quick start

You need Windows 10 or newer and [Rust](https://rustup.rs) 1.80 or newer.

```
git clone https://github.com/StefanSpengler/lumel
cd lumel
cargo run --release                                     # open the window on the demo world
cargo run --release -- --scene scenes/playground.scene  # play the example game
cargo run --release -- shot out.png                     # render one picture, no window
cargo run --release -- check scenes/playground.scene    # list every problem in a file
```

In the window, W A S D move, dragging the mouse looks around, G switches
between walking and flying, and Esc quits.

## Checking work without a screen

Every command except the window prints one line of JSON and exits with 0 when
it worked, 1 when something failed and 2 for a wrong argument. A person can
read it, and so can a script or an agent.

| Command | Answers |
|---|---|
| `shot` | a picture, from any camera, or aimed at one object with `--frame` |
| `inspect` | how much of each object is on screen, hidden or in sunlight |
| `doctor` | things that will silently draw wrong, each with a fix |
| `check` | every problem in a scene, script or UI file, with its line |
| `play` | runs an input script and checks its `expect` lines |
| `diff` | how two pictures differ, with the changed pixels marked in red |
| `bench` | how long each step of a frame takes |

An input script holds keys down for a number of steps and then checks the
world. For the coin game above:

```
# run.txt
scene coins.scene
hold W 90                    # hold W for 90 steps (1.5 seconds)
expect score 1
expect gone coin
expect log "coins: 1"
expect no-errors
```

`cargo run --release -- play run.txt` runs it. If any `expect` is false, it
exits with 1 and says which one. Most examples in `scenes` come with a `-run.txt` like it.

`cargo test --release` runs every test, including picture tests that compare
eight fixed views against reference images in `tests/pictures`.

## Reference

- `cargo run --release -- help` lists every command, option and window key.
- `help scene`, `help script`, `help ui` and `help play` list every line each
  file can hold. They are generated from the parsers, so they are always
  current.
- [docs/guide.md](docs/guide.md) is a tour of what a game can use, the
  checking tools in more depth, and how a frame is drawn.
- Each part of the engine keeps its notes at the top of its source file.
  [src/lib.rs](src/lib.rs) has the map.

## License

MIT, see [LICENSE](LICENSE).
