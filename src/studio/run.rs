//! Studio run files: what a person does in the studio, written down, so
//! agents test the editor without a window (`lumel play RUN.txt`, when its
//! first line is `studio FILE.scene`). Each line acts on the next steps
//! (60 a second); `expect` lines check the studio there; `shot` lines save
//! a picture of it. One JSON line comes out; exit 1 if an expect failed.
//!
//! ```text
//! studio FILE.scene           the scene to open (relative to this file); always first
//! size W H                    the window's size (default 1920 1080)
//! save-as FILE                Ctrl+S writes here instead (relative to this file)
//! wait N                      N steps with nothing done
//! mouse X Y                   the mouse moves there
//! click X Y|PATH [ctrl|shift] a click at a pixel or the middle of a UI element
//! pick "LABEL" [ctrl|shift]   a click on the Scene tree's row showing LABEL (an object, Environment...)
//! drag PATH DX DY [ctrl]      the left button drags from PATH's middle by DX DY pixels
//! drag PATH onto TARGET       the same, to TARGET's middle (a tab onto another panel)
//! drag PATH to X Y            the same, to a pixel (a file tile into the view)
//! double-click X Y|PATH       two clicks in a row (a scene tile opens it)
//! drag-handle PART DX DY [ctrl]  the same from a handle: x y z, plane-x.., ring-x.., scale-x.., scale-all
//! drag-at X Y DX DY [ctrl]    the same from a pixel
//! view X Y Z YAW PITCH        the view camera there (degrees)
//! right-drag X Y DX DY        the right button down at X Y, the mouse moves DX DY counts
//! hold KEY... N               fly keys held for N steps: w a s d q e shift
//! key NAME                    a shortcut: ctrl+s ctrl+z ctrl+y escape f f5 shift+f5 f10 ctrl+f ctrl+a
//! type "TEXT"                 typed into the focused field
//! edit KEY                    a field's edit key: enter select-all backspace left... (lumel help play)
//! shot FILE.png               a picture of the studio now (on the card with --gpu)
//! shot-game FILE.png          a picture of the separate play window now (Play in a separate window)
//! game-hold KEY... N          keys held in the separate play window for N steps: w a s d q e shift
//! expect selected "NAME"... | expect selected none
//! expect mode edit|play|paused
//! expect line "OBJECT" KEYWORD "WORDS"      the open file's line (WORDS "" : it has none)
//! expect saved | expect unsaved
//! expect file "TEXT"          the file Ctrl+S wrote holds TEXT
//! expect visible PATH | expect hidden PATH | expect text PATH "TEXT"
//! expect value NAME "TEXT"    a value the studio hands its UI (`publish.rs`)
//! expect output "TEXT"        a line of the output panel holds TEXT
//! ```

use super::input::{self, Input, Key};
use super::Studio;
use crate::json::JsonLine;
use std::path::{Path, PathBuf};

/// The separate play window's size (as the window opens it).
pub const GAME_WINDOW: (usize, usize) = (1280, 720);

/// The scene a run file opens, if its first line says `studio FILE` (relative to the run file).
pub fn scene_of(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    let scene = first.strip_prefix("studio ")?.trim();
    Some(tidy(&dir_of(path).join(scene)))
}

/// `path` with `.` and `dir/..` steps taken out; a relative one is written with `/`.
fn tidy(path: &Path) -> String {
    use std::path::Component;
    let mut out = PathBuf::new();
    let mut names = 0;
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if names > 0 => {
                out.pop();
                names -= 1;
            }
            Component::Normal(_) => {
                out.push(c);
                names += 1;
            }
            other => out.push(other),
        }
    }
    let text = out.to_string_lossy().into_owned();
    match path.is_absolute() {
        true => text,
        false => text.replace('\\', "/"),
    }
}

fn dir_of(path: &str) -> PathBuf {
    Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf()
}

/// The quoted words of a line, and its other words.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            out.push(r[..end].to_string());
            rest = r.get(end + 1..).unwrap_or("").trim_start();
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            out.push(rest[..end].to_string());
            rest = rest[end..].trim_start();
        }
    }
    out
}

