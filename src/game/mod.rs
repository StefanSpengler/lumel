//! The running world: the objects of a scene (or a built-in world) in slots
//! with index+generation IDs, the parts that make them act, and the score.
//! The world changes in one place only, its step (`step.rs`), which runs
//! once per fixed step right after `Player::advance` while the clock runs
//! (see [`advance`]). Renderers only read [`Game::scene`], which the step
//! rebuilds when objects come, go or start and stop moving. Spin and slides
//! are functions of the clock, so a frame between two steps is an
//! in-between picture of the same state.
//!
//! # How the world runs
//!
//! An `ObjectId` is a slot index plus a generation, so a removed object's ID
//! never finds a newer one. The window, `play` and `bench` all call
//! [`advance`]: first `Player::advance`, then, unless paused (P pauses the
//! world too; decided by the flag, since the f32 clock stops showing single
//! steps past about 524,288 s), one step, then the cameras (`cameras.rs`,
//! its notes say how they work).
//!
//! One step, in this order (`step.rs` has the details): touches in slot
//! order (the player's 0.4 m sphere, or walking the body grown by 0.05 m,
//! entered an object's box this step; staying inside does nothing more);
//! then per touched object: collect, each trigger, a kill queued; then
//! spawners due this step (every N steps, below their maximum, template
//! still alive); then removals, then new copies ("TEMPLATE #N"), then the
//! kill (back to the start, score kept). Templates are neither drawn nor
//! touched. `Object` must stay at most 128 bytes (a test): 8 bytes more made
//! the stress world 25% slower on the graphics card, so rare fields go behind
//! a `Box`. Only touchable things and spawners are looked at each step
//! (`Game::active`), so plain objects cost the step nothing. `check` warns
//! `shared_template` when two spawners copy one template, since their copies
//! would get the same names.
//!
//! `expect` lines in a play script (`lumel help play`) are checked after
//! the step they follow (`expect near` measures from the eyes to the object's
//! exact shape, `Game::shape_of`). `use-camera NAME` asks for that camera
//! before the next frame. `expect gone` fails for a name no object ever had
//! (a typo; `Game::ever_had`). `play`'s motion check skips the move into a
//! frame where a kill sent the player back (`motion::check_with`), for every
//! flag kind, and runs on `Game::still_scene` (no touchables or movers); a
//! target of `trigger remove` is solid until the step whose events remove it
//! (`play::motion_of`).
//!
//! Rules (block 2-4 of the fundamentals): every object property is in one
//! table (`props.rs`, with how to add one); `on EVENT COMMAND` lines and
//! timers run through one event queue per step (`rules.rs`, with the event
//! order); `set` with seconds, tracks, scene and clip blends are channels
//! (`channels.rs`); objects are spawned,
//! destroyed, attached and detached (`api.rs`, `attach.rs`). Code (a script
//! host) uses the same API: [`Game::find`], [`Game::property`],
//! [`Game::set_property`], [`Game::spawn_copy`], [`Game::spawn_piece`], [`Game::destroy`],
//! [`Game::attach`], [`Game::detach`], [`Game::emit_event`],
//! [`Game::events`], [`Game::run`] (a parsed command) and
//! [`Game::set_listener`] to hear every event.
//!
//! Scripts (`script` lines; block 5): `scripts.rs` runs each file's
//! handlers as the queue drains, after the `on` lines and before the
//! listener (its doc has the order and the shared step budget);
//! `script_host.rs` is the world a script sees (find, get and set through
//! the property table, spawn, emit, impulse, named values for the UI's
//! `{NAME}`); `schema.rs` is the one list of events and properties that
//! `check`, `help script` and the running game share. A `step` event comes
//! only when a script handles it, and `hit` (physics touches) only when an
//! `on hit` line or handler wants it, so scenes without them pay nothing.
//! Object tracks (`moves NAME`) play in `tracks.rs`.
//!
//! Files: `mod.rs` (Game: slots with index+generation ObjectIds, spawn,
//! remove, the drawn Scene; Thing: an object and its parts; summary),
//! `names.rs` (every name ever had, copies' numbers as runs),
//! `physics.rs` (physics bodies from objects, their poses drawn between
//! steps, the player's push, hits; `physics_tests.rs`),
//! `step.rs` (advance: player, then the world's step, then the cameras; the
//! step order; Event), `props.rs` (the property table), `rules.rs` (events,
//! the queue, timers, commands, Listener), `events.rs` (the one event
//! table rules, scripts and help read), `channels.rs` (every value on its
//! way: ramps and track curves, one per key; frames between steps),
//! `timeline.rs` (stepping to a time, the per-step trace, every-step
//! checks), `api.rs` (properties, spawn, destroy), `attach.rs`
//! (attached objects, carrying a rider; a scene file's parent lines),
//! `pieces.rs` (placed parts linked at load, spawning a piece by file;
//! `piece_tests.rs`), `rule_tests.rs`, `cameras.rs` (Cameras: the live camera, switches,
//! blends, follow, wall pull-in with hold and ease-out, collides-with, look
//! limits; before/now views; Report), `view.rs` (Pose: orbit space, pivot,
//! yaw, pitch, distance, shoulder, fov, blend; Follow: critically damped, as
//! a half-life per axis, lead, lag-max; pure), `compose.rs` (screen composition:
//! screen point, dead and soft zones, look-offset), `noise.rs` (noise blocks on
//! any number property: shake, flicker, sway; impulses), `yaw_hold.rs` (yaw limits, recentring), `camera_motion_tests.rs`
//! (the camera building blocks and scripts' get_camera/set_camera), `body.rs` (the player's body in scenes with cameras:
//! drawn last, hidden when close), `camera_tests.rs` (placing, pull-in,
//! collides-with, switches, cuts, same views), `tests.rs` (IDs, every part,
//! each tie-break, same inputs same world), `scripts.rs`, `script_host.rs`,
//! `schema.rs`, `script_tests.rs` (scripts in the running world),
//! `outside.rs` (the game around the world as scripts see it: UI, sound,
//! settings; their asks for the stepper), `script_asks.rs` (a script's asks
//! and questions of it carried out; `script_api_tests.rs`), `sound_commands.rs`
//! (`play-sound`, `stop-sound`, `set bus`: the scripts' asks), `tracks.rs`
//! (object and scene tracks), `scene_props.rs` (the scene's sun, ambient
//! light, sky and fog as properties, their blends; `scene_props_tests.rs`),
//! `player.rs` (the scene's `player-*` values handed to the player, `set
//! player`), `switch.rs` (another scene replacing this one, what
//! carries over; `carry.rs`, `switch_tests.rs`), `saving.rs` (save and load
//! from scripts; `saving_tests.rs`), `tags.rs` (tags: names, sets, the per-tag lists),
//! `tag_check.rs` (check and doctor: a tag used that nothing sets),
//! `lights.rs` (objects that give light: their light parts by slot, the
//! drawn scene's lights; `light_props.rs`: their rows of the property
//! table; `light_tests.rs`), `material_props.rs` (the finish's rows of the
//! property table: metallic, roughness, emissive...), `particles.rs` (objects that give particles:
//! their swarms in the drawn scene by slot, stepped last; `particle_props.rs`:
//! their rows of the property table; `particle_tests.rs`),
//! `queries.rs` (asking the world: rays, casts, overlaps, nearest; filters),
//! `query_index.rs` (where questions look: still and moving trees, made at
//! the first question; what each object answers as), `query_tests.rs`,
//! `anim.rs` (`clip` lines: each rigged object's clips, advanced and posed
//! into its own mesh copies in the step; bones; `anim_tests.rs`),
//! `clip_values.rs` (clip values by name, for scripts),
//! `walkers.rs` (objects that walk: their bodies, their step, solid to each
//! other and the player; `walker_tests.rs`), `walkmap.rs` (the walk map of
//! the world: built at load, following blockers, route questions, drawn for
//! `--view walkmap`; `walkmap_tests.rs`), `layers.rs` (one layer set for
//! drawing, colliding, touching and asking; masks; `layer_tests.rs`,
//! `layer_life_tests.rs`: pushes, copies, flat counts over spawns),
//! `drawn.rs` (patching the drawn scene for a few spawned or removed
//! objects instead of rebuilding it).

