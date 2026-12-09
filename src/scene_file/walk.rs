//! The checks only a walk scene gets (`player walk`): the body can't start
//! inside something solid, something must be under it, and objects that
//! collide as their box (models, stretched balls) are pointed out so it is
//! never a surprise. Solids are placed as they are at the start (time 0).

use super::values::bad;
use super::{Mode, Problem, SceneFile, SceneFileTextures};
use crate::collision::{overlaps, sweep_all, Shape};
use crate::math::Vec3;
use std::path::Path;

/// The walking problems of `scene_file` (none unless it is a walk scene that
/// builds); `images` are its images, already read.
pub(super) fn problems(scene_file: &SceneFile, dir: &Path, images: &SceneFileTextures) -> Vec<Problem> {
    let Some(player) = scene_file.player.as_ref().filter(|p| p.value == Mode::Walk) else { return Vec::new() };
    let Ok((scene, built)) = scene_file.build_objects_with(dir, images) else { return Vec::new() };
    let mut found = Vec::new();
    let mut report = |line: usize, (kind, what, fix): (&'static str, String, String)| {
        found.push(Problem { line, kind, what, fix, error: false });
    };
    let mut solids = Vec::new();
    let mut names = Vec::new();
    for (b, object) in built.iter().zip(&scene_file.objects) {
        let (Some(as_), Some(o), false) = (b.solid, &b.object, b.is_template()) else { continue };
        // Only what the walking player collides with (its layers and mask).
        if !super::views::meets_player(object, o.layers, &scene.layers) {
            continue;
        }
        let Some(local) = scene.mesh(o.mesh).bounds() else { continue };
        solids.push(Shape::of(o, local, as_, 0.0));
        names.push(&b.name);
        if object.collides_as_its_box() {
            let what = format!("'{}' collides as its box, not its round shape", object.name);
            report(object.line, bad("collides_as_box", what, "add 'solid box' to say so, or 'solid off'"));
        }
    }
    let eyes = scene_file.start_camera().position;
    let line = scene_file.start.as_ref().map_or(player.line, |s| s.line);
    // The body the scene's `player-*` lines make (as built: `scene.env` holds the rest).
    let feel = crate::game::scene_props::apply_lines(&scene_file.scene_values(), &mut scene.env.clone()).feel;
    let body = feel.body(eyes);
    if let Some(i) = solids.iter().position(|s| overlaps(&body, s)) {
        let what = format!("the player starts inside '{}'", names[i]);
        report(line, bad("start_inside_solid", what, "move the start, or make that object 'solid off'"));
    } else {
        let fall = Vec3::new(0.0, feel.fall_limit - body.bounds().min.y, 0.0);
        if fall.y < 0.0 && sweep_all(&body, fall, &solids).is_none() {
            let what = "nothing solid is under the start, so the player falls out of the world";
            report(line, bad("nothing_under_start", what, "put a floor under the start, or move the start"));
        }
    }
    found
}
