//! The game state a replay checks after every step, walked once in a fixed
//! order: the player (eyes, turn, clock, walking body), the render toggles,
//! the world's step count, score and scene, the live camera, every object in
//! slot order (where it is, turned, sized, hidden, touched, its physics
//! velocity) and the scripts' named values. Looks (materials, lights, sky)
//! are left to pictures: a replay check compares those separately.
//!
//! One walk feeds both a [`StateHash`] (cheap, every step, also in the
//! window) and [`Fields`] (named text, `player.position 0 1.6 4`, for saying
//! which fields changed). Numbers are hashed as their exact bits and written
//! as the shortest text that reads back to the same bits.

use super::Game;
use crate::control::Player;
use crate::render::RenderSettings;

/// Something [`Game::visit_state`] tells each field to.
pub trait StateSink {
    /// The fields that follow belong to this owner (`player`, an object's name...).
    fn owner(&mut self, name: &str);
    fn num(&mut self, field: &str, value: &[f32]);
    fn text(&mut self, field: &str, value: &str);
}

/// A 64-bit hash of the state, word by word (FNV-1a's prime on whole words).
pub struct StateHash(u64);

const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

impl Default for StateHash {
    fn default() -> Self {
        StateHash(OFFSET)
    }
}

impl StateHash {
    fn word(&mut self, w: u32) {
        self.0 = (self.0 ^ w as u64).wrapping_mul(PRIME);
    }

    fn bytes(&mut self, b: &[u8]) {
        self.word(b.len() as u32);
        for chunk in b.chunks(4) {
            let mut w = [0u8; 4];
            w[..chunk.len()].copy_from_slice(chunk);
            self.word(u32::from_le_bytes(w));
        }
    }

    /// The hash folded to the 32 bits a recording keeps per step.
    pub fn short(&self) -> u32 {
        (self.0 ^ (self.0 >> 32)) as u32
    }
}

impl StateSink for StateHash {
    fn owner(&mut self, name: &str) {
        self.bytes(name.as_bytes());
    }
    fn num(&mut self, _: &str, value: &[f32]) {
        for v in value {
            self.word(v.to_bits());
        }
    }
    fn text(&mut self, _: &str, value: &str) {
        self.bytes(value.as_bytes());
    }
}

/// The state as named fields in walk order: (`owner.field`, value text).
/// A name two objects share gets ` (2)`, ` (3)`... so each key is one field.
#[derive(Default)]
pub struct Fields {
    pub list: Vec<(String, String)>,
    owner: String,
    /// How many times each key came (only looked up, never walked: the order stays the walk's).
    seen: std::collections::HashMap<String, u32>,
}

impl Fields {
    fn push(&mut self, field: &str, value: String) {
        let base = format!("{}.{field}", self.owner);
        let n = self.seen.entry(base.clone()).or_insert(0);
        *n += 1;
        let key = if *n == 1 { base } else { format!("{base} ({n})") };
        self.list.push((key, value));
    }
}

impl StateSink for Fields {
    fn owner(&mut self, name: &str) {
        self.owner = name.to_string();
    }
    fn num(&mut self, field: &str, value: &[f32]) {
        let words: Vec<String> = value.iter().map(|v| v.to_string()).collect();
        self.push(field, words.join(" "));
    }
    fn text(&mut self, field: &str, value: &str) {
        self.push(field, value.to_string());
    }
}

