//! The game's side of walkers (`control::walk_body` does the walking): every
//! object with a `walker` line (and every copy of one) gets a body, and the
//! step moves them all once, in slot order, after the rules and before the
//! physics bodies (`step.rs`), so a script's `walk` set in this step's
//! handlers moves its walker this step.
//!
//! A walker is solid to the walking player and to every other walker: its
//! object's shape (as its `solid` line says) is kept among the solids
//! (`Solids::add`, by slot) at its place after each move, never in the
//! still tree. Each walker meets everything but itself, and a walker later
//! in slot order meets earlier ones where they went this step. Walkers
//! can't walk into the walking player either: its body's box counts as a
//! solid for them (the player itself is pushed out of a walker that moved
//! into it, as from any solid). Carrying works for every walker as for the
//! player: what it stands on carries it (`Game::carry_on`). Each pair
//! collides only if their layers and masks meet (`layers.rs`).
//!
//! Each move is drawn as a one-step slide from where the step began to
//! where it ended, as physics bodies are, so a frame between two steps
//! shows the walker in between. A walker that falls below the world's
//! fall limit stays there. A world without walker lines has none of this
//! (`Game::walkers` is `None`).

use super::walk_ahead::{Ahead, Moved, Start};
use super::{Game, ObjectId};
use crate::collision::{Carry, Filter, Ground, Obb, Shape, Solids};
use crate::control::walk_body::{WalkBody, WalkerPart};
use crate::control::{Mode, Player, STEP};
use crate::math::Vec3;
use crate::scene::{Object, Slide};

/// The slot the walking player's box has among the solids walkers meet.
pub(super) const PLAYER_SLOT: u32 = u32::MAX - 1;

/// The world's walkers.
pub(super) struct Walkers {
    /// Each different walker line once; an object's `walker` is its index + 1.
    kinds: Vec<WalkerPart>,
    /// Every walker in the world and its body, by slot.
    list: Vec<(u32, WalkBody)>,
    /// The animation time of the last walkers' step.
    last: Option<f32>,
    /// The walking player's box in this step, if it walks.
    player: Option<Shape>,
    /// The walkers that moved so far in this step (`walk_ahead.rs`).
    moved: Moved,
    /// Work steps out ahead on every core (off: one by one only, for the tests that compare).
    pub(super) ahead: bool,
    /// Steps worked out ahead and kept, and worked out again one by one, so far.
    pub(super) kept: u64,
    pub(super) redone: u64,
}

/// A walker's values as the property table reads them.
#[derive(Clone, Copy, Debug)]
pub struct WalkNow<'a> {
    pub wanted: Vec3,
    pub grounded: bool,
    /// The name of what it stands on.
    pub ground: Option<&'a str>,
    pub blocked: bool,
}

/// The kinds of walker lines (each once) and each object's walker number
/// (0: none; else its kind's index + 1), from each object's line.
pub(super) fn kinds(lines: &[Option<WalkerPart>]) -> (Vec<WalkerPart>, Vec<u16>) {
    let mut kinds: Vec<WalkerPart> = Vec::new();
    let numbers = lines
        .iter()
        .map(|line| {
            let Some(part) = line else { return 0 };
            let i = kinds.iter().position(|k| k == part).unwrap_or_else(|| {
                kinds.push(*part);
                kinds.len() - 1
            });
            i as u16 + 1
        })
        .collect();
    (kinds, numbers)
}

/// The world as one walker meets it: every solid but itself, and the
/// player, each only if their layers and masks meet its own (`filter`).
struct Others<'a> {
    game: &'a Game,
    me: u32,
    player: Option<Shape>,
    filter: Filter,
}

impl Ground for Others<'_> {
    fn solids(&self) -> &Solids {
        &self.game.solids
    }
    fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
        match slot {
            PLAYER_SLOT => self.player.filter(|_| self.filter.meets(super::layers::PLAYER)),
            s if s == self.me => None,
            s => {
                let other = self.game.slots.get(s as usize)?.thing.as_ref()?;
                self.filter.meets(other.filter()).then(|| Ground::shape(self.game, s, time)).flatten()
            }
        }
    }
    fn object(&self, slot: u32) -> Option<&Object> {
        Ground::object(self.game, slot)
    }
    fn carry(&self, slot: u32, point: Vec3, from: f32, to: f32) -> Carry {
        self.game.carry_on(slot, point, from, to)
    }
}

/// The walking player's body as a box lined up with the world.
fn player_box(player: &Player) -> Shape {
    let b = player.body().bounds();
    let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    Shape::Box(Obb { center: b.center(), axes, half: b.size() * 0.5 })
}