pub mod anim;
#[cfg(test)]
mod anim_tests;
mod api;
mod attach;
mod binds;
mod blend_curve;
mod body;
#[cfg(test)]
mod camera_aim_tests;
#[cfg(test)]
mod camera_block_tests;
#[cfg(test)]
mod camera_frame_tests;
#[cfg(test)]
mod camera_group_tests;
#[cfg(test)]
mod camera_motion_tests;
mod camera_path;
#[cfg(test)]
mod camera_path_tests;
pub mod camera_set;
#[cfg(test)]
mod camera_tests;
#[cfg(test)]
mod camera_turn_tests;
pub mod cameras;
mod carry;
#[cfg(test)]
mod channel_tests;
mod channels;
pub mod clip_values;
mod compose;
mod drawn;
#[cfg(test)]
mod drawn_tests;
pub mod events;
#[cfg(test)]
mod film_tests;
mod group;
#[cfg(test)]
mod layer_life_tests;
#[cfg(test)]
mod layer_tests;
pub mod layers;
mod light_props;
#[cfg(test)]
mod light_tests;
pub mod lights;
mod material_props;
mod names;
mod noise;
#[cfg(test)]
mod noise_tests;
pub mod outside;
pub mod panes;
mod particle_props;
#[cfg(test)]
mod particle_tests;
pub mod particles;
mod physics;
#[cfg(test)]
mod physics_tests;
#[cfg(test)]
mod piece_tests;
mod pieces;
mod player;
#[cfg(test)]
mod player_tests;
mod prop_table;
pub mod props;
pub mod queries;
#[cfg(test)]
mod query_edge_tests;
mod query_index;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod rule_tests;
mod rules;
mod saving;
#[cfg(test)]
mod saving_tests;
pub mod scene_props;
#[cfg(test)]
mod scene_props_tests;
pub mod schema;
#[cfg(test)]
mod script_api_tests;
mod script_asks;
mod script_host;
#[cfg(test)]
mod script_tests;
mod scripts;
mod sound_commands;
mod step;
pub mod switch;
#[cfg(test)]
mod switch_tests;
pub mod tag_check;
mod tags;
pub mod target;
#[cfg(test)]
mod tests;
mod timeline;
mod tracks;
pub mod view;
mod walk_ahead;
#[cfg(test)]
mod walk_ahead_tests;
#[cfg(test)]
mod walker_tests;
mod walkers;
pub mod walkmap;
#[cfg(test)]
mod walkmap_tests;
mod yaw_hold;

pub use walkers::WalkNow;

pub use attach::{child_place, Link};
pub use cameras::{Blocks, Cameras, Report};
pub use channels::{Channel, Ease, Source, Target};
pub use physics::Hit;
pub use rules::{Args, EventKind, Listener, WorldEvent, MAX_DEPTH, MAX_EVENTS};
pub use scripts::{compile_scene_scripts as compile_scripts, ScriptLines, DEFAULT_BUDGET as DEFAULT_SCRIPT_BUDGET};
pub use step::{advance, Event};
pub use tags::{bad_name as bad_tag_name, TagSet, Tags, MAX_TAGS};

use crate::camera::Camera;
use crate::collision::{boxes_meet, reach, separation, CollideAs, Ground, Shape, Solids};
use crate::control::command::{ObjectValue, Value};
use crate::control::{Mode, Player};
use crate::math::{Aabb, Vec3};
use crate::scene::{Object, Scene};
use crate::scene_file::{Action, Built, Property, SceneFile, SceneFileTextures};
use std::path::Path;

/// Radius of the player's touch sphere around the camera, in metres (an
/// object's `touch-reach` adds to it).
pub const TOUCH_RADIUS: f32 = 0.4;
/// How far past its surface a walking body touches things, in metres (an
/// object's `touch-reach` adds to it).
pub const BODY_TOUCH: f32 = 0.05;

fn grown(b: Aabb, by: f32) -> Aabb {
    Aabb::new(b.min - Vec3::splat(by), b.max + Vec3::splat(by))
}

