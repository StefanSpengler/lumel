//! The names a script may use, from the game's own tables, so there is one
//! list: object properties are [`ObjectValue`] (the table `set object`,
//! `inspect` and `expect object` read), the scene's own properties
//! (`get_scene`, `set_scene`) are [`SceneValue`], cameras' (`get_camera`,
//! `set_camera`) are [`CameraValue`], events are [`EVENTS`] (what the
//! world sends, `EventKind::name` names each), eases are [`Ease`] and keys
//! are `bind` lines' [`Button`] names, player settings are [`SETTINGS`] and
//! sound buses `audio::Bus`'s names. `lumel check` and `lumel help script`
//! read [`SCHEMA`]; the running game's host (`script_host.rs`) turns values
//! between the two worlds with [`script_type`].
//!
//! Property names are the scene file's words; a script may write `_` for
//! `-` (`obj.see_through`), since a field name can't hold a dash.

use crate::control::bind::Button;
use crate::control::command::{CameraValue, Command, Ease, ObjectValue, SceneValue, Shape};
use crate::script::host::{Param, Property, Schema, Type};

/// Every event the world sends a handler, and what it hands over, in help
/// order. Object events hand the object they are about first, then the one
/// that caused them (nil when the player did, or nothing did).
pub const EVENTS: [(&str, &[(&str, Type)]); 19] = [
    ("start", &[]),
    ("step", &[]),
    ("timer", &[("name", Type::Text)]),
    ("touched", &[("object", OBJ), ("other", OBJ)]),
    ("left", &[("object", OBJ), ("other", OBJ)]),
    ("collected", &[("object", OBJ), ("other", OBJ)]),
    ("spawned", &[("object", OBJ), ("other", OBJ)]),
    ("destroyed", &[("object", OBJ), ("other", OBJ)]),
    ("finished", &[("object", OBJ), ("property", Type::Text)]),
    // Not `impulse`: that is a built-in, and a handler copied from the help must check.
    ("hit", &[("object", OBJ), ("other", OBJ), ("strength", Type::Number)]),
    ("leaving", &[("to", Type::Text)]),
    ("scene_loaded", &[("from", Type::Text)]),
    ("save_loaded", &[("version", Type::Number)]),
    ("respawned", &[("why", Type::Text)]),
    ("track_finished", &[("track", Type::Text)]),
    ("clip_finished", &[("object", OBJ), ("clip", Type::Text)]),
    ("scene_finished", &[("property", Type::Text)]),
    ("ui", &[("what", Type::Text), ("path", Type::Text), ("data", Type::Any)]),
    ("value_changed", &[("name", Type::Text), ("text", Type::Text), ("path", Type::Text)]),
];

/// The player settings `get_setting` and `set_setting` take: name, script
/// type and meaning, in help order. Whoever steps the game keeps them
/// (`ui_run::Session`: the UI's text size and scale, the mouse, the
/// renderer's settings); the game sees them through `outside.rs`. The
/// window's (window_size, fullscreen, vsync, antialias) are scene values
/// (`get_scene`/`set_scene`): one place each.
pub const SETTINGS: [(&str, Type, &str); 6] = [
    ("text_size", Type::Number, "the UI's text size in percent, 100 to 200 (the UI action text-size)"),
    ("ui_scale", Type::Number, "every UI screen's size in percent, 50 to 300 (ui-scale)"),
    ("sensitivity", Type::Number, "degrees the view turns per mouse count, above 0 up to 100 (sensitivity)"),
    ("invert_y", Type::Bool, "the mouse's up and down swapped (invert-y)"),
    ("shadows", Type::Bool, "shadows drawn"),
    ("cursor", Type::Text, "locked (hidden, every move turns the view) or free (the scene's cursor line)"),
];

const OBJ: Type = Type::Object;

/// What each event means, for `lumel help script` (same order as [`EVENTS`]).
pub const EVENT_MEANINGS: [&str; 19] = [
    "the scene began (its first step)",
    "every step, 60 a second, before timers (only sent when a script handles it)",
    "a scene timer fired",
    "the player came into the object's box",
    "the player left the object's box",
    "the player collected it (it goes at the end of the step)",
    "it was just made (other: the spawner or script that made it)",
    "it goes at the end of this step (other: who destroyed it)",
    "a blend or track of one of its properties ended",
    "two objects started touching (physics; sent to both; strength: the impact's impulse, newton seconds)",
    "this scene is about to go: the scene `to` replaces it at the end of this step (save here)",
    "this scene was loaded by a switch from the scene `from` (after start)",
    "a save of this version was loaded (after scene_loaded; upgrade old values here)",
    "the player went back to its start (set player start moves it): why is \"killed\" (sent in the step after \
     the kill) or \"fell\" (below player-fall-limit)",
    "a track (an object's, the scene's or a camera's) played to its end (a camera's: next step)",
    "a clip that doesn't loop reached its end (heard at the next step's start)",
    "a blend of a scene property (set_scene with seconds) ended",
    "the UI did something: what is pressed, click, right-click, enter, leave, drag, drop, change, submit, \
     show, hide or focus; path the element (or screen); data a field's text, a drag's vec(dx, dy, 0), else nil",
    "a text field changed the named value it edits (heard at the next step's start)",
];

