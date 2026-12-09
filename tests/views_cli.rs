//! Shot, inspect, check and format with the lens, screen and layer lines:
//! a main camera and a map in the corner that hides the roof.

use std::process::Command;

fn lumel(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lumel")).args(args).output().expect("binary runs")
}

const SCENE: &str = "\
lumel scene 1
start 0 1.6 8 0 -10
camera main
  mode fixed
  at 6 5 9
  look 0 1 0
  priority 1
camera map
  mode top-down
  distance 30
  pitch -85 -85 -85
  projection orthographic
  ortho-size 20
  viewport 0.75 0 0.25 0.5
  show on
  order 1
  hide roof
object floor
  shape box
  at 0 -0.5 0
  size 30 1 30
object table
  shape box
  at 0 0.5 0
  color 0.2 0.4 0.9
object roof
  shape box
  at 0 3 0
  size 6 0.3 6
  color 0.7 0.2 0.1
  layer roof
";

/// The scene in a fresh folder, and that folder (removed afterwards).
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str, text: &str) -> (Dir, String) {
        let dir = std::env::temp_dir().join(format!("lumel_views_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("views.scene");
        std::fs::write(&path, text).unwrap();
        (Dir(dir), path.to_str().unwrap().to_string())
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stdout(out: &std::process::Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn check_and_format_take_the_new_lines() {
    let (dir, scene) = Dir::new("check", SCENE);
    assert!(stdout(&lumel(&["check", &scene])).contains(r#""errors":0,"warnings":0"#));
    stdout(&lumel(&["format", &scene]));
    let out = stdout(&lumel(&["format", &scene]));
    assert!(out.contains(r#""changed":false"#), "formatted once, the same again: {out}");
    let text = std::fs::read_to_string(&scene).unwrap();
    assert!(text.contains("  viewport 0.75 0 0.25 0.5\n  show on\n  order 1\n  hide roof\n"), "{text}");
    let broken = dir.path("broken.scene");
    std::fs::write(&broken, SCENE.replace("viewport 0.75 0 0.25 0.5", "viewport 0.75 0 0.5 0.5")).unwrap();
    let out = lumel(&["check", &broken]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(r#"{"line":14,"kind":"out_of_range","error":true"#), "{text}");
}

#[test]
fn inspect_reports_each_view_its_layers_and_what_it_hides() {
    let (_dir, scene) = Dir::new("inspect", SCENE);
    let out = stdout(&lumel(&["inspect", "--scene", &scene, "--size", "320x180", "--pixel", "160,120"]));
    let live = out.split(r#""live_camera":"#).nth(1).unwrap();
    assert!(
        live.contains(r#""body_hidden":false,"projection":"perspective","ortho_size":10.00,"near":0.10,"far":500.00,"viewport":[0.00,0.00,1.00,1.00],"show":false,"order":0.00,"hide":[]}"#),
        "{live}"
    );
    assert!(out.contains(r#""views":[{"name":"main","pixels":[0,0,320,180],"projection":"perspective""#), "{out}");
    assert!(out.contains(r#"{"name":"map","pixels":[240,0,80,90],"projection":"orthographic","ortho_size":20.00"#));
    assert!(out.contains(r#""show":true,"order":1.00,"hide":["roof"]}]"#), "{out}");
    assert!(out.contains(r#""name":"roof","#) && out.contains(r#""layers":["roof"]}"#), "{out}");
    assert!(out.contains(r#""name":"table","#) && out.contains(r#""layers":["default"]}"#), "{out}");

    // Through the map: its own corner, the roof hidden, window pixels outside it show nothing.
    // The map follows the player (in its middle); the table is 8 m ahead, near its top.
    let args = ["inspect", "--scene", &scene, "--size", "320x180", "--camera", "map", "--pixel", "280,9"];
    let out = stdout(&lumel(&args));
    let roof = out.split(r#""name":"roof","#).nth(1).unwrap();
    assert!(roof.starts_with(r#""visible_pixels":0,"#), "{roof}");
    let table = out.split(r#""name":"table","#).nth(1).unwrap();
    assert!(!table.starts_with(r#""visible_pixels":0,"#), "the table shows from above: {table}");
    assert!(out.contains(r#""pixel":{"x":280,"y":9,"object":1,"name":"table""#), "{out}");
    let args = ["inspect", "--scene", &scene, "--size", "320x180", "--camera", "map", "--pixel", "10,10"];
    assert!(stdout(&lumel(&args)).contains(r#""pixel":{"x":10,"y":10,"object":null}"#));

    // A scene without these lines prints exactly what it always did.
    let plain = SCENE.split("camera map").next().unwrap().to_string() + "object floor\n  shape box\n";
    let (_plain_dir, plain) = Dir::new("plain", &plain);
    let out = stdout(&lumel(&["inspect", "--scene", &plain, "--size", "320x180"]));
    assert!(!out.contains("projection") && !out.contains(r#""views""#) && !out.contains("layers"), "{out}");
}

#[test]
fn shot_draws_the_map_in_its_corner_on_both_renderers() {
    let (dir, scene) = Dir::new("shot", SCENE);
    let without = dir.path("without.scene");
    std::fs::write(&without, SCENE.replace("  show on\n", "")).unwrap();
    for gpu in [false, true] {
        let shot = |scene: &str, name: &str| {
            let path = dir.path(name);
            let mut args = vec!["shot", &path, "--scene", scene, "--size", "320x180"];
            if gpu {
                args.push("--gpu");
            }
            stdout(&lumel(&args));
            lumel::png::load(&path).unwrap()
        };
        let (with, plain) = (shot(&scene, "with.png"), shot(&without, "plain.png"));
        let at = |img: &lumel::png::Image, x: usize, y: usize| img.pixels[y * 320 + x];
        let corner = (240..320).flat_map(|x| (0..90).map(move |y| (x, y)));
        let changed = corner.clone().filter(|&(x, y)| at(&with, x, y) != at(&plain, x, y)).count();
        assert!(changed > 80 * 90 / 2, "gpu {gpu}: the map covers its corner ({changed} pixels changed)");
        let outside = (0..240).flat_map(|x| (0..180).map(move |y| (x, y)));
        assert!(outside.into_iter().all(|(x, y)| at(&with, x, y) == at(&plain, x, y)), "gpu {gpu}: and only that");
    }
}