/// Names one object for as long as it lives: once it is removed, its ID
/// finds nothing, even after a new object takes its slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectId {
    index: u32,
    generation: u32,
}

/// One object in the running world.
#[derive(Clone, Debug)]
pub struct Thing {
    pub name: String,
    /// Where it was put (a spawner puts its copies here).
    pub at: Vec3,
    /// What it draws as; `None` without a shape (not drawn, can't be touched).
    pub object: Option<Object>,
    pub collectible: bool,
    pub kill: bool,
    /// What touching it does to other objects, in file order.
    pub triggers: Vec<(Action, String)>,
    /// Commands touching it runs (`set`, `add`, `play-track`...), in file order.
    pub commands: Vec<crate::control::command::Command>,
    pub spawner: Option<Spawner>,
    /// Not in the world: not drawn, not touched; spawners copy it.
    pub template: bool,
    /// What a walking body collides with it as (for a template, its copies); `None`: not solid.
    pub solid: Option<CollideAs>,
    /// Its physics lines (`body`, `mass`, `bounce`, `friction`), if any.
    pub physics: Option<crate::physics::Part>,
    /// The box around its mesh before it is placed.
    local_box: Option<Aabb>,
    /// The touch sphere was inside its box at the last step.
    touching: bool,
    /// Its `on` lines, in file order (`rules.rs`).
    pub rules: Vec<crate::scene_file::Rule>,
    /// Not drawn (`visible off`); still solid and touched.
    pub hidden: bool,
    /// What `solid on` makes it collide as.
    solid_as: CollideAs,
    /// The object it is attached to, and where it is on it (`attach.rs`).
    link: Option<Box<attach::Link>>,
    /// Copies `spawn` made of it (names them "NAME #N").
    copies: u32,
    /// Its script file (`scripts.rs`), which its copies get too.
    script: Option<u16>,
    /// A script (its own or the scene's) has `on_touched` or `on_left`, so
    /// touching it does something.
    felt: bool,
    /// Its clips and its own posed meshes, if it plays any (`anim.rs`).
    anim: Option<Box<anim::Animated>>,
    /// Its walker line's kind + 1 (0: it does not walk; `walkers.rs`), which its copies get too.
    walker: u16,
    /// The layers it collides with and whose touch it feels (`layers.rs`; default all).
    pub collides: crate::scene::Layers,
    pub touched_by: crate::scene::Layers,
    /// How far outside its box a touch still counts, metres, on top of the toucher's own reach.
    pub touch_reach: f32,
    // Its tags are the game's, by slot (`tags.rs`): 8 bytes more here made
    // 1000 tweens 5% slower (each slot no longer a whole number of cache lines).
}

/// A spawner part: a copy of `template` every `every` steps while fewer than `max` of its copies are alive.
#[derive(Clone, Debug)]
pub struct Spawner {
    pub every: u64,
    pub max: u32,
    pub template: String,
    /// Copies made so far (names them "TEMPLATE #N").
    made: u32,
    alive: Vec<ObjectId>,
}

impl Thing {
    fn new(name: String, at: Vec3, object: Option<Object>, parts: &[Property], scene: &Scene) -> Thing {
        let local_box = object.as_ref().and_then(|o| scene.mesh(o.mesh).bounds());
        let anim = anim::from_lines(object.as_ref(), parts, scene);
        let mut thing = Thing {
            anim,
            name,
            at,
            object,
            collectible: false,
            kill: false,
            triggers: Vec::new(),
            commands: Vec::new(),
            spawner: None,
            template: false,
            solid: None,
            physics: None,
            local_box,
            touching: false,
            rules: Vec::new(),
            hidden: false,
            solid_as: CollideAs::Box,
            link: None,
            copies: 0,
            script: None,
            felt: false,
            walker: 0,
            collides: crate::scene::ALL_LAYERS,
            touched_by: crate::scene::ALL_LAYERS,
            touch_reach: 0.0,
        };
        for part in parts {
            if let Some(physics) = physics::with_line(thing.physics, part) {
                thing.physics = Some(physics);
                continue;
            }
            match part {
                Property::On(rule) => thing.rules.push(rule.clone()),
                Property::Collectible => thing.collectible = true,
                Property::Kill => thing.kill = true,
                Property::Template => thing.template = true,
                Property::Visible(on) => thing.hidden = !on,
                Property::Trigger { action, target } => thing.triggers.push((*action, target.clone())),
                Property::Do(command) => thing.commands.push(command.clone()),
                Property::Collide { prop, value: Value::Name(words) } => {
                    // A name no object is in adds nothing; the others still count.
                    let words: Vec<String> = words.split_whitespace().map(String::from).collect();
                    let bits = crate::scene_file::views::mask_bits(&scene.layers, &words);
                    match prop {
                        ObjectValue::CollidesWith => thing.collides = bits,
                        _ => thing.touched_by = bits,
                    }
                }
                Property::Collide { prop: ObjectValue::TouchReach, value } => {
                    thing.touch_reach = prop_table::first(value)
                }
                Property::Spawner { seconds, max, template } => {
                    let every = ((seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64).max(1);
                    thing.spawner =
                        Some(Spawner { every, max: *max, template: template.clone(), made: 0, alive: vec![] });
                }
                _ => {}
            }
        }
        thing
    }

    /// Whether touching it does something (and it can be touched at all).
    pub fn touchable(&self) -> bool {
        let acts = self.collectible
            || self.kill
            || !self.triggers.is_empty()
            || !self.commands.is_empty()
            || self.felt
            || self.rules.iter().any(|r| r.when.touches());
        !self.template && self.local_box.is_some() && acts
    }

    /// Whether the step has anything to do with it (touches or spawns).
    fn active(&self) -> bool {
        self.touchable() || (!self.template && self.spawner.is_some())
    }

    /// The box it can never leave, if it is solid and in the world (a
    /// physics body goes anywhere: it has none).
    fn reach(&self) -> Option<Aabb> {
        let (Some(_), Some(local), Some(object), false) = (self.solid, self.local_box, &self.object, self.template)
        else {
            return None;
        };
        // A walker goes anywhere too: its box now is kept apart (`walkers.rs`).
        if self.is_body() || self.walker > 0 {
            return None;
        }
        Some(reach(object, local))
    }

    /// Its solid shape at `time`, if it is solid and in the world.
    fn shape(&self, time: f32) -> Option<Shape> {
        self.shape_with(self.object.as_ref()?, time)
    }

    /// [`Thing::shape`] if its object were `object`.
    fn shape_with(&self, object: &Object, time: f32) -> Option<Shape> {
        let (Some(as_), Some(local), false) = (self.solid, self.local_box, self.template) else { return None };
        Some(Shape::of(object, local, as_, time))
    }

    /// Whether the player touches it: while flying the touch sphere around
    /// the camera, while walking the body grown by [`BODY_TOUCH`], against its box at `time`.
    fn touched_by(&self, player: &Player, time: f32) -> bool {
        if self.touched_by & layers::PLAYER.layers == 0 {
            return false;
        }
        match player.mode {
            Mode::Fly => self.touches(player.camera.position, time),
            Mode::Walk => {
                let (Some(local), Some(object)) = (self.local_box, &self.object) else { return false };
                let body = player.body();
                let placed = Shape::of(object, local, CollideAs::Box, time);
                let reach = BODY_TOUCH + self.touch_reach;
                boxes_meet(&body.bounds(), &grown(placed.bounds(), reach)) && separation(&body, &placed).gap <= reach
            }
        }
    }

    /// Whether the touch sphere around `point` (grown by its `touch-reach`) reaches its box at `time`.
    fn touches(&self, point: Vec3, time: f32) -> bool {
        let radius = TOUCH_RADIUS + self.touch_reach;
        let (Some(local), Some(object)) = (self.local_box, &self.object) else { return false };
        // Far from it: no need to place the box (turning it costs sines and cosines).
        // The placed box stays inside a cube of half-size `reach` around its
        // position, so nothing further than reach * sqrt(3) can touch it.
        let corner = Vec3::new(
            local.min.x.abs().max(local.max.x.abs()),
            local.min.y.abs().max(local.max.y.abs()),
            local.min.z.abs().max(local.max.z.abs()),
        );
        let s = object.scale;
        let reach = corner.length() * s.x.abs().max(s.y.abs()).max(s.z.abs());
        if (object.position_at(time) - point).length() > reach * 3f32.sqrt() + radius {
            return false;
        }
        let b = local.transformed(&object.model_matrix(time));
        (b.closest_point(point) - point).length() <= radius
    }
}

struct Slot {
    generation: u32,
    thing: Option<Thing>,
}

/// The walking body walks on the live solid objects, by slot.
impl Ground for Game {
    fn solids(&self) -> &Solids {
        &self.solids
    }

    fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
        self.slots.get(slot as usize)?.thing.as_ref()?.shape(time)
    }

    fn object(&self, slot: u32) -> Option<&Object> {
        self.slots.get(slot as usize)?.thing.as_ref()?.object.as_ref()
    }

    fn carry(&self, slot: u32, point: Vec3, from: f32, to: f32) -> crate::collision::Carry {
        self.carry_on(slot, point, from, to)
    }
}

/// The running world. See the module doc.
pub struct Game {
    /// What the renderers draw: every live object with a shape that is not a template, in slot order.
    scene: Scene,
    slots: Vec<Slot>,
    /// Empty slots, reused last-freed first.
    free: Vec<u32>,
    /// The slots the step looks at (touchable things and spawners), in slot
    /// order, so a big world of plain objects costs the step nothing.
    active: Vec<u32>,
    /// Every name an object has had since the start (for `expect gone`), a
    /// copy's numbers as runs so a spawner running for hours adds nothing (`names.rs`).
    names: names::Names,
    // Live names include templates. Duplicate names resolve in slot order.
    by_name: std::collections::HashMap<String, Vec<u32>>,
    start: Camera,
    score: u32,
    /// World steps since the start (spawner timers count these).
    steps: u64,
    /// The touch state was set from where the player started.
    begun: bool,
    /// The scene needs rebuilding.
    dirty: bool,
    /// Slots spawned or emptied since the last rebuild: the scene is
    /// patched for just these (`drawn.rs`) unless it is `dirty`.
    pending: Vec<u32>,
    /// How many objects come after the slots' in the drawn scene (the walk
    /// map's drawing and the player's body), as the last rebuild left it.
    tail: usize,
    /// How many objects the drawn scene had after the last rebuild or patch.
    drawn_len: usize,
    /// Every solid object, found fast (for a walking body).
    solids: Solids,
    /// How the player moves unless a script says otherwise (the scene's `player` line).
    mode: Mode,
    /// What the walking body touched in the last step, by slot.
    touched: Vec<u32>,
    /// A scene's cameras (`None`: the view is the player's own camera, as always).
    cameras: Option<Box<Cameras>>,
    /// The player's body, drawn in a scene with cameras.
    body: Option<body::Body>,
    /// The scene's `bind` and `cursor` lines.
    binds: binds::Binds,
    /// The physics bodies (`None`: the world has none and the step skips them).
    physics: Option<Box<physics::Bodies>>,
    /// Each slot's place in the drawn scene (`u32::MAX`: not drawn), from the last rebuild.
    drawn: Vec<u32>,
    /// The velocity the walking player wanted in its last step (it pushes bodies with it).
    wanted: crate::math::Vec3,
    /// Where the player's feet were when this step began (flying: its eyes); `player_at()` in scripts.
    player_at: crate::math::Vec3,
    /// Events, rules, timers, tweens and attachments (`rules.rs`).
    rules: rules::Rules,
    /// The scene's scripts (`scripts.rs`; `None`: it has none).
    scripts: Option<Box<scripts::Scripts>>,
    /// What scripts printed and every error, kept for `inspect` and `expect`.
    lines: ScriptLines,
    /// Named values scripts set (`set_value`), by name; UI labels show them.
    values: Vec<(String, crate::script::Value)>,
    /// Buttons scripts read by name ([`bind::Button`](crate::control::bind::Button) bits):
    /// the window gives them to the game as it does bound ones.
    keys_read: u64,
    /// Bound buttons held now, and those that went down in the step `keys_step`.
    keys_held: u64,
    keys_down: u64,
    keys_step: u64,
    /// Copies with a script made since the step began: each gets its instance
    /// when its `spawned` event is heard, or, if that event was dropped (too
    /// many or too deep), when the next step begins.
    unadopted: Vec<ObjectId>,
    /// The run this scene is part of: its file, saves, switches (`switch.rs`).
    run: switch::Run,
    /// Tag names and who carries each (`tags.rs`).
    tags: Tags,
    /// Where questions look (`query_index.rs`), made at the first question.
    queries: Option<Box<query_index::Index>>,
    /// The objects that give light, by slot (sorted), and their lights (`lights.rs`).
    lights: Vec<(u32, lights::LightPart)>,
    /// Whose each of the drawn scene's particle swarms is: a slot each, sorted (`particles.rs`).
    particle_slots: Vec<u32>,
    /// The scene's sun, ambient light, sky, fog and `player-*` values (`scene_props.rs`).
    scene_props: scene_props::SceneProps,
    /// `set player` and `add player` commands waiting for the player (`player.rs`).
    player_asks: Vec<crate::control::command::Command>,
    /// One of them moved the player somewhere else in this step (a teleport, not motion).
    player_sent: bool,
    /// A `set player turn` over seconds under way (`player.rs`).
    turn_blend: Option<player::TurnBlend>,
    /// Steps since the player last moved or turned (`idle_time()` in scripts).
    idle_steps: u32,
    /// The moves the player makes this step, one bit per [`Key`](crate::control::Key) (`action()`).
    moves: u16,
    /// The player's yaw and pitch when this step began, radians (`player_turn()` in scripts).
    player_turn: [f32; 2],
    /// The player went back to the start ("killed", "fell"): `respawned` goes out at the next rules.
    respawned: Option<&'static str>,
    /// The player has had this scene's feel: a new eye height from now on keeps the feet.
    feel_given: bool,
    /// Buttons picked for moves while it ran (`set scene key-jump e`), the
    /// player's own choice that carries to the next scene (`carry.rs`).
    keys_chosen: Vec<(crate::control::command::SceneValue, crate::control::command::Value)>,
    /// The scene's noise blocks (`noise.rs`).
    noises: Vec<noise::Noise>,
    /// Objects playing clips: whether any, and spare mesh copies (`anim.rs`).
    anims: anim::Anims,
    /// The walkers (`walkers.rs`; `None`: the world has no walker lines).
    walkers: Option<Box<walkers::Walkers>>,
    /// The walk map (`walkmap.rs`; `None`: the scene has no walkmap lines).
    walkmap: Option<Box<walkmap::Walkmap>>,
    /// The pieces it can spawn by file (`pieces.rs`).
    pieces: pieces::Kinds,
    /// The game around the world as scripts see it, and what they asked of it (`outside.rs`).
    around: outside::Around,
}

