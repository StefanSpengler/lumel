//! The leak checks' cycles on the processor side: scenes loaded and dropped,
//! worlds that keep running (spawn and destroy, timers, scripts and their
//! reload, tracks, scene switches), UI, sound, files, help, frames; and the
//! pinned allocation counts of a world standing still.

use super::{calls, Check};
use lumel::camera::Camera;
use lumel::control::{Input, Player};
use lumel::demo::World;
use lumel::game::{advance, switch, Game};
use lumel::render::{Pane, RenderSettings, Renderer};
use lumel::sound::GameSound;
use lumel::text::Glyphs;
use lumel::ui::{self, Ui, UiState, Values};
use std::path::{Path, PathBuf};

/// Scenes loaded and dropped each round: big textures, models, physics,
/// particles, clips, scripts, UI, sound, lights, tracks.
const SCENES: [&str; 11] = [
    "scenes/showcase.scene",
    "scenes/cutout.scene",
    "scenes/playground.scene",
    "scenes/physics.scene",
    "scenes/particles.scene",
    "scenes/anim.scene",
    "scenes/models.scene",
    "scenes/hub.scene",
    "scenes/sound.scene",
    "scenes/lights.scene",
    "scenes/queries.scene",
];

/// The world of the scene file at `path`, as `play` starts it.
pub fn game(path: &str) -> Game {
    let (scene_file, problems, textures) = lumel::scene_file::read_with_images(path).unwrap();
    assert!(lumel::scene_file::errors(path, &problems).is_none(), "{path}: {problems:?}");
    let dir = Path::new(path).parent().unwrap();
    Game::from_scene_file_with(&scene_file, dir, &textures).unwrap()
}

/// A world that keeps running across rounds.
pub struct Running {
    pub game: Game,
    pub player: Player,
    settings: RenderSettings,
}

impl Running {
    pub fn new(game: Game) -> Running {
        let mut player = Player::new(game.start_camera(), 0.0, false);
        player.set_mode(game.mode());
        Running { game, player, settings: RenderSettings::default() }
    }

    pub fn steps(&mut self, n: usize) {
        for _ in 0..n {
            advance(&mut self.player, &mut self.game, &Input::default(), &mut self.settings);
        }
    }
}

/// One round of reshaping the area lights of `scenes/area.scene` (step `k`): every shape,
/// sizes from none to wide, two-sided on and off, turned.
pub fn reshape_area_lights(run: &mut Running, k: usize) {
    use lumel::control::command::{Ease, ObjectValue, Value};
    let shapes = ["rect", "disk", "tube", "sphere"];
    let sizes = [[3.2, 1.4], [0.0, 0.0], [0.5, 0.5], [6.0, 3.0]];
    for (light, shift) in [("panel", 0), ("tube", 1), ("bulb", 2)] {
        let id = run.game.find(light).expect("an area light");
        let shape = Value::Name(shapes[(k + shift) % 4].into());
        let rows = [
            (ObjectValue::LightShape, shape),
            (ObjectValue::LightSize, Value::numbers(&sizes[(k + shift) % 4])),
            (ObjectValue::LightTwoSided, Value::Switch(k % 2 == 0)),
            (ObjectValue::LightRoll, Value::numbers(&[(k % 12) as f32 * 30.0])),
        ];
        for (prop, value) in rows {
            run.game.set_property(id, prop, value, 0.0, Ease::Linear).unwrap();
        }
    }
    run.steps(1);
}

/// A folder of files for the cycles that need their own scenes.
fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel-leaks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A scene that makes and removes things every step: a timer spawning
/// sparks that destroy themselves, and a script spawning, destroying,
/// printing and keeping a value.
const CHURN: &str = "lumel scene 1
start 0 1.6 9 0 0
timer churn 0.05 repeat
on timer churn spawn spark at 0 1 0
script churn.script

object floor
  shape box
  at 0 -0.5 0
  size 20 1 20

object spark
  shape ball 8 8
  at 0 1 0
  size 0.2
  template
  on spawned destroy self
";

