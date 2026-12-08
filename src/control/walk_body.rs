//! Walking for any object: a scene's `walker` line gives an object an
//! upright capsule body ([`WalkerPart`]: its height, radius, the highest
//! step it climbs, the steepest slope it walks and how hard it falls), and
//! [`WalkBody::step`] moves it one fixed step at the velocity a script
//! wants (`set(obj, "walk", vec)`), through the same collision step the
//! player walks with (`collision::Body::walk`: carried by what it stands
//! on, squeezed out, slid along walls, up steps, snapped to the ground).
//!
//! The engine adds no feel: the wanted velocity is used as it is (no speed
//! limit, no speeding up or slowing down, no jump). A game makes those in
//! its script from this one value, as it likes. Only the up and down is
//! the engine's: standing, the body sticks to the ground; in the air it
//! falls at `gravity`. The wanted velocity's own y is not used.
//!
//! The object's centre is the capsule's centre, so a box 1.8 tall with a
//! walker of height 1.8 stands with its bottom on the floor. Like the
//! player's camera, the object's place is the body's state: each step the
//! capsule is made where the object is, moved, and the object moved by as
//! much, so `set(obj, "at", ...)` simply puts a walker somewhere else.

use super::STEP;
use crate::collision::{Body, Capsule, Ground, Settings, Stepped, FALL_LIMIT};
use crate::math::Vec3;

/// A `walker` line: the body's size and how it falls. Lengths in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkerPart {
    pub height: f32,
    pub radius: f32,
    /// The highest ledge it walks up.
    pub step: f32,
    /// The steepest slope it walks on, degrees.
    pub slope: f32,
    /// Metres a second squared it falls with, off the ground.
    pub gravity: f32,
}

impl Default for WalkerPart {
    /// The player's own body (1.8 by 0.35, steps of 0.3, 45 degrees) with
    /// plain gravity a little above Earth's, which reads well at game scale.
    fn default() -> Self {
        WalkerPart { height: 1.8, radius: 0.35, step: 0.3, slope: 45.0, gravity: 20.0 }
    }
}

/// The words a walker line takes, each with its range (low, high, above low only).
const WORDS: [(&str, f32, f32, bool); 5] = [
    ("height", 0.0, 100.0, true),
    ("radius", 0.0, 50.0, true),
    ("step", 0.0, 10.0, false),
    ("slope", 0.0, 89.0, false),
    ("gravity", 0.0, 1000.0, false),
];

/// What is wrong with a line: kind, what, fix.
pub type Wrong = (&'static str, String, String);

impl WalkerPart {
    fn field(&mut self, i: usize) -> &mut f32 {
        [&mut self.height, &mut self.radius, &mut self.step, &mut self.slope, &mut self.gravity][i]
    }

    /// Reads the words after `walker`: any of `height H radius R step S
    /// slope DEGREES gravity G`, in any order, each at most once; the rest
    /// keep their defaults.
    pub fn read(words: &[&str]) -> Result<WalkerPart, Wrong> {
        let form = "walker [height H] [radius R] [step S] [slope DEGREES] [gravity G]";
        let syntax = |what: String| ("syntax", what, format!("write it like '{form}'"));
        let mut part = WalkerPart::default();
        let mut seen = [false; 5];
        for pair in words.chunks(2) {
            let [word, value] = pair else { return Err(syntax(format!("'{}' needs a number after it", pair[0]))) };
            let Some(i) = WORDS.iter().position(|w| w.0.eq_ignore_ascii_case(word)) else {
                return Err(syntax(format!("a walker has no '{word}'")));
            };
            if std::mem::replace(&mut seen[i], true) {
                return Err(("duplicate_property", format!("{word} is given twice"), format!("keep one {word}")));
            }
            let v = value.parse::<f32>().ok().filter(|v| v.is_finite());
            let v = v.ok_or_else(|| syntax(format!("'{value}' is not a number")))?;
            let (name, lo, hi, above) = WORDS[i];
            if v > hi || if above { v <= lo } else { v < lo } {
                let range = format!("{} {lo} to {hi}", if above { "above" } else { "from" });
                return Err(("out_of_range", format!("a walker's {name} is {v}"), format!("use a value {range}")));
            }
            *part.field(i) = v;
        }
        Ok(part)
    }

    /// The words after `walker` that read back to it: only those not at their default.
    pub fn text(&self) -> String {
        let (mut me, mut d) = (*self, WalkerPart::default());
        let mut out = Vec::new();
        for (i, w) in WORDS.iter().enumerate() {
            let v = *me.field(i);
            if v.to_bits() != d.field(i).to_bits() {
                out.push(format!("{} {v}", w.0));
            }
        }
        out.join(" ")
    }

    /// Its capsule with its centre at `centre`.
    pub fn capsule(&self, centre: Vec3) -> Capsule {
        Capsule::standing(centre - Vec3::new(0.0, self.height * 0.5, 0.0), self.radius, self.height)
    }

    /// What the collision step needs of it.
    pub fn settings(&self) -> Settings {
        Settings { step_height: self.step, walkable: super::walk::walkable(self.slope), probe: super::walking::PROBE }
    }
}

/// A walking object's body between steps, and what a script asked of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkBody {
    pub body: Body,
    /// The velocity a script wants, metres a second (only x and z count).
    pub wanted: Vec3,
    /// In the last step it moved less than half as far across as it wanted.
    pub blocked: bool,
}

