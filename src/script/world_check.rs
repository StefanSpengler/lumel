//! What the check learns from the world built-ins (`world.rs`) while it
//! compiles: a filter map written out with a key filters don't have is an
//! error at its line, and every tag name written as a text is noted as set
//! (`tag`, `set(obj, "tags", ...)`, `obj.tags = ...`) or used (`untag`,
//! `has_tag`, `tagged`, `first_tagged`, a filter's `tags` and `without`),
//! so a scene's check can warn about a tag used that nothing ever sets
//! (`game::tag_check`). Also the help lines of the world built-ins.

use super::ast::{Expr, ExprKind};
use super::compiler::Compiler;
use super::types::did_you_mean;
use super::world::{filter_at, FILTER_KEYS};
use crate::help::{line, Section};

/// Tag names a script writes as texts: those it sets, and those it uses with their lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagUse {
    pub set: Vec<String>,
    pub used: Vec<(String, u32)>,
}

fn literal(e: Option<&Expr>) -> Option<(String, u32)> {
    match e.map(|e| (&e.kind, e.line)) {
        Some((ExprKind::Str(s), line)) => Some((s.to_ascii_lowercase(), line)),
        _ => None,
    }
}

/// Tag names in a text or a list of texts.
fn literals(e: &Expr) -> Vec<(String, u32)> {
    match &e.kind {
        ExprKind::List(items) => items.iter().filter_map(|i| literal(Some(i))).collect(),
        _ => literal(Some(e)).into_iter().collect(),
    }
}

/// Notes the tag names a text written into `tags` sets (`set(obj, "tags", "a b")`, `obj.tags = "a b"`).
pub(super) fn tags_written(c: &mut Compiler, value: &Expr) {
    if let Some((words, _)) = literal(Some(value)) {
        c.tags.set.extend(words.split_whitespace().filter(|w| *w != "none").map(str::to_string));
    }
}

/// The check of one call to built-in `name`.
pub(super) fn check(c: &mut Compiler, name: &str, args: &[Expr]) {
    match name {
        "tag" => c.tags.set.extend(literal(args.get(1)).map(|(t, _)| t)),
        "untag" | "has_tag" => c.tags.used.extend(literal(args.get(1))),
        "tagged" | "first_tagged" => c.tags.used.extend(literal(args.first())),
        "set" if literal(args.get(1)).is_some_and(|(p, _)| p == "tags") => {
            if let Some(value) = args.get(2) {
                tags_written(c, value);
            }
        }
        _ => {}
    }
    let Some(ExprKind::Map(entries)) = filter_at(name).and_then(|at| args.get(at)).map(|a| &a.kind) else { return };
    for (key, value) in entries {
        let ExprKind::Str(k) = &key.kind else { continue };
        match k.as_str() {
            "tags" | "without" => c.tags.used.extend(literals(value)),
            k if FILTER_KEYS.contains(&k) => {}
            k => {
                let hint = did_you_mean(k, FILTER_KEYS.iter().copied());
                let fix = format!("a filter takes {}: {{tags = [\"enemy\"], ignore = [self]}}", FILTER_KEYS.join(", "));
                c.error(key.line, "unknown_filter", format!("a filter has no key {k}{hint}"), fix);
            }
        }
    }
}

pub const HELP: Section = Section {
    title: "Tags and questions about the world (a hit is a map: object, point, normal, distance, inside; \
            FILTER is {tags = [..], without = [..], solid = BOOL, ignore = [..], layers = [..]})",
    lines: &[
        line(
            "tag",
            "tag(OBJECT, TAG)",
            "puts a tag on the object (any one-word name; at most 256 names a game)",
            "tag(self, \"enemy\")",
        ),
        line("untag", "untag(OBJECT, TAG)", "takes the tag off (nothing if it had none)", "untag(self, \"enemy\")"),
        line(
            "has_tag",
            "has_tag(OBJECT, TAG) -> BOOL",
            "whether the object carries the tag (any case)",
            "print(has_tag(self, \"enemy\"))",
        ),
        line(
            "tagged",
            "tagged(TAG) -> LIST",
            "every live object with the tag, in ID order (templates and objects going this step left out)",
            "for e in tagged(\"enemy\") do print(e.name) end",
        ),
        line(
            "objects",
            "objects() -> LIST",
            "every live object of the scene, in ID order (templates and objects going this step left out)",
            "set_value(\"all\", objects())",
        ),
        line(
            "first_tagged",
            "first_tagged(TAG) -> OBJECT",
            "the first of tagged(TAG), or nil",
            "print(first_tagged(\"player\"))",
        ),
        line("tags", "tags(OBJECT) -> LIST", "the object's tags as texts, sorted", "print(tags(self))"),
        line(
            "raycast",
            "raycast(FROM, DIR, MAX[, FILTER]) -> HIT",
            "the first object along the ray within MAX metres, or nil; starting inside one: distance 0, normal -DIR, \
             inside true",
            "local hit = raycast(vec(0, 1, 0), vec(0, 0, -1), 50, {tags = [\"target\"]})",
        ),
        line(
            "raycast_all",
            "raycast_all(FROM, DIR, MAX[, FILTER]) -> LIST",
            "every hit along the ray, nearest first (equal ones by ID)",
            "print(len(raycast_all(vec(0, 1, 0), vec(0, 0, -1), 50)))",
        ),
        line(
            "spherecast",
            "spherecast(FROM, RADIUS, DIR, MAX[, FILTER]) -> HIT",
            "the first object a ball moving along DIR touches (point: where it touches)",
            "print(spherecast(vec(0, 1, 0), 0.5, vec(0, 0, -1), 20))",
        ),
        line(
            "boxcast",
            "boxcast(FROM, HALF, DIR, MAX[, FILTER]) -> HIT",
            "the first object a box (half size HALF, lined up with the world) moving along DIR touches",
            "print(boxcast(vec(0, 1, 0), vec(0.5, 0.5, 0.5), vec(1, 0, 0), 20))",
        ),
        line(
            "overlap_sphere",
            "overlap_sphere(CENTER, RADIUS[, FILTER]) -> LIST",
            "every object touching the ball, in ID order",
            "print(len(overlap_sphere(vec(0, 1, 0), 3, {tags = [\"coin\"]})))",
        ),
        line(
            "overlap_box",
            "overlap_box(CENTER, HALF[, FILTER]) -> LIST",
            "every object touching the box (lined up with the world), in ID order",
            "print(overlap_box(vec(0, 1, 0), vec(2, 1, 2), {solid = true}))",
        ),
        line(
            "nearest",
            "nearest(POINT, MAX[, FILTER]) -> HIT",
            "the object nearest the point within MAX metres (its nearest point, distance 0 if inside), or nil",
            "print(nearest(vec(0, 1, 0), 10, {without = [\"wall\"]}))",
        ),
    ],
};