/// Prints every step: the world keeps its last 1000 printed lines (bounded
/// by design), so they are full well before the middle round.
const CHURN_SCRIPT: &str = "local made = 0
function on_step()
  local c = spawn(\"spark\", vec(0, 1, 0))
  made = made + 1
  set_value(\"made\", made)
  print(\"made one\")
  destroy(c)
end
";

/// Two scenes switched back and forth; each arrival prints 100 lines (the
/// kept 1000 fill in five rounds, inside warm-up) and saves a game.
const ROOM: &str = "lumel scene 1
start 0 1.6 4 0 0
script room.script
value visits 0 keep

object floor
  shape box
  at 0 -0.5 0
  size 10 1 10
";

const ROOM_SCRIPT: &str = "set_value(\"visits\", value(\"visits\") + 1)
for i = 1, 100 do
  print(\"arrived, line \" .. i)
end
save(\"slot1\")
";

/// A script whose every step makes a list that holds itself and two maps
/// that hold each other, then lets them go.
const CYCLES_SCRIPT: &str = "function on_step()
  local a = []
  push(a, a)
  local m = {}
  local n = {other = m}
  m.other = n
end
";

pub fn checks() -> Vec<Check> {
    let dir = folder();
    std::fs::write(dir.join("churn.scene"), CHURN).unwrap();
    std::fs::write(dir.join("churn.script"), CHURN_SCRIPT).unwrap();
    std::fs::write(dir.join("cycles.scene"), CHURN.replace("churn.script", "cycles.script")).unwrap();
    std::fs::write(dir.join("cycles.script"), CYCLES_SCRIPT).unwrap();
    for room in ["a", "b"] {
        std::fs::write(dir.join(format!("{room}.scene")), ROOM.replace("room.script", &format!("{room}.script")))
            .unwrap();
        std::fs::write(dir.join(format!("{room}.script")), ROOM_SCRIPT).unwrap();
    }
    let churn = dir.join("churn.scene").to_string_lossy().into_owned();
    let cycles = dir.join("cycles.scene").to_string_lossy().into_owned();
    let script = dir.join("churn.script");
    let rooms = [dir.join("a.scene"), dir.join("b.scene")];
    let mut spawning = Running::new(game(&churn));
    let mut reloading = Running::new(game(&churn));
    // Its printed lines fill the kept 1000 first (each round adds 30).
    reloading.steps(1000);
    let mut round = 0usize;
    let mut tracks = Running::new(game("scenes/lights.scene"));
    let mut switching = Running::new(game(&rooms[0].to_string_lossy()));
    let mut self_held = Running::new(game(&cycles));
    vec![
        Check::new("scene files loaded and dropped", || {
            for path in SCENES {
                drop(game(path));
            }
        })
        .rounds(2, 8),
        Check::new("stress world built, stepped, dropped", || {
            let world = World::Stress { objects: 2000 };
            let mut run = Running::new(Game::from_scene(world.build(None), world.default_camera()));
            run.steps(10);
        })
        .rounds(2, 10),
        Check::new("spawn and destroy, timers, script (running)", move || spawning.steps(120)),
        Check::new("script hot reload (running)", move || {
            round += 1;
            let source = format!("{CHURN_SCRIPT}-- round {}\n", round % 2);
            reloading.game.reload_script(&script, &source).unwrap();
            reloading.steps(30);
        }),
        // The script's cycle collector runs once as many lists and maps were
        // made as are noted (at least 4096): until then up to ~4096 cycles'
        // lists wait, about 0.6 MB, so the heap saws up and down by that much
        // (measured +108 KB at round 50, +79 KB at round 400); unfreed cycles
        // (before 8bb9ff6) grew 1.18 MB in 25 rounds.
        Check::new("script values that hold themselves", move || self_held.steps(60)).bounded(1 << 20),
        Check::new("tracks playing (running)", move || tracks.steps(300)),
        Check::new("scene switch back and forth, saving (running)", move || {
            for to in &rooms {
                switching.game.request(switch::Request::Path(to.clone()));
                assert!(matches!(switching.game.switch(), Some(Ok(_))), "switch to {to:?}");
                switching.steps(5);
            }
        }),
        ui_screens(),
        Check::new("ui files read and dropped", || {
            for files in ui_files() {
                let ui = Ui::read(&files).unwrap();
                let mut glyphs = Glyphs::default();
                draw_ui(&ui, &UiState::start(&ui), (640, 360), &mut glyphs);
            }
        })
        .rounds(3, 20),
        ui_resizes(),
        glyphs_resizes(),
        sound(),
        sound_commands(),
        Check::new("pictures, models and meshes read", || {
            for png in ["scenes/tiles.png", "scenes/bricks-normal.png", "scenes/showcase/granite-color.png"] {
                lumel::png::load(png).unwrap();
            }
            lumel::mesh::Mesh::load_obj("scenes/showcase/urn.obj").unwrap();
            for model in ["scenes/models/gizmo.glb", "scenes/models/figure.gltf", "scenes/models/crate.gltf"] {
                lumel::gltf::load(Path::new(model)).unwrap();
            }
        }),
        Check::new("help text", || {
            let _ = (lumel::scene_file::help::text(), lumel::ui::help::text());
            let _ = (lumel::script::help::text(), lumel::control::help::text());
        }),
        frames("processor frames of a still world (running)", "scenes/shapes.scene"),
        // The sun moves through the day: the shadow passes' buffers grow to
        // the most triangles any sun angle casts, and keep that room. Bounded
        // by the scene; measured +0.5 MB over 60 frames at 320x180.
        frames("processor frames of the showcase's day (running)", "scenes/showcase.scene").bounded(4 << 20),
        screen_shadows(),
        bounce(),
    ]
}

/// One processor renderer drawing with ambient occlusion and contact shadows on, then off,
/// two panes of different sizes: their pictures stay, sized for the biggest pane.
fn screen_shadows() -> Check {
    use lumel::render::{Pane, Renderer};
    let mut scene = lumel::demo::World::Demo.build(None);
    let camera = lumel::demo::World::Demo.default_camera();
    let corner = lumel::camera::Viewport { x: 0.5, y: 0.5, width: 0.5, height: 0.5 };
    let panes = [Pane::full(camera), Pane { camera, viewport: corner, hide: 0 }];
    let mut cpu = Renderer::new(160, 90);
    Check::new("processor ambient occlusion and contact on and off", move || {
        for on in [true, false] {
            (scene.env.ao.on, scene.env.contact.on) = (on, on);
            cpu.render_panes(&scene, &panes, 1.0);
        }
    })
}

/// Bounce light on the processor, each round: on, the volume laid out
/// again (a coarser grid, then back), a renderer of another size made and
/// dropped, then off (its volume and the scene's trees let go).
fn bounce() -> Check {
    let run = Running::new(game("scenes/showcase.scene"));
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut renderer = Renderer::with_settings(160, 90, settings);
    let mut scene = run.game.scene().clone();
    let camera: Camera = run.game.view(&run.player);
    Check::new("bounce light on, laid out again, off (processor)", move || {
        for (on, spacing) in [(true, 2.0), (true, 2.0), (true, 3.0), (false, 3.0)] {
            scene.env.bounce.on = on;
            scene.env.bounce.spacing = spacing;
            renderer.render(&scene, &camera, 24.0);
        }
        scene.env.bounce.on = true;
        let mut other = Renderer::with_settings(96, 54, settings);
        other.render(&scene, &camera, 24.0);
    })
    .rounds(2, 10)
}

/// The UI files the UI cycles use: two games' (screen names are unique within one).
fn ui_files() -> [Vec<String>; 2] {
    [vec!["scenes/menu.ui".into(), "scenes/hud.ui".into()], vec!["scenes/ui-blocks.ui".into()]]
}

/// Lays out and draws `ui` at `size` on the processor.
fn draw_ui(ui: &Ui, state: &UiState, size: (usize, usize), glyphs: &mut Glyphs) {
    let values = Values { score: 3, steps: 600, fps: 60, ..Values::default() };
    let laid = ui::layout(ui, state, size, &values);
    let frame = ui::frame(ui, state, &laid);
    let mut pixels = vec![0u32; size.0 * size.1];
    ui::draw_frame(&frame, &mut pixels, size.0, size.1, glyphs);
}

/// Every screen shown in turn and drawn, then all closed, in one UI that stays.
fn ui_screens() -> Check {
    let uis = ui_files().map(|files| Ui::read(&files).unwrap());
    let mut glyphs = Glyphs::default();
    Check::new("ui screens opened and closed (running)", move || {
        for ui in &uis {
            let mut state = UiState::start(ui);
            for s in 0..ui.screens.len() {
                state.show(ui, s);
                draw_ui(ui, &state, (640, 360), &mut glyphs);
            }
        }
    })
    .rounds(3, 20)
}

/// The size of the picture in round `n`: a new one every round, as when the
/// player drags the window's edge.
fn size_of_round(n: usize) -> (usize, usize) {
    (480 + 7 * (n % 400), 270 + 5 * (n % 400))
}

/// One UI drawn at a new size every round (icons are drawn at their size in
/// pixels, text at its size). Glyphs are made fresh each round: their own
/// growth is the next check's.
fn ui_resizes() -> Check {
    let ui = Ui::read(&["scenes/ui-blocks.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    for s in 0..ui.screens.len() {
        state.show(&ui, s);
    }
    let mut n = 0;
    // Text laid out at each size is kept up to `Blocks::MOST` blocks, then
    // dropped all at once: up to about 2 MB on purpose.
    Check::new("ui at a new window size each round", move || {
        n += 1;
        draw_ui(&ui, &state, size_of_round(n), &mut Glyphs::default());
    })
    .rounds(3, 40)
    .bounded(2 << 20)
}

/// The glyphs a window keeps, drawn at a new window size each round.
fn glyphs_resizes() -> Check {
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    for s in 0..ui.screens.len() {
        state.show(&ui, s);
    }
    let (mut glyphs, mut n) = (Glyphs::default(), 0);
    // A new size every round that doesn't trend bigger (bigger text may
    // rightly take a taller atlas). Atlases and layouts not drawn for
    // `text::KEEP_FRAMES` frames go, so the kept ones reach a steady count by
    // round 16; one hash table grows once more by round 30.
    Check::new("glyphs kept across window sizes", move || {
        n += 1;
        draw_ui(&ui, &state, (640 + n * 37 % 97, 360 + n * 53 % 89), &mut glyphs);
    })
    .rounds(30, 40)
}

/// A game's sound without a device, as play and listen run it: made,
/// loaded, stepped and dropped; and one that keeps running and restarts.
fn sound() -> Check {
    let (scene_file, _) = lumel::scene_file::parse(&std::fs::read_to_string("scenes/sound.scene").unwrap());
    let ui = Ui::read(&["scenes/sound.ui".to_string()]).unwrap();
    let mut run = Running::new(game("scenes/sound.scene"));
    let mut kept = GameSound::new();
    kept.follow(false);
    Check::new("sound loaded, played, stopped (no device)", move || {
        let mut fresh = GameSound::new();
        fresh.follow(false);
        for sound in [&mut fresh, &mut kept] {
            sound.load(Some((&scene_file, Path::new("scenes"))), &ui);
            for _ in 0..60 {
                run.steps(1);
                sound.react(&ui::Stepped::default(), &run.game);
                sound.end_step(&run.game, &run.game.view(&run.player));
            }
        }
    })
}

/// A running game's emitters and sound commands: each step spawns 10 copies
/// with an `emitter` line (destroying the last step's) and runs 10
/// `play-sound` commands, their asks carried out as the session does.
fn sound_commands() -> Check {
    use lumel::control::command::Command;
    let text = "lumel scene 1\nbus machines effects\nsound chime sounds/chime.wav\nsound hum sounds/hum.wav loop\n\n\
                object drone\n  shape ball\n  template\n  emitter hum volume 0.5 range 1 12 bus machines\n";
    let (scene_file, problems) = lumel::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut run = Running::new(Game::from_scene_file(&scene_file, Path::new("scenes")).unwrap());
    let mut sound = GameSound::new();
    sound.follow(false);
    sound.load(Some((&scene_file, Path::new("scenes"))), &Ui::default());
    let play = Command::parse_line("play-sound chime at 0 1 -2 pitch 1.5").unwrap();
    let mut alive: Vec<String> = Vec::new();
    let mut made = 0;
    Check::new("sound emitters spawned and play-sound (no device)", move || {
        for _ in 0..30 {
            for name in alive.drain(..) {
                run.game.run(&Command::Destroy(name)).unwrap();
            }
            for _ in 0..10 {
                run.game.run(&Command::parse_line("spawn drone at 0 2 -4").unwrap()).unwrap();
                made += 1;
                alive.push(format!("drone #{made}"));
                run.game.run(&play).unwrap();
            }
            for ask in run.game.take_asks() {
                if let lumel::game::outside::Ask::Sound { handle, cue, start } = ask {
                    sound.play_handle(handle, &cue, start).unwrap();
                }
            }
            run.steps(1);
            sound.react(&ui::Stepped::default(), &run.game);
            sound.end_step(&run.game, &run.game.view(&run.player));
        }
    })
}

/// Frames of `path` on the processor, the world stepping between them.
fn frames(name: &'static str, path: &str) -> Check {
    let mut run = Running::new(game(path));
    let mut renderer = Renderer::with_settings(320, 180, RenderSettings::default());
    let mut time = 0.0;
    Check::new(name, move || {
        run.steps(2);
        time += 2.0 / 60.0;
        let camera: Camera = run.game.view(&run.player);
        renderer.render_panes(run.game.scene(), &[Pane::full(camera)], time);
    })
    // The renderer's caches fill over the first twenty-odd frames.
    .rounds(30, 30)
}

/// Allocation calls a step of a world standing still makes, at most: the
/// steady step must not allocate (each number pinned to what it is today;
/// lower it when a change makes it lower, never raise it without a reason).
const STEADY: [(&str, &str, u64); 2] = [
    ("steady step: shapes.scene", "scenes/shapes.scene", 0),
    // Not still: its day track moves the sun and lamps.script runs every step.
    ("steady step: showcase.scene", "scenes/showcase.scene", 17),
];

/// The pinned checks: (name, Ok(what was seen) or Err(why it failed)).
pub fn pinned() -> Vec<(&'static str, Result<String, String>)> {
    let out = STEADY
        .iter()
        .map(|&(name, path, most)| {
            let mut run = Running::new(game(path));
            run.steps(120);
            let (steps, before) = (600, calls());
            run.steps(steps);
            let per_step = (calls() - before) as f64 / steps as f64;
            let line = format!("{per_step:.2} allocations a step (pinned at most {most})");
            (name, if per_step <= most as f64 { Ok(line) } else { Err(line) })
        })
        .collect();
    let _ = std::fs::remove_dir_all(folder());
    out
}