/// The game's names, for the static check.
pub struct WorldSchema;

/// The one schema: what `lumel check FILE.script` and the running game use.
pub const SCHEMA: WorldSchema = WorldSchema;

/// The property a script name means (`see_through` is `see-through`).
pub fn property_of(name: &str) -> Option<ObjectValue> {
    let p = ObjectValue::from_name(name).or_else(|| ObjectValue::from_name(&name.replace('_', "-")))?;
    // Exact case, as scripts compare names.
    (p.name() == name || script_name(p) == name).then_some(p)
}

/// A property's name as a script writes it (no dashes).
pub fn script_name(p: ObjectValue) -> &'static str {
    match p {
        ObjectValue::SeeThrough => "see_through",
        ObjectValue::LightColor => "light_color",
        ObjectValue::LightShadows => "light_shadows",
        ObjectValue::ShadowOpacity => "shadow_opacity",
        p => crate::control::object_value::particle_script_name(p)
            .or_else(|| crate::control::object_value::material_script_name(p))
            .or_else(|| crate::control::object_value::collide_script_name(p))
            .unwrap_or(p.name()),
    }
}

/// The script type a property's values have.
pub fn script_type(p: ObjectValue) -> Type {
    match (p, p.shape()) {
        (ObjectValue::Parent | ObjectValue::Ground, _) => Type::Object,
        (_, Shape::Name { .. } | Shape::Word(_)) => Type::Text,
        (_, Shape::Switch) => Type::Bool,
        (_, Shape::Numbers { count: 1, .. }) => Type::Number,
        (_, Shape::Numbers { count: 3, .. }) => Type::Vec,
        _ => Type::List,
    }
}

/// The scene property a script name means (`sun_angle`, or as the file writes it), exact case.
pub fn scene_property_of(name: &str) -> Option<SceneValue> {
    SceneValue::ALL.into_iter().find(|p| p.name() == name || p.script_name() == name)
}

/// The script type a scene property's values have.
pub fn scene_script_type(p: SceneValue) -> Type {
    match p.count() {
        0 if matches!(p.shape(), Shape::Word(_)) => Type::Text,
        0 => Type::Bool,
        1 => Type::Number,
        3 => Type::Vec,
        _ => Type::List,
    }
}

/// The camera property a script name means (`smooth_turn`, or as the file writes it), exact case.
pub fn camera_property_of(name: &str) -> Option<CameraValue> {
    CameraValue::ALL.into_iter().find(|p| p.name() == name || camera_script_name(*p) == name)
}

/// A camera property's name as a script writes it (no dashes).
pub fn camera_script_name(p: CameraValue) -> String {
    p.name().replace('-', "_")
}

/// The script type a camera property's values have.
pub fn camera_script_type(p: CameraValue) -> Type {
    match p.shape() {
        Shape::Name { .. } | Shape::Word(_) => Type::Text,
        Shape::Switch => Type::Bool,
        Shape::Numbers { count: 1, .. } => Type::Number,
        Shape::Numbers { count: 3, .. } => Type::Vec,
        Shape::Numbers { .. } => Type::List,
    }
}