fn xyz(v: crate::math::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

impl Game {
    /// Walks the state (see the module doc) into `sink`, always in the same order.
    pub fn visit_state(&self, player: &Player, settings: &RenderSettings, sink: &mut dyn StateSink) {
        sink.owner("player");
        let c = &player.camera;
        sink.num("position", &xyz(c.position));
        sink.num("turn", &[c.yaw, c.pitch]);
        sink.num("time", &[player.time()]);
        sink.text("mode", if player.paused { "paused" } else { player.mode.name() });
        if player.mode == crate::control::Mode::Walk {
            let w = &player.walker;
            sink.num("velocity", &xyz(w.motion.velocity));
            let on = w.standing_on.and_then(|s| self.slot_name(s)).unwrap_or("-");
            sink.text("ground", if w.on_ground { on } else { "air" });
        }
        sink.owner("settings");
        let s = settings;
        sink.text("view", &format!("{} {} {} {}", s.view.name(), s.shadows, s.antialias, s.boxes));
        sink.owner("world");
        sink.num("steps", &[self.steps as f32]);
        sink.num("score", &[self.score as f32]);
        sink.text("scene", &self.scene_name());
        if let Some(cameras) = self.cameras() {
            sink.owner("camera");
            sink.text("live", &cameras.live().name);
            sink.num("position", &xyz(cameras.now.camera().position));
        }
        for (_, t) in self.things() {
            sink.owner(&t.name);
            match &t.object {
                Some(o) => {
                    sink.num("position", &xyz(o.position));
                    sink.num("rotation", &xyz(o.rotation));
                    sink.num("scale", &xyz(o.scale));
                }
                None => sink.num("position", &xyz(t.at)),
            }
            if t.hidden || t.touching {
                sink.text(
                    "flags",
                    if t.hidden && t.touching {
                        "hidden touching"
                    } else if t.hidden {
                        "hidden"
                    } else {
                        "touching"
                    },
                );
            }
        }
        if self.physics.is_some() {
            for (_, name, _, state) in self.bodies() {
                sink.owner(name);
                sink.num("velocity", &xyz(state.velocity));
            }
        }
        if !self.values.is_empty() {
            sink.owner("value");
            for (name, text) in self.value_texts() {
                sink.text(&name, &text);
            }
        }
    }

    /// The state's 32-bit hash, as a recording keeps it for each step.
    pub fn state_hash(&self, player: &Player, settings: &RenderSettings) -> u32 {
        let mut h = StateHash::default();
        self.visit_state(player, settings, &mut h);
        h.short()
    }

    /// The state as named fields (see [`Fields`]).
    pub fn state_fields(&self, player: &Player, settings: &RenderSettings) -> Vec<(String, String)> {
        let mut f = Fields::default();
        self.visit_state(player, settings, &mut f);
        f.list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{Input, Key};
    use std::path::Path;

    fn world() -> (Game, Player) {
        let text = "lumel scene 1\nstart 0 1.6 6 0 0\nobject coin\n  shape box\n  at 0 1 0\n  collectible\n\
                    object coin\n  shape box\n  at 2 1 0\n";
        let file = crate::scene_file::parse(text).0;
        let game = Game::from_scene_file(&file, Path::new(".")).unwrap();
        (game, Player::new(file.start_camera(), 0.0, false))
    }

    #[test]
    fn the_same_steps_give_the_same_hash_and_a_moved_eye_another() {
        let (mut a, mut pa) = world();
        let (mut b, mut pb) = world();
        let mut s = RenderSettings::default();
        for _ in 0..30 {
            crate::game::advance(&mut pa, &mut a, &Input::default().hold(Key::W), &mut s);
            crate::game::advance(&mut pb, &mut b, &Input::default().hold(Key::W), &mut s);
        }
        assert_eq!(a.state_hash(&pa, &s), b.state_hash(&pb, &s));
        pb.camera.position.x += f32::EPSILON;
        assert_ne!(a.state_hash(&pa, &s), b.state_hash(&pb, &s), "one bit of one number");
    }

    #[test]
    fn fields_name_each_value_and_a_shared_name_twice() {
        let (game, player) = world();
        let fields = game.state_fields(&player, &RenderSettings::default());
        let get = |k: &str| fields.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("player.position"), Some("0 1.6 6"));
        assert_eq!(get("coin.position"), Some("0 1 0"));
        assert_eq!(get("coin.position (2)"), Some("2 1 0"));
        assert_eq!(get("world.score"), Some("0"));
    }
}