/// How a run draws its shots.
pub enum Painter<'a> {
    Cpu(lumel::render::RenderSettings),
    #[cfg(windows)]
    Gpu(&'a mut lumel::gpu::GpuRenderer),
    #[cfg(not(windows))]
    None(std::marker::PhantomData<&'a ()>),
}

/// Runs the run file at `path`; `Err` for a line that doesn't read (exit 2 is the caller's).
pub fn run(path: &str, mut painter: Painter) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
    let scene = scene_of(path).ok_or(format!("{path}: the first line must be 'studio FILE.scene'"))?;
    let dir = dir_of(path);
    let size = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("size "))
        .and_then(|s| s.split_once(' ').and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))))
        .unwrap_or((1920usize, 1080usize));
    let mut s = Studio::open(&scene, super::UI_FILE, size, super::prefs::Prefs::default())?;
    let (mut steps, mut expects, mut failed, mut shots) = (0usize, 0usize, Vec::<String>::new(), Vec::<String>::new());
    let mut step = |s: &mut Studio, input: Input| {
        s.step(&input);
        steps += 1;
    };
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let w = words(line);
        let at = |e: String| format!("{path} line {}: {e}", n + 1);
        let num = |i: usize| {
            w.get(i).and_then(|v| v.parse::<i32>().ok()).ok_or_else(|| at(format!("'{line}' needs a number")))
        };
        match w[0].as_str() {
            "studio" | "size" => {}
            "save-as" => {
                s.doc.save_to =
                    dir.join(w.get(1).ok_or_else(|| at("save-as FILE".into()))?).to_string_lossy().into_owned()
            }
            "wait" => (0..num(1)?).for_each(|_| step(&mut s, Input::default())),
            "mouse" => step(&mut s, Input { pointer: Some([num(1)? as i16, num(2)? as i16]), ..Input::default() }),
            "click" | "pick" | "double-click" => {
                let (point, mods) = match w.get(1).and_then(|v| v.parse::<i16>().ok()) {
                    _ if w[0] == "pick" => {
                        let name = w.get(1).map_or("", |n| n);
                        let path = tree_row(&s, name).ok_or_else(|| {
                            at(format!(
                                "no row '{name}' in sight in the Scene tree (filter it or make the window taller)"
                            ))
                        })?;
                        (middle(&s, &path).ok_or_else(|| at(format!("the row '{name}' is not in sight")))?, w.get(2))
                    }
                    Some(x) => ([x, num(2)? as i16], w.get(3)),
                    None => (
                        middle(&s, w.get(1).map_or("", |p| p))
                            .ok_or_else(|| at(format!("no UI element '{}' on screen", w[1])))?,
                        w.get(2),
                    ),
                };
                let (ctrl, shift) = (mods.is_some_and(|m| m == "ctrl"), mods.is_some_and(|m| m == "shift"));
                step(&mut s, Input { pointer: Some(point), ctrl, shift, ..Input::default() });
                step(&mut s, Input { click: true, ctrl, shift, ..Input::default() });
                step(&mut s, Input { release: true, ..Input::default() });
                if w[0] == "double-click" {
                    step(&mut s, Input { click: true, ..Input::default() });
                    step(&mut s, Input { release: true, ..Input::default() });
                }
            }
            "drag" | "drag-handle" | "drag-at" => {
                let (from, rest) = match w[0].as_str() {
                    "drag" => {
                        (middle(&s, w.get(1).map_or("", |p| p)).ok_or_else(|| at("no such UI element".into()))?, 2)
                    }
                    "drag-handle" => {
                        let part = w.get(1).map_or("", |p| p);
                        (s.handle_point(part).ok_or_else(|| at(format!("no handle '{part}' on screen")))?, 2)
                    }
                    _ => ([num(1)? as i16, num(2)? as i16], 3),
                };
                let (dx, dy) = match (w.get(rest).map(String::as_str), w.get(rest + 1)) {
                    // drag PATH onto TARGET: to the target's middle.
                    (Some("onto"), Some(target)) => {
                        let to = middle(&s, target).ok_or_else(|| at(format!("no UI element '{target}' on screen")))?;
                        ((to[0] - from[0]) as i32, (to[1] - from[1]) as i32)
                    }
                    // drag PATH to X Y: to that pixel (a file into the view).
                    (Some("to"), _) => {
                        ((num(rest + 1)? as i32 - from[0] as i32), (num(rest + 2)? as i32 - from[1] as i32))
                    }
                    _ => (num(rest)?, num(rest + 1)?),
                };
                let ctrl = w.get(rest + 2).is_some_and(|m| m == "ctrl");
                step(&mut s, Input { pointer: Some(from), ctrl, ..Input::default() });
                step(&mut s, Input { click: true, ctrl, ..Input::default() });
                for k in 1..=10 {
                    let p = [from[0] + (dx * k / 10) as i16, from[1] + (dy * k / 10) as i16];
                    step(&mut s, Input { pointer: Some(p), ctrl, ..Input::default() });
                }
                step(&mut s, Input { release: true, ..Input::default() });
            }
            "view" => {
                let n: Vec<f32> = w[1..].iter().filter_map(|v| v.parse().ok()).collect();
                let [x, y, z, yaw, pitch] = n[..] else { return Err(at("view X Y Z YAW PITCH".into())) };
                s.camera.position = lumel::math::Vec3::new(x, y, z);
                (s.camera.yaw, s.camera.pitch) = (yaw.to_radians(), pitch.to_radians());
                step(&mut s, Input::default());
            }
            "right-drag" => {
                let (x, y, dx, dy) = (num(1)? as i16, num(2)? as i16, num(3)?, num(4)?);
                step(&mut s, Input { pointer: Some([x, y]), right_down: true, ..Input::default() });
                for _ in 0..10 {
                    step(&mut s, Input { look: [dx / 10, dy / 10], ..Input::default() });
                }
                step(&mut s, Input { right_up: true, ..Input::default() });
            }
            "hold" | "game-hold" => {
                let count = num(w.len() - 1)?;
                let mut held = 0;
                for k in &w[1..w.len() - 1] {
                    held |=
                        input::held_bit(k).ok_or_else(|| at(format!("'{k}' is not a fly key (w a s d q e shift)")))?;
                }
                if w[0] == "game-hold" {
                    // Keys held in the separate play window: the game's, not the studio's.
                    let keys = Input { held, ..Input::default() };
                    for _ in 0..count {
                        s.play_input = Some(super::look::game_input(&keys, false, false, 1.0));
                        step(&mut s, Input::default());
                    }
                    continue;
                }
                // The right button flies the view: hold it over the view's middle.
                let middle = middle(&s, "studio/main/centre/view").unwrap_or([960, 540]);
                step(&mut s, Input { pointer: Some(middle), right_down: true, ..Input::default() });
                (0..count).for_each(|_| step(&mut s, Input { held, ..Input::default() }));
                step(&mut s, Input { right_up: true, ..Input::default() });
            }
            "key" => {
                let name = w.get(1).map_or("", |k| k);
                let key = Key::from_name(name).ok_or_else(|| at(format!("'{name}' is not a studio key")))?;
                step(&mut s, Input { keys: vec![key], ..Input::default() });
            }
            "type" => step(&mut s, Input { typed: w.get(1).cloned().unwrap_or_default(), ..Input::default() }),
            "edit" => {
                let c = lumel::ui::field::Edit::read(w.get(1).map_or("", |k| k))
                    .ok_or_else(|| at("not an edit key".into()))?;
                step(&mut s, Input { typed: c.to_string(), ..Input::default() });
            }
            "shot" | "shot-game" => {
                let file = w.get(1).ok_or_else(|| at("shot FILE.png".into()))?;
                shoot(&s, &mut painter, file, w[0] == "shot-game")?;
                shots.push(file.clone());
            }
            "expect" => {
                expects += 1;
                if let Err(e) = super::expect::expect(&s, &w[1..]) {
                    failed.push(at(e));
                }
            }
            other => {
                return Err(at(format!(
                    "'{other}' is not a studio run line (lumel help play; scenes/studio/studio-run.txt)"
                )))
            }
        }
    }
    for f in &failed {
        eprintln!("{f}");
    }
    let shots: Vec<&str> = shots.iter().map(String::as_str).collect();
    let line = JsonLine::start().str("command", "play").str("studio", &scene).int("steps", steps);
    let line = line.int("expects", expects).int("failed", failed.len()).strs("shots", &shots);
    println!("{}", line.finish());
    Ok(failed.is_empty())
}