impl Game {
    /// The world of a scene; model paths are relative to `dir`. A scene as
    /// written has its pieces placed first (`scene_file::pieces`; their
    /// errors are this one's).
    pub fn from_scene_file(scene_file: &SceneFile, dir: &Path) -> Result<Game, String> {
        let (expanded, problems) = crate::scene_file::expand(scene_file, dir);
        if let Some(errors) = crate::scene_file::errors("scene", &problems) {
            return Err(errors);
        }
        Game::from_scene_file_with(&expanded, dir, &SceneFileTextures::load(&expanded, dir))
    }

    /// Places a scene's pieces if it is the scene as written (an editor's
    /// file, say): the world always holds every part.
    fn placed(
        scene_file: &SceneFile,
        dir: &Path,
        textures: &SceneFileTextures,
    ) -> Result<Option<(SceneFile, SceneFileTextures)>, String> {
        if scene_file.pieces.expanded {
            return Ok(None);
        }
        let (expanded, problems) = crate::scene_file::expand(scene_file, dir);
        if let Some(errors) = crate::scene_file::errors("scene", &problems) {
            return Err(errors);
        }
        // The pieces' images too: `textures` holds only what the scene's own objects wear.
        let textures = SceneFileTextures::load_keeping(&expanded, dir, textures);
        Ok(Some((expanded, textures)))
    }

    /// [`Game::from_scene_file`] with the scene's images already read (`textures`, a load of `scene_file`).
    pub fn from_scene_file_with(
        scene_file: &SceneFile,
        dir: &Path,
        textures: &SceneFileTextures,
    ) -> Result<Game, String> {
        Game::from_scene_file_carrying(scene_file, dir, textures, switch::Carry::default())
    }