impl WalkBody {
    /// A body standing still with its centre at `centre`.
    pub fn new(part: &WalkerPart, centre: Vec3) -> WalkBody {
        WalkBody { body: Body::new(part.capsule(centre)), wanted: Vec3::ZERO, blocked: false }
    }

    /// Whether it stood on something at the end of the last step.
    pub fn grounded(&self) -> bool {
        self.body.standing_on.is_some()
    }

    /// One fixed step from animation time `times.0` to `times.1` on
    /// `ground` (which must not hold the walker itself), starting with its
    /// centre at `centre`: where its centre ends, and what the step did.
    /// Below the fall limit it stays where it is.
    pub fn step(&mut self, part: &WalkerPart, centre: Vec3, ground: &dyn Ground, times: (f32, f32)) -> (Vec3, Stepped) {
        let here = part.capsule(centre);
        let was = self.body.capsule;
        // A millimetre is rounding (the centre goes through the object's place and back), not a move.
        let near = |p: Vec3, q: Vec3| (p - q).length() < 1e-3;
        if !(near(here.a, was.a) && near(here.b, was.b) && here.radius == was.radius) {
            // Put somewhere else since the last step (or resized): it starts there, afresh.
            (self.body.capsule, self.body.safe, self.body.standing_on) = (here, here, None);
        }
        if self.body.feet().y < FALL_LIMIT {
            return (centre, Stepped { fell: true, ..Stepped::default() });
        }
        let on = self.grounded();
        let rise = if on { 0.0 } else { self.body.velocity.y };
        let new_rise = if on { 0.0 } else { rise - part.gravity * STEP };
        let (wx, wz) = (self.wanted.x, self.wanted.z);
        let travel = Vec3::new(wx * STEP, (rise + new_rise) * 0.5 * STEP, wz * STEP);
        let start = self.body.capsule.a;
        let stepped = self.body.walk(travel, Vec3::new(wx, new_rise, wz), ground, times, &part.settings());
        let moved = self.body.capsule.a - start;
        let want = (wx * wx + wz * wz).sqrt() * STEP;
        let across = (moved.x * moved.x + moved.z * moved.z).sqrt();
        self.blocked = want > 1e-6 && across < 0.5 * want;
        (centre + moved, stepped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{reach, CollideAs, Shape, Solids};
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object, Scene};

    /// A floor (top at y = 0, slot 0) and boxes, every one solid.
    struct World {
        objects: Vec<Object>,
        solids: Solids,
    }

    impl World {
        fn new(boxes: &[(Vec3, Vec3)]) -> World {
            let mut s = Scene::default();
            let cube = s.add_mesh(Mesh::cube(1.0));
            let mut objects =
                vec![Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, -0.5, 0.0).scaled(100.0, 1.0, 100.0)];
            for (at, size) in boxes {
                objects.push(
                    Object::new(cube, Material::matte(Vec3::ONE)).at(at.x, at.y, at.z).scaled(size.x, size.y, size.z),
                );
            }
            let local = Mesh::cube(1.0).bounds().unwrap();
            let solids = Solids::new(objects.iter().enumerate().map(|(i, o)| (i as u32, reach(o, local))).collect());
            World { objects, solids }
        }
    }

