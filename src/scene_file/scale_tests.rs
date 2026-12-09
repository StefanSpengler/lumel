//! Reading a big scene file costs about the same per object as a small one:
//! the checks across objects look names up ([`super::Names`]) instead of
//! comparing every object with every other.

use super::parse;

/// `n` objects, each naming two others (a trigger and a rule's command).
fn file(n: usize) -> String {
    let mut text = String::from("lumel scene 1\n");
    for i in 0..n {
        text += &format!("object b{i}\n  shape box\n  trigger remove b{}\n", (i + 1) % n);
        text += &format!("  on touched set object b{} color 1 0 0\n", (i * 7) % n);
    }
    text
}

/// The fastest of five reads of `text`, in seconds (a busy machine slows some, rarely all).
fn best(text: &str) -> f64 {
    let read = || {
        let t = std::time::Instant::now();
        let (_, problems) = parse(text);
        assert!(problems.iter().all(|p| !p.error), "{:?}", problems.first());
        t.elapsed().as_secs_f64()
    };
    (0..5).map(|_| read()).fold(f64::MAX, f64::min)
}

#[test]
fn reading_grows_in_step_with_the_objects() {
    // 8 times the objects must take about 8 times as long; looking each
    // name up object by object took 64 times (and 3.6 s for 10,000).
    let (small, big) = (best(&file(1000)), best(&file(8000)));
    assert!(big < small * 24.0, "1000 objects {small:.4} s, 8000 objects {big:.4} s");
}

#[test]
fn names_find_what_find_finds_in_any_case() {
    let text = "lumel scene 1\nobject Door\n  shape box\nobject door\n  shape box\n\
                object spawner\n  shape box\n  spawner 1 3 Door\n  spawner 2 3 DOOR\n";
    let (scene_file, _) = parse(text);
    let names = super::Names::new(&scene_file);
    assert_eq!(names.first("DOOR"), Some(0), "the first of that name");
    assert!(names.has("spawner") && !names.has("window"));
    assert_eq!(names.spawners("door"), [2], "an object with two spawner lines is listed once");
    assert!(names.spawners("spawner").is_empty());
}
