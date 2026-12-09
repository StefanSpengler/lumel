//! Picture tests: renders fixed views of the demo world and compares each
//! with its reference in tests/pictures/. A failure saves the new picture and
//! one with the differences in red, and says where. When a change is meant
//! to alter the pictures, look at the new ones, then accept them with
//! `UPDATE_PICTURES=1 cargo test --release --test pictures`.

use lumel::camera::Camera;
use lumel::compare;
use lumel::demo;
use lumel::math::Vec3;
use lumel::png;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;
use std::path::{Path, PathBuf};

const WIDTH: usize = 320;
const HEIGHT: usize = 180;
/// Channel differences up to this count as equal (rounding on other machines).
const TOLERANCE: u8 = 3;
/// Share of pixels that may differ by more: an edge that lands one pixel over.
const MAX_DIFFERENT: f64 = 0.001;

struct Picture {
    name: &'static str,
    /// Camera position and the point it looks at; `None` is the demo's camera.
    camera: Option<(Vec3, Vec3)>,
    time: f32,
    view: View,
    boxes: bool,
}

const fn picture(name: &'static str, view: View) -> Picture {
    Picture { name, camera: None, time: 1.0, view, boxes: false }
}

const PICTURES: [Picture; 11] = [
    picture("front", View::Lit),
    Picture {
        camera: Some((Vec3::new(2.5, 1.2, 4.5), Vec3::new(0.0, 1.2, -1.8))),
        time: 2.0,
        ..picture("close", View::Lit)
    },
    Picture { camera: Some((Vec3::new(-5.0, 4.5, -7.0), demo::LOOK_AT)), time: 3.0, ..picture("back", View::Lit) },
    picture("depth", View::Depth),
    picture("normals", View::Normals),
    picture("shadow", View::Shadow),
    picture("objects", View::Objects),
    picture("cascades", View::Cascades),
    Picture { boxes: true, ..picture("boxes", View::Lit) },
    picture("ao", View::Ao),
    picture("contact", View::Contact),
];

fn render(scene: &Scene, p: &Picture) -> Vec<u32> {
    let settings = RenderSettings { threads: 2, view: p.view, boxes: p.boxes, ..RenderSettings::default() };
    let mut renderer = Renderer::with_settings(WIDTH, HEIGHT, settings);
    let camera = match p.camera {
        None => demo::default_camera(),
        Some((position, look)) => Camera::new(position).looking_at(look),
    };
    renderer.render(scene, &camera, p.time);
    renderer.pixels().to_vec()
}

/// Whether `new` is close enough to `old`; if not, why.
fn check(old: &[u32], new: &[u32]) -> Result<(), String> {
    let d = compare::compare(old, new, WIDTH, TOLERANCE);
    if d.different as f64 <= MAX_DIFFERENT * new.len() as f64 {
        return Ok(());
    }
    let area =
        d.area.map_or(String::new(), |[left, top, right, bottom]| format!(" in x {left}-{right}, y {top}-{bottom}"));
    Err(format!("{} pixels differ by up to {} levels{area}", d.different, d.max))
}

fn save(path: &Path, pixels: &[u32]) {
    png::save(path.to_str().unwrap(), WIDTH, HEIGHT, pixels).unwrap();
}

#[test]
fn pictures_match_their_references() {
    let scene = demo::build_scene(None);
    let update = std::env::var("UPDATE_PICTURES").is_ok_and(|v| v == "1");
    let references = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("pictures");
    let new_pictures = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pictures");
    let mut failures = Vec::new();
    for p in &PICTURES {
        let pixels = render(&scene, p);
        let reference = references.join(format!("{}.png", p.name));
        if update {
            std::fs::create_dir_all(&references).unwrap();
            save(&reference, &pixels);
            continue;
        }
        let old = match png::load(reference.to_str().unwrap()) {
            Ok(old) if (old.width, old.height) == (WIDTH, HEIGHT) => old,
            Ok(old) => {
                failures
                    .push(format!("{}: the reference is {}x{}, not {WIDTH}x{HEIGHT}", p.name, old.width, old.height));
                continue;
            }
            Err(e) => {
                failures.push(format!("{}: {e}", p.name));
                continue;
            }
        };
        if let Err(why) = check(&old.pixels, &pixels) {
            std::fs::create_dir_all(&new_pictures).unwrap();
            let (new, red) =
                (new_pictures.join(format!("{}.png", p.name)), new_pictures.join(format!("{}-diff.png", p.name)));
            save(&new, &pixels);
            save(&red, &compare::highlight(&old.pixels, &pixels, TOLERANCE));
            failures.push(format!(
                "{}: {why}.\n  new picture: {}\n  differences in red: {}",
                p.name,
                new.display(),
                red.display()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "\n{}\n\nIf the change is meant, look at the new pictures, then accept them with:\n  \
         UPDATE_PICTURES=1 cargo test --release --test pictures\n",
        failures.join("\n")
    );
}

#[test]
fn a_five_centimetre_move_is_caught_and_rendering_again_is_not() {
    let mut scene = demo::build_scene(None);
    let front = &PICTURES[0];
    let before = render(&scene, front);
    assert_eq!(check(&before, &render(&scene, front)), Ok(()));
    let sphere = scene.find("red sphere").unwrap();
    scene.objects[sphere].position.x += 0.05;
    assert!(check(&before, &render(&scene, front)).is_err(), "the tolerance is too loose to see a 5 cm move");
}