    impl Ground for World {
        fn solids(&self) -> &Solids {
            &self.solids
        }
        fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
            let local = Mesh::cube(1.0).bounds().unwrap();
            self.objects.get(slot as usize).map(|o| Shape::of(o, local, CollideAs::Box, time))
        }
        fn object(&self, slot: u32) -> Option<&Object> {
            self.objects.get(slot as usize)
        }
    }

    /// Walks `steps` steps wanting `wanted` from `centre`; returns the centre and the body.
    fn walk(world: &World, part: &WalkerPart, centre: Vec3, wanted: Vec3, steps: u32) -> (Vec3, WalkBody) {
        let (mut c, mut b) = (centre, WalkBody::new(part, centre));
        b.wanted = wanted;
        for i in 0..steps {
            let t = i as f32 * STEP;
            c = b.step(part, c, world, (t, t + STEP)).0;
        }
        (c, b)
    }

    #[test]
    fn a_walker_falls_lands_and_walks_at_the_wanted_speed() {
        let world = World::new(&[]);
        let part = WalkerPart::default();
        let (c, b) = walk(&world, &part, Vec3::new(0.0, 3.0, 0.0), Vec3::ZERO, 120);
        assert!(b.grounded() && (c.y - 0.9).abs() < 0.01, "landed with its bottom on the floor: {c:?}");
        let mut b2 = b;
        b2.wanted = Vec3::new(3.0, 5.0, 0.0);
        let mut c2 = c;
        for i in 0..60 {
            let t = i as f32 * STEP;
            c2 = b2.step(&part, c2, &world, (t, t + STEP)).0;
        }
        assert!((c2.x - c.x - 3.0).abs() < 1e-3 && (c2.y - c.y).abs() < 1e-4, "3 m in 1 s, y unused: {c2:?}");
        assert!(!b2.blocked);
    }

    #[test]
    fn a_walker_climbs_its_step_and_is_blocked_by_a_wall() {
        let world = World::new(&[(Vec3::new(2.0, 0.1, 0.0), Vec3::new(1.0, 0.2, 4.0))]);
        let part = WalkerPart::default();
        let start = Vec3::new(0.0, 0.9 + 0.001, 0.0);
        let (c, _) = walk(&world, &part, start, Vec3::new(2.0, 0.0, 0.0), 60);
        assert!(c.x > 1.8 && (c.y - 1.1).abs() < 0.02, "up the 0.2 m step: {c:?}");
        let low = WalkerPart { step: 0.1, ..part };
        let (c, b) = walk(&world, &low, start, Vec3::new(2.0, 0.0, 0.0), 60);
        // Its round bottom rests on the step's edge 0.2 up: sqrt(0.35^2 - 0.15^2) = 0.316 short of the face.
        assert!((c.x - (1.5 - 0.316)).abs() < 0.01 && b.blocked, "its own step is too low: {c:?}");
    }

    #[test]
    fn walking_on_from_where_the_last_step_left_it_stays_grounded() {
        // The centre a step hands back is the next step's start; rounding must not read as a teleport.
        let world = World::new(&[]);
        let part = WalkerPart { height: 1.73, radius: 0.31, ..WalkerPart::default() };
        let (mut c, mut b) = walk(&world, &part, Vec3::new(0.123, 3.0, 0.456), Vec3::ZERO, 120);
        b.wanted = Vec3::new(2.3, 0.0, -1.7);
        let mut off = 0;
        for i in 0..600 {
            let t = i as f32 * STEP;
            c = b.step(&part, c, &world, (t, t + STEP)).0;
            off += !b.grounded() as u32;
        }
        assert_eq!(off, 0, "grounded every step: {c:?}");
    }

    #[test]
    fn sizes_are_per_walker() {
        // A gap 1.2 m high under a beam: a short walker passes, a tall one is stopped.
        let world = World::new(&[(Vec3::new(3.0, 1.7, 0.0), Vec3::new(1.0, 1.0, 4.0))]);
        let short = WalkerPart { height: 1.0, radius: 0.3, ..WalkerPart::default() };
        let (c, _) = walk(&world, &short, Vec3::new(0.0, 0.501, 0.0), Vec3::new(3.0, 0.0, 0.0), 120);
        assert!(c.x > 5.0, "under the beam: {c:?}");
        let tall = WalkerPart::default();
        let (c, b) = walk(&world, &tall, Vec3::new(0.0, 0.901, 0.0), Vec3::new(3.0, 0.0, 0.0), 120);
        assert!(c.x < 2.5 && b.blocked, "stopped by the beam: {c:?}");
    }

    #[test]
    fn the_walker_line_reads_and_writes_back() {
        assert_eq!(WalkerPart::read(&[]), Ok(WalkerPart::default()));
        let part = WalkerPart::read(&["radius", "0.5", "GRAVITY", "9.81", "height", "2"]).unwrap();
        assert_eq!((part.radius, part.gravity, part.height, part.step), (0.5, 9.81, 2.0, 0.3));
        assert_eq!(part.text(), "height 2 radius 0.5 gravity 9.81");
        let words: Vec<&str> = part.text().leak().split(' ').collect();
        assert_eq!(WalkerPart::read(&words), Ok(part));
        assert_eq!(WalkerPart::default().text(), "");
        assert_eq!(WalkerPart::read(&["height"]).unwrap_err().0, "syntax");
        assert_eq!(WalkerPart::read(&["speed", "3"]).unwrap_err().0, "syntax");
        assert_eq!(WalkerPart::read(&["radius", "0"]).unwrap_err().0, "out_of_range");
        assert_eq!(WalkerPart::read(&["slope", "90"]).unwrap_err().0, "out_of_range");
        assert_eq!(WalkerPart::read(&["step", "1", "step", "2"]).unwrap_err().0, "duplicate_property");
    }
}