/// The path of the Scene tree's row on screen that shows `label` (an object's name, `Environment`...).
fn tree_row(s: &Studio, label: &str) -> Option<String> {
    let k = s.tree.iter().position(|r| r.label == label)?;
    let on_screen = k.checked_sub(s.tree_first)? + 1;
    let path = format!("pane_scene/list/row@{on_screen}");
    // Only a row inside the list's box can be clicked (one scrolled below it can't).
    let laid = lumel::ui::layout(&s.ui, &s.state, s.size, &lumel::ui::Values::of(&s.store));
    let (row, list) = (laid[s.ui.find(&path)?].rect, laid[s.ui.find("pane_scene/list")?].rect);
    let y = (row[1] + row[3]) / 2;
    (list[1] <= y && y < list[3]).then_some(path)
}

/// The middle of UI element `path` now, in picture pixels.
pub fn middle(s: &Studio, path: &str) -> Option<[i16; 2]> {
    let i = s.ui.find(path)?;
    let laid = lumel::ui::layout(&s.ui, &s.state, s.size, &lumel::ui::Values::of(&s.store));
    let [x0, y0, x1, y1] = laid[i].rect;
    laid[i].visible.then_some([((x0 + x1) / 2) as i16, ((y0 + y1) / 2) as i16])
}