/// Puts `o` on a one-step slide from `from` (at time `since`) to `to` (at `now`).
pub(super) fn place(o: &mut Object, from: Vec3, to: Vec3, since: f32, now: f32) {
    o.position = from;
    let seconds = (now - since).max(f32::MIN_POSITIVE);
    let slide = Slide { to, seconds, repeat: false, done: 0.0, since: Some(since), turn: None };
    match &mut o.slide {
        Some(s) => **s = slide,
        None => o.slide = Some(Box::new(slide)),
    }
}

/// Fewer walkers than this step one by one only; more are worked out ahead on every core.
const AHEAD_FROM: usize = 64;
/// Walkers a task works out ahead.
const AHEAD_CHUNK: usize = 32;

impl Game {
    /// Gives the world its walker kinds and a body to every walker in it.
    pub(super) fn start_walkers(&mut self, kinds: Vec<WalkerPart>) {
        if kinds.is_empty() {
            return;
        }
        let moved = Moved::default();
        let w = Walkers { kinds, list: Vec::new(), last: None, player: None, moved, ahead: true, kept: 0, redone: 0 };
        self.walkers = Some(Box::new(w));
        for slot in 0..self.slots.len() as u32 {
            self.walker_spawned(slot);
        }
    }

    /// The walker kind of the live, non-template object in `slot`, and where its centre is now.
    fn walker_at(&self, slot: u32) -> Option<(WalkerPart, Vec3)> {
        let t = self.slots.get(slot as usize)?.thing.as_ref().filter(|t| t.walker > 0 && !t.template)?;
        let part = *self.walkers.as_ref()?.kinds.get(t.walker as usize - 1)?;
        Some((part, t.object.as_ref()?.position_at(self.rules.time)))
    }

    /// A new object in `slot`: a walker gets a body, standing where it is.
    pub(super) fn walker_spawned(&mut self, slot: u32) {
        let Some((part, centre)) = self.walker_at(slot) else { return };
        let w = self.walkers.as_mut().expect("walker_at found the walkers");
        match w.list.binary_search_by_key(&slot, |(s, _)| *s) {
            Ok(i) => w.list[i].1 = WalkBody::new(&part, centre),
            Err(i) => w.list.insert(i, (slot, WalkBody::new(&part, centre))),
        }
        self.walker_moved(slot);
    }

    /// The object in `slot` is gone: so is its body.
    pub(super) fn walker_removed(&mut self, slot: u32) {
        if let Some(w) = self.walkers.as_mut() {
            if let Ok(i) = w.list.binary_search_by_key(&slot, |(s, _)| *s) {
                w.list.remove(i);
            }
        }
    }

    /// The walker in `slot` moved (its step, or a command): its solid box is where it is now.
    pub(super) fn walker_moved(&mut self, slot: u32) {
        if self.walker_at(slot).is_none() {
            return;
        }
        let t = self.slots[slot as usize].thing.as_ref().expect("a live walker");
        if let Some(shape) = t.shape(f32::INFINITY) {
            self.solids.add(slot, shape.bounds());
        }
    }

