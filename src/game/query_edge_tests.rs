//! The world's questions at awkward cases, in the running world: a model
//! with faces of no area, and where a moving box touches a ball.

use super::queries::{Ask, Filter, Found};
use super::*;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A world from scene lines, with `files` (name, text) beside it.
fn world_with(lines: &str, files: &[(&str, &str)]) -> Game {
    // Each world its own folder: tests run at the same time.
    static WORLDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = WORLDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lumel_{}_query_edge_{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    game
}

fn found(game: &mut Game, ask: Ask) -> Vec<Found> {
    game.ask(&ask, &Filter::default()).unwrap().found
}

fn finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

#[test]
fn a_model_with_faces_of_no_area_answers_every_question_with_real_numbers() {
    // A real triangle, a face with a corner twice (a line sticking out below
    // it, from (0, -0.5) to (1/3, -1/6) once fitted to 1 m) and one with all
    // three corners the same.
    let obj = "v 0 0 0\nv 2 0 0\nv 0 2 0\nv 1 -1 0\nf 1 2 3\nf 4 4 2\nf 3 3 3\n";
    // Not solid, so it answers as its triangles (a solid one answers as its box).
    let mut game = world_with("object flake\n  shape model flake.obj\n  solid off\n", &[("flake.obj", obj)]);
    // 0.2 m below the line's middle, in the flake's plane: 0.14 m from the line, 0.27 from the triangle.
    let p = v(1.0 / 6.0 + 0.1, -1.0 / 3.0 - 0.1, 0.0);
    let z = v(0.0, 0.0, -1.0);
    let asks = [
        // A ray can't meet a line; this one meets the real triangle.
        Ask::Ray { from: v(0.0, 0.0, 5.0), dir: z, max: 10.0 },
        Ask::Ball { from: p + v(0.0, 0.0, 5.0), radius: 0.15, dir: z, max: 10.0 },
        Ask::Box { from: p + v(0.0, 0.0, 5.0), half: Vec3::splat(0.15), dir: z, max: 10.0 },
        Ask::OverlapBall { center: p, radius: 0.2 },
        Ask::OverlapBox { center: p, half: Vec3::splat(0.15) },
        Ask::Nearest { point: p, max: 10.0 },
    ];
    for ask in asks {
        let hits = found(&mut game, ask);
        assert_eq!(hits.len(), 1, "{ask:?} finds the flake: {hits:?}");
        let h = hits[0];
        assert!(finite(h.point) && finite(h.normal) && h.distance.is_finite(), "{ask:?}: {h:?}");
    }
    let near = found(&mut game, Ask::Nearest { point: p, max: 10.0 })[0];
    assert!((near.distance - 0.1 * 2f32.sqrt()).abs() < 1e-5, "{near:?}");
}

/// Whether `p` is in the box `center` ± `half` (to 1 mm).
fn in_box(p: Vec3, center: Vec3, half: Vec3) -> bool {
    let d = p - center;
    d.x.abs() <= half.x + 1e-3 && d.y.abs() <= half.y + 1e-3 && d.z.abs() <= half.z + 1e-3
}

#[test]
fn a_moving_box_reports_where_it_touches() {
    // A ball of radius 1 at the origin; a box 10 m wide coming along x, its middle 4 m higher.
    let mut game = world_with("object ball\n  shape ball\n", &[]);
    let (from, half, x) = (v(-20.0, 4.0, 0.0), Vec3::splat(5.0), v(1.0, 0.0, 0.0));
    let hit = found(&mut game, Ask::Box { from, half, dir: x, max: 100.0 })[0];
    assert_eq!((hit.distance, hit.normal), (14.0, -x));
    assert!((hit.point - v(-1.0, 0.0, 0.0)).length() < 1e-5, "{hit:?}");
    // A turned box and a triangle (not solid: its triangles): the point is on
    // them and on the moved box.
    let obj = "v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n";
    let mut game = world_with(
        "object turned\n  shape box\n  turn 30 40 0\nobject flake\n  shape model flake.obj\n  turn 0 70 0\n  at 0 0 -10\n  solid off\n",
        &[("flake.obj", obj)],
    );
    for (from, target) in [(v(-6.0, 0.9, 0.0), v(0.0, 0.0, 0.0)), (v(-6.0, 0.2, -10.0), v(0.0, 0.0, -10.0))] {
        let half = v(0.5, 0.5, 0.5);
        let hits = found(&mut game, Ask::Box { from, half, dir: x, max: 100.0 });
        assert_eq!(hits.len(), 1, "{target:?}");
        let hit = hits[0];
        let moved = from + x * hit.distance;
        assert!(in_box(hit.point, moved, half), "{target:?}: {hit:?}");
        let on = found(&mut game, Ask::Nearest { point: hit.point, max: 1.0 })[0];
        assert!(on.distance < 1e-3, "{target:?}: {hit:?} is {} m off the object", on.distance);
    }
}