impl Schema for WorldSchema {
    fn property(&self, name: &str) -> Option<Property> {
        property_of(name).map(|p| Property { ty: script_type(p), writable: p.settable() })
    }
    fn properties(&self) -> Vec<&str> {
        ObjectValue::ALL.iter().map(|&p| script_name(p)).collect()
    }
    fn scene_property(&self, name: &str) -> Option<Property> {
        scene_property_of(name).map(|p| Property { ty: scene_script_type(p), writable: true })
    }
    fn scene_properties(&self) -> Vec<String> {
        SceneValue::ALL.iter().map(|p| p.script_name()).collect()
    }
    fn camera_property(&self, name: &str) -> Option<Property> {
        camera_property_of(name).map(|p| Property { ty: camera_script_type(p), writable: true })
    }
    fn camera_properties(&self) -> Vec<String> {
        CameraValue::ALL.iter().map(|&p| camera_script_name(p)).collect()
    }
    fn event(&self, name: &str) -> Option<Vec<Param<'_>>> {
        let (_, params) = EVENTS.iter().find(|e| e.0 == name)?;
        Some(params.iter().map(|&(name, ty)| Param { name, ty }).collect())
    }
    fn events(&self) -> Vec<&str> {
        EVENTS.iter().map(|e| e.0).collect()
    }
    fn eases(&self) -> Vec<&str> {
        Ease::ALL.iter().map(|e| e.name()).collect()
    }
    fn inputs(&self) -> Vec<&str> {
        Button::all().map(Button::name).filter(|n| !n.is_empty()).collect()
    }
    fn taken_values(&self) -> Vec<&str> {
        // The score is the world's own value that set_value writes (`script_host.rs`).
        crate::ui::VALUES.into_iter().filter(|v| *v != "score").collect()
    }
    fn command(&self, line: &str) -> Result<(), (String, String)> {
        Command::parse_line(line).map(|_| ()).map_err(|(_, what, fix)| (what, fix))
    }
    fn setting(&self, name: &str) -> Option<Property> {
        SETTINGS.iter().find(|s| s.0 == name).map(|s| Property { ty: s.1, writable: true })
    }
    fn settings(&self) -> Vec<&str> {
        SETTINGS.iter().map(|s| s.0).collect()
    }
    fn buses(&self) -> Vec<&str> {
        crate::audio::Bus::ALL.iter().map(|b| b.name()).collect()
    }
    fn ui_property(&self, name: &str) -> bool {
        crate::script::host::UI_PROPS.iter().any(|p| p.name == name)
            || crate::ui::live::settable(&name.replace('_', "-"))
    }
    fn ui_action(&self, words: &str) -> Result<(), (String, String)> {
        let words: Vec<&str> = words.split_whitespace().collect();
        crate::ui::read_action(&words).map(|_| ()).map_err(|(_, what, fix)| (what, fix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::EventKind;

    #[test]
    fn every_event_the_world_sends_is_in_the_list_and_back() {
        let kinds = [
            EventKind::Start,
            EventKind::Step,
            EventKind::Timer("t".into()),
            EventKind::Touched,
            EventKind::Left,
            EventKind::Collected,
            EventKind::Spawned,
            EventKind::Destroyed,
            EventKind::Finished(ObjectValue::At),
            EventKind::Hit(1.0),
            EventKind::Leaving("a".into()),
            EventKind::SceneLoaded("b".into()),
            EventKind::SaveLoaded(2),
            EventKind::Respawned("fell".into()),
            EventKind::TrackFinished("t".into()),
            EventKind::ClipFinished("walk".into()),
            EventKind::SceneFinished(SceneValue::SunAngle),
            EventKind::Ui,
            EventKind::ValueChanged,
        ];
        let names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
        assert_eq!(names, SCHEMA.events());
        assert_eq!(EventKind::Custom("open".into()).name(), "open");
        for (i, (name, params)) in EVENTS.iter().enumerate() {
            assert_eq!(SCHEMA.event(name).unwrap().len(), params.len());
            assert!(!EVENT_MEANINGS[i].is_empty());
        }
    }

    #[test]
    fn a_handler_written_as_the_help_names_its_values_checks() {
        for (name, params) in EVENTS {
            let names: Vec<&str> = params.iter().map(|p| p.0).collect();
            let source = format!("function on_{name}({})\nend\n", names.join(", "));
            let errors: Vec<_> = crate::script::check(&source, &SCHEMA).into_iter().filter(|p| p.error).collect();
            assert!(errors.is_empty(), "{source}: {errors:?}");
        }
    }

    #[test]
    fn every_property_has_a_script_name_and_type() {
        for p in ObjectValue::ALL {
            let name = script_name(p);
            assert!(!name.contains('-'), "{name}");
            let got = SCHEMA.property(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((got.ty, got.writable), (script_type(p), p.settable()));
        }
        assert_eq!(property_of("see-through"), Some(ObjectValue::SeeThrough));
        assert_eq!(property_of("AT"), None, "exact case, as the check says");
        assert_eq!(script_type(ObjectValue::Cone), Type::List);
        assert_eq!(script_type(ObjectValue::Emissive), Type::Vec);
        assert_eq!(property_of("emissive_brightness"), Some(ObjectValue::EmissiveBrightness));
        assert_eq!(script_type(ObjectValue::Velocity), Type::Vec);
        assert_eq!(script_type(ObjectValue::Asleep), Type::Bool);
        for p in SceneValue::ALL {
            let got = SCHEMA.scene_property(&p.script_name()).unwrap();
            assert_eq!((got.ty, got.writable), (scene_script_type(p), true));
            assert_eq!(scene_property_of(p.name()), Some(p), "the file's word too");
        }
        assert_eq!(scene_script_type(SceneValue::SunAngle), Type::List);
        assert_eq!(scene_script_type(SceneValue::SunColor), Type::Vec);
        assert_eq!(SCHEMA.scene_property("SUN"), None, "exact case");
        for p in CameraValue::ALL {
            let name = camera_script_name(p);
            assert!(!name.contains('-'), "{name}");
            assert_eq!(SCHEMA.camera_property(&name).map(|g| g.ty), Some(camera_script_type(p)), "{name}");
            assert_eq!(camera_property_of(p.name()), Some(p), "the file's word too");
        }
        assert_eq!(camera_script_type(CameraValue::Smooth), Type::Vec);
        assert_eq!(camera_script_type(CameraValue::Viewport), Type::List);
    }
}