    /// [`Game::from_scene_file_with`] as part of a run: `carry` is what it
    /// takes over (the first scene's file and saves, or a switch's; `switch.rs`).
    pub fn from_scene_file_carrying(
        scene_file: &SceneFile,
        dir: &Path,
        textures: &SceneFileTextures,
        carry: switch::Carry,
    ) -> Result<Game, String> {
        let placed = Game::placed(scene_file, dir, textures)?;
        let (scene_file, textures) = placed.as_ref().map_or((scene_file, textures), |(s, t)| (s, t));
        let programs = scripts::compile_scene_scripts(scene_file, dir)?;
        let (scene, built) = scene_file.build_objects_with(dir, textures)?;
        let tag_lines = built.iter().map(|b| b.parts.iter().flat_map(Property::tag_names).collect()).collect();
        let light_lines = built.iter().map(|b| lights::LightPart::from_lines(&b.parts)).collect();
        let particle_lines = built.iter().map(|b| particles::from_lines(&b.parts)).collect();
        let walker_lines: Vec<_> = built
            .iter()
            .map(|b| b.parts.iter().find_map(|p| if let Property::Walker(w) = p { Some(*w) } else { None }))
            .collect();
        let (walker_kinds, walker_of) = walkers::kinds(&walker_lines);
        let parents: Vec<Option<String>> = built
            .iter()
            .map(|b| b.parts.iter().find_map(|p| if let Property::Parent(n) = p { Some(n.clone()) } else { None }))
            .collect();
        let things = built.into_iter().zip(walker_of).map(|(Built { name, at, object, parts, solid }, walker)| Thing {
            solid,
            solid_as: solid.unwrap_or(CollideAs::Box),
            walker,
            ..Thing::new(name, at, object, &parts, &scene)
        });
        let things: Vec<Thing> = things.collect();
        let listening = !scene_file.rules.is_empty() || things.iter().any(|t| !t.rules.is_empty());
        let mut game = Game::new(scene, things, scene_file.start_camera());
        // The build put the scene's property lines into the environment; keep their values.
        let scene_lines = scene_file.scene_values();
        game.scene_props = scene_props::apply_lines(&scene_lines, &mut game.scene.env);
        game.scene_props.seed_mouse(scene_file.mouse(), &scene_lines);
        game.load_noise(scene_file);
        game.load_tags(tag_lines)?;
        game.load_lights(light_lines);
        game.load_particles(particle_lines);
        game.start_walkers(walker_kinds);
        game.load_walkmap(scene_file.walkmap())?;
        game.mode = scene_file.mode();
        game.set_binds(scene_file);
        // `key-jump e` lines: the bindings are the keys' truth.
        for (p, v) in scene_file.scene_values() {
            if let (Some(key), crate::control::command::Value::Name(button)) = (p.key_move(), &v) {
                game.set_move_button(key, button);
            }
        }
        game.set_physics(scene_file.gravity(), scene_file.push());
        let timers: Vec<_> = scene_file.timers.iter().map(|t| t.value.clone()).collect();
        let rules = scene_file.rules.iter().map(|r| r.value.clone()).collect();
        game.rules = rules::Rules::new(&timers, rules, listening);
        let object_rules = game.things().flat_map(|(_, t)| t.rules.iter());
        let lines = scene_file.rules.iter().map(|r| &r.value).chain(object_rules);
        let waited = lines.fold(0, |set, r| set | events::bit(r.when.name()));
        game.listen_for(waited, |_| false);
        game.rules.tracks = tracks::object_tracks(&scene_file.tracks);
        // After the rules are made: a part's link joins their list of attached slots.
        game.load_pieces(&parents, &scene_file.pieces.spawnable);
        if let Some(setup) = scene_file.camera_setup() {
            game.set_cameras(Cameras::new(setup));
        }
        game.arrive(scene_file, carry);
        game.load_scripts(scene_file, programs);
        Ok(game)
    }

    /// A world from a built scene (objects with no parts, every one solid as
    /// its box); `start` is where a kill sends the player.
    pub fn from_scene(mut scene: Scene, start: Camera) -> Game {
        let objects = std::mem::take(&mut scene.objects);
        let things: Vec<Thing> = objects
            .into_iter()
            .map(|o| Thing {
                solid: Some(CollideAs::Box),
                ..Thing::new(o.name.to_string(), o.position, Some(o), &[], &scene)
            })
            .collect();
        Game::new(scene, things, start)
    }

    fn new(scene: Scene, things: Vec<Thing>, start: Camera) -> Game {
        let active = (0..things.len() as u32).filter(|&i| things[i as usize].active()).collect();
        let mut by_name = std::collections::HashMap::<String, Vec<u32>>::with_capacity(things.len());
        for (i, t) in things.iter().enumerate() {
            by_name.entry(t.name.to_ascii_lowercase()).or_default().push(i as u32);
        }
        let names = things.iter().map(|t| t.name.to_ascii_lowercase()).collect();
        let mut anims = anim::Anims::default();
        anims.any = things.iter().any(|t| t.anim.is_some());
        let solids = Solids::new(things.iter().enumerate().filter_map(|(i, t)| Some((i as u32, t.reach()?))).collect());
        let slots = things.into_iter().map(|t| Slot { generation: 0, thing: Some(t) }).collect();
        let (free, score, steps) = (Vec::new(), 0, 0);
        let mut game = Game {
            scene,
            slots,
            free,
            active,
            names,
            by_name,
            start,
            score,
            steps,
            begun: false,
            dirty: true,
            pending: Vec::new(),
            tail: 0,
            drawn_len: 0,
            solids,
            mode: Mode::Fly,
            touched: Vec::new(),
            cameras: None,
            body: None,
            binds: binds::Binds::default(),
            physics: None,
            drawn: Vec::new(),
            wanted: crate::math::Vec3::ZERO,
            player_at: crate::math::Vec3::ZERO,
            rules: rules::Rules::default(),
            scripts: None,
            lines: ScriptLines::default(),
            values: Vec::new(),
            keys_read: 0,
            keys_held: 0,
            keys_down: 0,
            keys_step: 0,
            unadopted: Vec::new(),
            run: switch::Run::default(),
            tags: Tags::default(),
            queries: None,
            lights: Vec::new(),
            particle_slots: Vec::new(),
            scene_props: scene_props::SceneProps::default(),
            player_asks: Vec::new(),
            player_sent: false,
            turn_blend: None,
            idle_steps: 0,
            moves: 0,
            player_turn: [0.0; 2],
            respawned: None,
            feel_given: false,
            keys_chosen: Vec::new(),
            noises: Vec::new(),
            anims,
            walkers: None,
            walkmap: None,
            pieces: pieces::Kinds::default(),
            around: Default::default(),
        };
        game.start_physics();
        game.sync();
        game
    }

    /// Gives the world a scene's `bind` and `cursor` lines (any world, a built one too).
    pub fn set_binds(&mut self, scene_file: &SceneFile) {
        let cursor = scene_file.cursor.as_ref().map_or(Default::default(), |c| c.value);
        self.binds = binds::Binds::new(scene_file.binds.iter().map(|b| b.value.clone()).collect(), cursor);
    }

    /// Gives the world cameras (a scene's, or any made in code): from now on
    /// they make the view and the player's body is drawn.
    pub fn set_cameras(&mut self, cameras: Cameras) {
        self.cameras = Some(Box::new(cameras));
        if self.body.is_none() {
            let props = &self.scene_props;
            self.body = Some(body::Body::new(&mut self.scene, &props.feel, props.player_color));
        }
    }

    /// The cameras, if the world has any.
    pub fn cameras(&self) -> Option<&Cameras> {
        self.cameras.as_deref()
    }