/// Saves the studio's picture, or (`game`) the separate play window's at its opening size.
fn shoot(s: &Studio, painter: &mut Painter, file: &str, game: bool) -> Result<(), String> {
    if game && !s.separate() {
        return Err("shot-game: the game is not playing in a separate window".into());
    }
    let mut glyphs = lumel::text::Glyphs::default();
    let (w, h) = if game { GAME_WINDOW } else { s.size };
    match painter {
        Painter::Cpu(settings) => {
            let mut r = lumel::render::Renderer::with_settings(w, h, *settings);
            match game {
                true => _ = s.draw_game_cpu(&mut r),
                false => _ = s.draw_cpu(&mut r, &mut glyphs),
            }
            lumel::png::save(file, w, h, r.pixels())
        }
        #[cfg(windows)]
        Painter::Gpu(gpu) => {
            gpu.resize(w, h)?;
            match game {
                true => _ = s.draw_game_gpu(gpu)?,
                false => _ = s.draw_gpu(gpu, &mut glyphs)?,
            }
            gpu.finish()?;
            lumel::png::save(file, w, h, &gpu.pixels()?)
        }
        #[cfg(not(windows))]
        Painter::None(_) => Err("no renderer".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_words_keep_their_spaces() {
        assert_eq!(
            words("expect line \"cart lamp\" at \"-3 1.1 -2\""),
            ["expect", "line", "cart lamp", "at", "-3 1.1 -2"]
        );
        assert_eq!(words("expect line table reflect \"\""), ["expect", "line", "table", "reflect", ""]);
    }

    #[test]
    fn scene_paths_lose_their_dot_steps() {
        assert_eq!(tidy(Path::new("outputs/studio/../../scenes/lights.scene")), "scenes/lights.scene");
        assert_eq!(tidy(Path::new("./a/./b")), "a/b");
        assert_eq!(tidy(Path::new("../x")), "../x");
    }
}
