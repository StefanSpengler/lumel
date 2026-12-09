//! One layer set every system reads. An object is in some layers (its
//! `layer` lines, else `default`; the property `layers`), and each system
//! that meets objects reads those same bits:
//!
//! - drawing: a camera's `hide` leaves its layers out (`render::Pane`);
//! - colliding: the walking player, walkers and physics bodies collide
//!   with a solid only when both sides' layers are in the other's
//!   `collides-with` (`collision::Filter`, symmetric by construction);
//! - touching: an object feels a touch only from layers in its
//!   `touched-by`, and `touch-reach` widens how far the touch counts;
//! - asking: rays, casts, overlaps and nearest keep only objects in a
//!   question's `layers` (`queries.rs`).
//!
//! Every default is what the engine always did: every object is in
//! `default`, collides with and is touched by `all`, and the walking player
//! ([`PLAYER`]) is in `default` and collides with `all`. Layer names are the
//! scene's (`scene_file::views`: at most 15 besides `default`); a name a
//! command or script gives that the scene doesn't have is an error.

use super::prop_table::first;
use super::props::{Effect, Now, Row, Setter};
use super::{Game, ObjectId, Thing};
use crate::collision::{Carry, Filter, Ground, Shape, Solids};
use crate::control::command::{ObjectValue, Value};
use crate::math::Vec3;
use crate::scene::{Layers, Object, ALL_LAYERS};
use crate::scene_file::views::{layer_bits, layer_names_of, mask_bits, unknown_layer};

/// The walking player: in the layer `default`, colliding with and touching
/// every layer (the player's own lines come with the player as an object).
pub const PLAYER: Filter = Filter::DEFAULT;

impl Thing {
    /// The layers it is in (none without a shape) and the layers it collides with.
    pub fn filter(&self) -> Filter {
        Filter { layers: self.object.as_ref().map_or(0, |o| o.layers), mask: self.collides }
    }
}

/// The text of a set of layers it is in: their names (`default` last), or `none`.
pub(super) fn layers_text(names: &[String], bits: Layers) -> String {
    match layer_names_of(names, bits) {
        list if list.is_empty() => "none".into(),
        list => list.join(" "),
    }
}

/// The text of a mask: `all`, `none` or its layers' names.
pub(super) fn mask_text(names: &[String], bits: Layers) -> String {
    match bits {
        ALL_LAYERS => "all".into(),
        bits => layers_text(names, bits),
    }
}

/// The bits a layer property's words mean among the scene's layer `names`,
/// or what is wrong (a name the scene has no layer for).
pub(super) fn bits_of(names: &[String], prop: ObjectValue, words: &str) -> Result<Layers, String> {
    let mask = prop != ObjectValue::Layers;
    let words: Vec<String> = words.split_whitespace().map(String::from).collect();
    let special = |w: &String| ["all", "none"].iter().any(|s| s.eq_ignore_ascii_case(w));
    let wrong = words.iter().find(|w| unknown_layer(names, w, mask) || (!mask && special(w)));
    if let Some(w) = wrong {
        let mut known: Vec<&str> = names.iter().map(String::as_str).collect();
        known.push("default");
        if mask {
            known.extend(["all", "none"]);
        }
        return Err(format!("{} has no layer '{w}' (use: {})", prop.name(), known.join(", ")));
    }
    Ok(if mask { mask_bits(names, &words) } else { layer_bits(names, &words) })
}

/// The property table's rows of `layers` to `push-out-speed`.
pub(super) fn row(p: ObjectValue) -> Row {
    let row = |get: fn(&Thing, &Now) -> Option<Value>, set: Setter| Row { effect: Effect::None, get, set, blend: None };
    match p {
        ObjectValue::Layers => {
            row(|t, now| t.object.as_ref().map(|o| Value::Name(layers_text(now.layers, o.layers))), Setter::Layers)
        }
        ObjectValue::CollidesWith => {
            row(|t, now| t.object.as_ref().map(|_| Value::Name(mask_text(now.layers, t.collides))), Setter::Layers)
        }
        ObjectValue::TouchedBy => {
            row(|t, now| t.object.as_ref().map(|_| Value::Name(mask_text(now.layers, t.touched_by))), Setter::Layers)
        }
        ObjectValue::TouchReach => row(
            |t, _| t.object.as_ref().map(|_| Value::numbers(&[t.touch_reach])),
            Setter::Thing(|t, v| t.touch_reach = first(v)),
        ),
        // A body's own limits; any object with a shape reads the defaults.
        ObjectValue::MaxSpeed => row(
            |t, _| t.object.as_ref().map(|_| Value::numbers(&[t.physics.unwrap_or_default().max_speed])),
            Setter::Thing(|t, v| t.physics.get_or_insert_with(Default::default).max_speed = first(v)),
        ),
        _ => row(
            |t, _| t.object.as_ref().map(|_| Value::numbers(&[t.physics.unwrap_or_default().push_out_speed])),
            Setter::Thing(|t, v| t.physics.get_or_insert_with(Default::default).push_out_speed = first(v)),
        ),
    }
}

/// The world as the walking player meets it: the solids whose layers and
/// mask meet the player's ([`PLAYER`]).
pub struct PlayerGround<'a>(pub &'a Game);

impl Ground for PlayerGround<'_> {
    fn solids(&self) -> &Solids {
        &self.0.solids
    }
    fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
        let thing = self.0.slots.get(slot as usize)?.thing.as_ref()?;
        if !PLAYER.meets(thing.filter()) {
            return None;
        }
        thing.shape(time)
    }
    fn object(&self, slot: u32) -> Option<&Object> {
        Ground::object(self.0, slot)
    }
    fn carry(&self, slot: u32, point: Vec3, from: f32, to: f32) -> Carry {
        self.0.carry_on(slot, point, from, to)
    }
}

impl Game {
    /// Sets `layers`, `collides-with` or `touched-by` of `id` from its words
    /// (layer names, `default`; masks also `all` and `none`), and what reads them.
    pub(super) fn set_layers(&mut self, id: ObjectId, prop: ObjectValue, words: &str) -> Result<(), String> {
        let (bits, time) = (bits_of(&self.scene.layers, prop, words)?, self.rules.time);
        let t = self.get_mut(id).ok_or("that object is gone")?;
        match prop {
            ObjectValue::Layers => match t.object.as_mut() {
                Some(o) => o.layers = bits,
                None => return Err(format!("'{}' has no shape, so it has no layers", t.name)),
            },
            ObjectValue::CollidesWith => t.collides = bits,
            _ => t.touched_by = bits,
        }
        let (filter, area) = (t.filter(), t.shape(time).map(|s| s.bounds()));
        self.physics_filter(id.index, filter, area);
        self.refresh(id.index);
        Ok(())
    }
}