    /// Makes the camera called `name` live at the next step (blending as the scene says).
    pub fn use_camera(&mut self, name: &str) -> Result<(), String> {
        match self.cameras.as_mut().map(|c| c.ask(name)) {
            Some(true) => Ok(()),
            Some(false) => Err(format!("there is no camera called '{name}' in this scene")),
            None => Err(format!("this world has no cameras, so it can't use camera '{name}'")),
        }
    }

    /// Carries out a command (any `control::command` form) now: a camera's
    /// shows from the cameras' next step, an object's as `rules.rs` says
    /// (`self` and `other` name nothing here: see [`Game::run_in`]).
    pub fn run(&mut self, command: &crate::control::command::Command) -> Result<(), String> {
        self.run_in(command, None, None)
    }

    /// How the scene says the mouse turns the view: its `mouse-*` values
    /// (from its `mouse` line); [`Game::mouse_with`] adds the live camera's zoom.
    pub fn mouse(&self) -> crate::scene_file::Mouse {
        self.scene_props.mouse()
    }

    /// `mouse` (the scene's or a player's own) slowed as the live camera zooms in, by its fov-scale.
    pub fn mouse_with(&self, mouse: crate::scene_file::Mouse) -> crate::scene_file::Mouse {
        mouse.scaled(self.cameras.as_ref().map_or(1.0, |c| c.zoom_turn()))
    }

    /// Starts the world from where `player` is, as its first step would (the
    /// touch state, and the cameras: the first live one may set the pitch).
    pub fn start(&mut self, player: &mut Player) {
        if !self.begun {
            self.begin(player);
        }
    }

    /// What the player sees now: the live camera's view after the last step
    /// (as if started, before the first), or the player's own camera.
    pub fn view(&self, player: &Player) -> Camera {
        match &self.cameras {
            Some(c) if c.begun() => c.camera(&c.now),
            Some(c) => {
                let (mut c, mut player) = (c.clone(), *player);
                c.begin(self, &mut player);
                c.camera(&c.now)
            }
            None => player.camera,
        }
    }

    /// The live camera now, if the world has cameras.
    pub fn camera_report(&self, player: &Player) -> Option<Report> {
        self.cameras.as_ref().filter(|c| c.begun()).map(|c| c.report(self, player))
    }

    /// The cameras' step: after the player's and the world's.
    fn step_cameras(&mut self, player: &mut Player, sent_back: bool) {
        // After the world's step: the noise goes back on (`noise.rs`).
        self.noise_on();
        let Some(mut cameras) = self.cameras.take() else { return };
        if cameras.begun() {
            cameras.step(self, player, sent_back);
        } else {
            cameras.begin(self, player);
        }
        let hidden = cameras.hides_body(player);
        self.cameras = Some(cameras);
        self.show_body(player.camera.position, hidden);
    }

    /// How the player moves unless a script says otherwise.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The names of what the walking body touched in the last step, in the order touched.
    pub fn touched(&self) -> Vec<&str> {
        self.touched.iter().filter_map(|&slot| self.slot_name(slot)).collect()
    }

    /// The exact shape of the live object `id` at `time`, if it has one:
    /// what a walking body collides with, or its turned box if it is not solid.
    pub fn shape_of(&self, id: ObjectId, time: f32) -> Option<Shape> {
        let t = self.get(id)?;
        t.shape(time).or_else(|| Some(Shape::of(t.object.as_ref()?, t.local_box?, CollideAs::Box, time)))
    }

    /// The name of the object in `slot`, if one is there.
    pub fn slot_name(&self, slot: u32) -> Option<&str> {
        self.slots.get(slot as usize)?.thing.as_ref().map(|t| t.name.as_str())
    }