    /// The walker in `slot`'s values now, if it is one.
    pub(super) fn walk_now(&self, slot: u32) -> Option<WalkNow<'_>> {
        let w = self.walkers.as_ref()?;
        let (_, b) = w.list.get(w.list.binary_search_by_key(&slot, |(s, _)| *s).ok()?)?;
        let ground = b.body.standing_on.and_then(|s| self.slot_name(s));
        Some(WalkNow { wanted: b.wanted, grounded: b.grounded(), ground, blocked: b.blocked })
    }

    /// What the walker `id` stands on, if it is a walker (`None` inside: nothing).
    pub fn walker_ground(&self, id: ObjectId) -> Result<Option<ObjectId>, String> {
        let t = self.get(id).ok_or("that object is gone")?;
        let w = self
            .walkers
            .as_ref()
            .and_then(|w| w.list.binary_search_by_key(&id.index, |(s, _)| *s).ok().map(|i| &w.list[i].1));
        let Some(b) = w else {
            return Err(format!("'{}' is not a walker (give it a walker line), so it has no ground", t.name));
        };
        Ok(b.body.standing_on.filter(|&s| s != PLAYER_SLOT).and_then(|s| {
            let slot = self.slots.get(s as usize)?;
            slot.thing.as_ref().map(|_| ObjectId { index: s, generation: slot.generation })
        }))
    }

    /// Sets the velocity the walker in `slot` wants (nothing if it is none).
    pub(super) fn set_walk(&mut self, slot: u32, wanted: Vec3) {
        if let Some(w) = self.walkers.as_mut() {
            if let Ok(i) = w.list.binary_search_by_key(&slot, |(s, _)| *s) {
                w.list[i].1.wanted = wanted;
            }
        }
    }

    /// Every walker's step at animation time `time`, in slot order (see the module doc).
    pub(super) fn step_walkers(&mut self, player: &Player, time: f32) {
        let Some(mut w) = self.walkers.take() else { return };
        let since = w.last.unwrap_or(time - STEP);
        w.player = (player.mode == Mode::Walk).then(|| player_box(player));
        if let Some(b) = w.player {
            self.solids.add(PLAYER_SLOT, b.bounds());
        }
        let mut ahead = self.walk_ahead(&w, (since, time));
        w.moved.clear();
        for i in 0..w.list.len() {
            let (slot, mut body) = w.list[i];
            let Some(t) = self.slots[slot as usize].thing.as_ref() else { continue };
            let (Some(o), Some(part)) = (t.object.as_ref(), w.kinds.get(t.walker as usize - 1)) else { continue };
            // Worked out ahead, kept if nothing it could meet moved before it (`walk_ahead.rs`).
            let guess = ahead.get_mut(i).and_then(Option::take).filter(|a| w.moved.keeps(&a.reach, a.on));
            let (before, after) = match guess {
                Some(a) => {
                    w.kept += 1;
                    w.list[i].1 = a.body;
                    let t = self.slots[slot as usize].thing.as_mut().expect("checked above");
                    place(t.object.as_mut().expect("checked above"), a.centre, a.to, since, time);
                    (a.before, a.after)
                }
                None => {
                    w.redone += u64::from(!ahead.is_empty());
                    let centre = o.position_at(time);
                    let before = t.shape(time);
                    let others = Others { game: self, me: slot, player: w.player, filter: t.filter() };
                    let (to, _) = body.step(part, centre, &others, (since, time));
                    w.list[i].1 = body;
                    let t = self.slots[slot as usize].thing.as_mut().expect("checked above");
                    place(t.object.as_mut().expect("checked above"), centre, to, since, time);
                    (before, self.slots[slot as usize].thing.as_ref().and_then(|t| t.shape(time)))
                }
            };
            self.shift(slot);
            self.refresh(slot);
            self.query_changed(slot);
            let was = self.solids.added(slot);
            if let Some(shape) = after {
                self.solids.add(slot, shape.bounds());
            }
            // Its shape moved, or only the box it is found by (a later step
            // finds it by that box, which the guesses ahead didn't know).
            let found = self.solids.added(slot);
            if before != after || was != found {
                let shapes = [before, after].into_iter().flatten().map(|s| s.bounds());
                w.moved.add(slot, shapes.chain([was, found].into_iter().flatten()));
            }
        }
        w.last = Some(time);
        self.walkers = Some(w);
    }

    /// Every walker's step worked out on every core from the step's start
    /// (`walk_ahead.rs`), by place in the list; none for a few walkers.
    fn walk_ahead(&self, w: &Walkers, times: (f32, f32)) -> Vec<Option<Ahead>> {
        let threads = crate::render::parallel::default_threads();
        if w.list.len() < AHEAD_FROM || threads < 2 || !w.ahead {
            return Vec::new();
        }
        let start = Start {
            slots: &self.slots,
            solids: &self.solids,
            physics: self.physics.as_deref(),
            player: w.player,
            kinds: &w.kinds,
            times,
        };
        let chunks: Vec<&[(u32, WalkBody)]> = w.list.chunks(AHEAD_CHUNK).collect();
        let work = |c: &[(u32, WalkBody)]| c.iter().map(|&(slot, body)| start.step(slot, body)).collect::<Vec<_>>();
        crate::render::parallel::run_each(chunks, threads, work).into_iter().flatten().collect()
    }

    /// Every walker now, by slot: its ID, its object's centre and its body (for checks and traces).
    pub fn walkers(&self) -> Vec<(ObjectId, Vec3, WalkBody)> {
        let Some(w) = &self.walkers else { return Vec::new() };
        w.list
            .iter()
            .filter_map(|&(slot, body)| {
                let s = &self.slots[slot as usize];
                let at = s.thing.as_ref()?.object.as_ref()?.position_at(self.rules.time);
                Some((ObjectId { index: slot, generation: s.generation }, at, body))
            })
            .collect()
    }
}