    /// What to draw now.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// What to draw, to add things only a tool shows (the studio's ground grid)
    /// after the last object. The world never reads them; the next step may
    /// rebuild the list, so add them only to a world that stands still.
    pub fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }

    /// Swaps the images objects show (a changed image file was read again):
    /// the scene file's images, which come first; models' images after them
    /// are kept. Only the picture changes: the world never depends on images.
    pub fn set_textures(&mut self, textures: Vec<std::sync::Arc<crate::texture::Texture>>) {
        let files = textures.len().min(self.scene.textures.len());
        self.scene.textures.splice(..files, textures);
    }

    pub fn score(&self) -> u32 {
        self.score
    }

    /// World steps since the start.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Where the player starts, and where a kill sends it back to.
    pub fn start_camera(&self) -> Camera {
        self.start
    }

    /// Whether anything in the world can be collected (then the score is worth showing).
    pub fn keeps_score(&self) -> bool {
        self.things().any(|(_, t)| t.collectible)
    }

    /// The live object `id` names, if it is still alive.
    pub fn get(&self, id: ObjectId) -> Option<&Thing> {
        let slot = self.slots.get(id.index as usize)?;
        slot.thing.as_ref().filter(|_| slot.generation == id.generation)
    }

    fn get_mut(&mut self, id: ObjectId) -> Option<&mut Thing> {
        let slot = self.slots.get_mut(id.index as usize)?;
        slot.thing.as_mut().filter(|_| slot.generation == id.generation)
    }

    /// Every live object, in slot order.
    pub fn things(&self) -> impl Iterator<Item = (ObjectId, &Thing)> {
        self.slots.iter().enumerate().filter_map(|(i, slot)| {
            slot.thing.as_ref().map(|t| (ObjectId { index: i as u32, generation: slot.generation }, t))
        })
    }

    /// The first live object called `name` (any case), templates included.
    pub fn find(&self, name: &str) -> Option<ObjectId> {
        let lower;
        let key = if name.bytes().any(|b| b.is_ascii_uppercase()) {
            lower = name.to_ascii_lowercase();
            lower.as_str()
        } else {
            name
        };
        let index = *self.by_name.get(key)?.first()?;
        Some(ObjectId { index, generation: self.slots[index as usize].generation })
    }

    /// Whether an object called `name` (any case) was ever in this world, alive now or not.
    pub fn ever_had(&self, name: &str) -> bool {
        self.names.had(name)
    }

    /// Adds an object, in the last freed slot if there is one.
    pub fn spawn(&mut self, thing: Thing) -> ObjectId {
        self.names.add(&thing.name);
        let key = thing.name.to_ascii_lowercase();
        let active = thing.active();
        let reach = thing.reach();
        let scripted = thing.script.is_some(); // only scripts' load sets it
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.thing = Some(thing);
                ObjectId { index, generation: slot.generation }
            }
            None => {
                self.slots.push(Slot { generation: 0, thing: Some(thing) });
                ObjectId { index: self.slots.len() as u32 - 1, generation: 0 }
            }
        };
        let ids = self.by_name.entry(key).or_default();
        ids.insert(ids.partition_point(|&i| i < id.index), id.index);
        self.pending.push(id.index);
        if scripted {
            self.unadopted.push(id);
        }
        self.query_changed(id.index);
        if active {
            if let Err(at) = self.active.binary_search(&id.index) {
                self.active.insert(at, id.index);
            }
        }
        if let Some(reach) = reach {
            self.solids.add(id.index, reach);
        }
        self.physics_spawned(id.index, reach);
        self.walker_spawned(id.index);
        id
    }

    /// The live things the step looks at, in slot order.
    fn active_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.active.iter().map(|&index| ObjectId { index, generation: self.slots[index as usize].generation })
    }

    /// Removes the object `id` names; false if it was gone already.
    pub fn remove(&mut self, id: ObjectId) -> bool {
        if !self.remove_slot(id) {
            return false;
        }
        self.physics_removed(id.index);
        true
    }

    fn remove_slot(&mut self, id: ObjectId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        let slot = &mut self.slots[id.index as usize];
        let gone = slot.thing.take().expect("checked above");
        slot.generation += 1;
        let key = gone.name.to_ascii_lowercase();
        let ids = self.by_name.get_mut(&key).expect("live name");
        ids.remove(ids.binary_search(&id.index).expect("live slot"));
        if ids.is_empty() {
            self.by_name.remove(&key);
        }
        if gone.script.is_some() {
            if let Some(s) = &mut self.scripts {
                s.invalidate();
            }
        }
        self.keep_spare(&gone);
        // The slot's next object starts with no tags and no light.
        self.tags.give(id.index, TagSet::default(), !gone.template);
        self.set_light(id.index, None);
        self.set_particles(id.index, None);
        // Its channels go with it (a slot's next object starts with none).
        if !self.rules.channels.is_empty() {
            self.rules.channels.retain(|c| c.owner != Some(id));
        }
        self.query_changed(id.index);
        self.free.push(id.index);
        if let Ok(at) = self.active.binary_search(&id.index) {
            self.active.remove(at);
        }
        self.walker_removed(id.index);
        self.pending.push(id.index);
        true
    }

    /// Rebuilds the scene from the slots if anything changed; only patches
    /// it when just a few objects came or went (`drawn.rs`).
    fn sync(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            if self.patch_drawn() {
                self.sync_lights();
            }
            return;
        }
        self.pending.clear();
        // The last drawn objects give back their names when they keep them,
        // so a big world remade for one spawn allocates next to nothing.
        let capacity = self.scene.objects.len();
        let mut was = std::mem::replace(&mut self.scene.objects, Vec::with_capacity(capacity));
        let was_drawn = std::mem::take(&mut self.drawn);
        self.drawn.resize(self.slots.len(), u32::MAX);
        for (slot, thing) in self.slots.iter().enumerate().filter_map(|(i, s)| Some((i, s.thing.as_ref()?))) {
            // A hidden object (`visible off`) is not drawn, but is still there.
            if let (Some(object), false) = (&thing.object, thing.template || thing.hidden) {
                // Reports and --frame know it by its own name (a copy's, not its template's).
                let old = was_drawn.get(slot).and_then(|&i| was.get_mut(i as usize));
                let name = match old.filter(|o| *o.name == *thing.name) {
                    Some(o) => std::mem::take(&mut o.name),
                    None => thing.name.as_str().into(),
                };
                // A model's parts are drawn right after it (`scene::model`).
                self.drawn[slot] = self.scene.add(object.renamed(name)) as u32;
            }
        }
        self.push_tail();
        self.sync_lights();
    }

    /// The scene without what the player is meant to touch or what moves out
    /// of the way (touch parts, slides): the still things the camera should
    /// not fly through, for the motion check, each by its own name. What a
    /// trigger removes is in it: it is solid until the step that removes it
    /// (`play` knows when from the events).
    pub fn still_scene(&self) -> Scene {
        let mut scene = self.scene.clone();
        scene.objects.clear();
        scene.lights.clear(); // they ride the drawn scene's objects, which this scene doesn't have
        scene.particles.clear();
        let moving = self.moved_by_rules();
        // A hidden object nothing collides with (a camera's confine box) is in nobody's way.
        let unseen = |t: &Thing| t.hidden && t.solid.is_none();
        let still = |t: &Thing| {
            !t.template && !t.touchable() && !unseen(t) && !moving.iter().any(|n| n.eq_ignore_ascii_case(&t.name))
        };
        for (_, t) in self.things().filter(|(_, t)| still(t)) {
            if let Some(object) = t.object.as_ref().filter(|o| o.slide.is_none()) {
                let mut object = object.clone();
                object.name = t.name.as_str().into();
                // Boxes only: a model is its carrier's box, its parts left out.
                scene.objects.push(object);
            }
        }
        scene
    }

    /// The state in short text, one live object a line, for comparing two runs.
    pub fn summary(&self) -> String {
        let mut out = format!("steps {} score {}\n", self.steps, self.score);
        for (id, t) in self.things() {
            let slide = t.object.as_ref().and_then(|o| o.slide.as_deref().copied());
            out += &format!("{id:?} {} {:?} {:?} touching {}", t.name, t.at, slide, t.touching);
            if let Some(o) = t.object.as_ref().filter(|_| self.rules.listening) {
                let m = &o.material;
                out += &format!(
                    " {:?} {:?} {:?} {:?} {:?} hidden {}",
                    o.position, o.rotation, o.scale, o.spin, m.color, t.hidden
                );
            }
            out += "\n";
        }
        out
    }
}
