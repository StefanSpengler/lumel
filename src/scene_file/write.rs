//! Writing scene files in one fixed order: the header, the start, the player,
//! gravity, push, the scene's property lines (sun, ambient, sky, fog, in
//! `SceneValue::ALL` order), the UI files, the mouse, the blends, the cursor, the binds, the timers, the
//! scene's `on` lines, its `script` and `script-budget`, `game`, `save-version` and the `value`s, the
//! noise blocks (drives, amount, scale, frequency, decay, seed), the paths (their points as written), the cameras (each in file order, its lines in
//! [`CameraProp::rank`](super::CameraProp::rank) order), the tracks
//! (camera, loop, playing, then the keys as written), then the
//! objects in file order with their lines in [`Property::rank`] order, one
//! blank line before each object, comments kept with their lines. Numbers
//! are Rust's shortest text that reads back to the same `f32` bits, so
//! writing what was read from a written file gives the same bytes.

use super::{
    Notes, Property, SceneFile, SceneFileTextures, Shape, Solid, Start, BALL_DETAIL, RING_DETAIL, RING_THICKNESS,
    VERSION,
};
use crate::math::Vec3;

impl SceneFile {
    /// The scene as text, in the fixed order (what `lumel format` saves).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        write_line(&mut out, "", &format!("lumel scene {VERSION}"), &self.header);
        if let Some(start) = &self.start {
            write_line(&mut out, "", &start_text(start.value), &start.notes);
        }
        if let Some(player) = &self.player {
            write_line(&mut out, "", &format!("player {}", player.value.name()), &player.notes);
        }
        if let Some(g) = &self.gravity {
            write_line(&mut out, "", &format!("gravity {}", vec3(g.value)), &g.notes);
        }
        if let Some(push) = &self.push {
            write_line(&mut out, "", &format!("push {}", number(push.value)), &push.notes);
        }
        let mut scene_lines: Vec<_> = self.scene_lines.iter().collect();
        scene_lines.sort_by_key(|l| l.value.0);
        for l in scene_lines {
            let (p, v) = &l.value;
            write_line(&mut out, "", &format!("{} {}", p.name(), p.text(v)), &l.notes);
        }
        for ui in &self.ui {
            write_line(&mut out, "", &format!("ui {}", ui.value), &ui.notes);
        }
        for bus in &self.buses {
            write_line(&mut out, "", &format!("bus {}", bus.value.text()), &bus.notes);
        }
        for cue in &self.sounds {
            write_line(&mut out, "", &format!("sound {}", cue.value.text()), &cue.notes);
        }
        if let Some(music) = &self.music {
            write_line(&mut out, "", &format!("music {}", music.value), &music.notes);
        }
        if let Some(mouse) = &self.mouse {
            write_line(&mut out, "", &mouse.value.text(), &mouse.notes);
        }
        for blend in &self.blends {
            write_line(&mut out, "", &blend.value.text(), &blend.notes);
        }
        if let Some(cursor) = &self.cursor {
            write_line(&mut out, "", &format!("cursor {}", cursor.value.name()), &cursor.notes);
        }
        for bind in &self.binds {
            write_line(&mut out, "", &format!("bind {}", bind.value.text()), &bind.notes);
        }
        for timer in &self.timers {
            write_line(&mut out, "", &format!("timer {}", timer.value.text()), &timer.notes);
        }
        for rule in &self.rules {
            write_line(&mut out, "", &format!("on {}", rule.value), &rule.notes);
        }
        if let Some(script) = &self.script {
            write_line(&mut out, "", &format!("script {}", script.value), &script.notes);
        }
        if let Some(budget) = &self.script_budget {
            write_line(&mut out, "", &format!("script-budget {}", budget.value), &budget.notes);
        }
        for (text, notes) in self.game_lines.text() {
            write_line(&mut out, "", &text, notes);
        }
        for (text, notes) in self.walkmap_text() {
            write_line(&mut out, "", &text, notes);
        }
        for noise in &self.noises {
            out.push('\n');
            write_line(&mut out, "", &format!("noise {}", noise.name), &noise.notes);
            let mut lines: Vec<_> = noise.lines.iter().collect();
            lines.sort_by_key(|l| l.value.rank());
            for l in lines {
                write_line(&mut out, "  ", &l.value.text(), &l.notes);
            }
        }
        // Above the cameras: inside a camera block `path NAME` is the camera's own line.
        for path in &self.paths {
            out.push('\n');
            write_line(&mut out, "", &format!("path {}", path.name), &path.notes);
            for p in &path.points {
                write_line(&mut out, "  ", &p.value.text(), &p.notes);
            }
        }
        for camera in &self.cameras {
            out.push('\n');
            write_line(&mut out, "", &format!("camera {}", camera.name), &camera.notes);
            let mut lines: Vec<_> = camera.properties.iter().collect();
            lines.sort_by_key(|p| p.value.rank());
            for p in lines {
                write_line(&mut out, "  ", &p.value.text(), &p.notes);
            }
        }
        for track in &self.tracks {
            out.push('\n');
            write_line(&mut out, "", &format!("track {}", track.name), &track.notes);
            let mut lines: Vec<_> = track.lines.iter().collect();
            lines.sort_by_key(|l| l.value.rank()); // stable: keys keep their order
            for l in lines {
                write_line(&mut out, "  ", &l.value.text(), &l.notes);
            }
        }
        for object in &self.objects {
            out.push('\n');
            write_line(&mut out, "", &format!("object {}", object.name), &object.notes);
            let mut lines: Vec<_> = object.properties.iter().collect();
            lines.sort_by_key(|p| p.value.save_order()); // stable: triggers and overrides keep their order
            for p in lines {
                write_line(&mut out, "  ", &property_text(&p.value), &p.notes);
            }
        }
        if !self.tail.is_empty() {
            out.push('\n');
            for text in &self.tail {
                out += &format!("{}\n", comment(text));
            }
        }
        out
    }

    /// What recordings store to know their scene: the 64-bit FNV-1a hash of
    /// the scene saved in the fixed order without its comments, so editing
    /// comments, spacing or the order of lines doesn't change it. Then the
    /// bytes of each model file the scene uses, once each, by path (relative
    /// to `dir`), so a changed model changes it too, then the same for each
    /// texture image, then each sound file, then each script. Without models,
    /// images, sounds and scripts it is the hash of the text alone.
    pub fn fingerprint(&self, dir: &std::path::Path) -> u64 {
        let file = super::textures::read_image;
        self.fingerprint_hashing(dir, |hash, path| file_bytes(hash, file(&dir.join(path)).ok().as_deref()))
    }

    /// [`SceneFile::fingerprint`] with the images' bytes as `textures` (a load
    /// of this scene) last read them, so no image file is read again.
    pub fn fingerprint_with(&self, dir: &std::path::Path, textures: &SceneFileTextures) -> u64 {
        self.fingerprint_hashing(dir, |hash, path| file_bytes(hash, textures.bytes(path)))
    }

    /// The fingerprint, with `image` going on hashing an image's bytes. A
    /// scene as written is hashed as it runs, its pieces expanded (`pieces.rs`),
    /// so an edit to a piece file changes it and both forms give the same hash.
    fn fingerprint_hashing(&self, dir: &std::path::Path, image: impl Fn(u64, &str) -> u64) -> u64 {
        if !self.pieces.expanded {
            return super::expand::expand(self, dir).0.fingerprint_hashing(dir, image);
        }
        let mut hash = fnv1a(self.bare_text().as_bytes());
        hash = self.hash_files(
            hash,
            "model",
            |p| match p {
                Property::Shape(Shape::Model(path)) => Some(path.as_str()),
                _ => None,
            },
            |hash, path| file_bytes(hash, crate::assets::read(dir.join(path)).ok().as_deref()),
        );
        hash = self.hash_files(
            hash,
            "texture",
            |p| if let Property::Texture(path) = p { Some(path.as_str()) } else { None },
            image,
        );
        let sounds: std::collections::BTreeSet<&str> =
            self.sounds.iter().flat_map(|c| &c.value.files).map(|f| f.as_str()).collect();
        for path in sounds {
            hash = fnv1a_more(
                hash,
                format!(
                    "
sound {path}
"
                )
                .as_bytes(),
            );
            hash = file_bytes(hash, crate::assets::read(dir.join(path)).ok().as_deref());
        }
        // Scripts change what happens, so a recording knows them too (none: the hash is as before).
        let scripts: std::collections::BTreeSet<&str> = self.script_paths().collect();
        for path in scripts {
            hash = fnv1a_more(hash, format!("\nscript {path}\n").as_bytes());
            hash = file_bytes(hash, crate::assets::read(dir.join(path)).ok().as_deref());
        }
        hash
    }

    /// Goes on hashing each file `pick` names, once each (many objects may
    /// share a big one), sorted by path, as "\nKIND PATH\n" then its bytes (`file`).
    fn hash_files(
        &self,
        mut hash: u64,
        kind: &str,
        pick: impl Fn(&Property) -> Option<&str>,
        file: impl Fn(u64, &str) -> u64,
    ) -> u64 {
        let paths: std::collections::BTreeSet<&str> =
            self.objects.iter().flat_map(|o| &o.properties).filter_map(|p| pick(&p.value)).collect();
        for path in paths {
            hash = fnv1a_more(hash, format!("\n{kind} {path}\n").as_bytes());
            hash = file(hash, path);
        }
        hash
    }

    /// The text in the fixed order without its comments.
    fn bare_text(&self) -> String {
        let mut bare = self.clone();
        bare.header = Notes::default();
        bare.tail.clear();
        if let Some(start) = &mut bare.start {
            start.notes = Notes::default();
        }
        if let Some(player) = &mut bare.player {
            player.notes = Notes::default();
        }
        if let Some(g) = &mut bare.gravity {
            g.notes = Notes::default();
        }
        if let Some(push) = &mut bare.push {
            push.notes = Notes::default();
        }
        for l in &mut bare.scene_lines {
            l.notes = Notes::default();
        }
        for ui in &mut bare.ui {
            ui.notes = Notes::default();
        }
        for cue in &mut bare.sounds {
            cue.notes = Notes::default();
        }
        for bus in &mut bare.buses {
            bus.notes = Notes::default();
        }
        if let Some(music) = &mut bare.music {
            music.notes = Notes::default();
        }
        if let Some(mouse) = &mut bare.mouse {
            mouse.notes = Notes::default();
        }
        for blend in &mut bare.blends {
            blend.notes = Notes::default();
        }
        if let Some(cursor) = &mut bare.cursor {
            cursor.notes = Notes::default();
        }
        for bind in &mut bare.binds {
            bind.notes = Notes::default();
        }
        for timer in &mut bare.timers {
            timer.notes = Notes::default();
        }
        for rule in &mut bare.rules {
            rule.notes = Notes::default();
        }
        if let Some(script) = &mut bare.script {
            script.notes = Notes::default();
        }
        if let Some(budget) = &mut bare.script_budget {
            budget.notes = Notes::default();
        }
        bare.game_lines.bare();
        for l in &mut bare.walkmap {
            l.notes = Notes::default();
        }
        for noise in &mut bare.noises {
            noise.notes = Notes::default();
            for l in &mut noise.lines {
                l.notes = Notes::default();
            }
        }
        for path in &mut bare.paths {
            path.notes = Notes::default();
            for p in &mut path.points {
                p.notes = Notes::default();
            }
        }
        for camera in &mut bare.cameras {
            camera.notes = Notes::default();
            for p in &mut camera.properties {
                p.notes = Notes::default();
            }
        }
        for track in &mut bare.tracks {
            track.notes = Notes::default();
            for l in &mut track.lines {
                l.notes = Notes::default();
            }
        }
        for object in &mut bare.objects {
            object.notes = Notes::default();
            for p in &mut object.properties {
                p.notes = Notes::default();
            }
        }
        bare.to_text()
    }
}

/// The 64-bit FNV-1a hash (Fowler, Noll and Vo): simple, fast and the same everywhere.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    fnv1a_more(0xcbf2_9ce4_8422_2325, bytes)
}

/// Goes on hashing `bytes` after `hash`, as if they followed the bytes hashed so far.
pub(super) fn fnv1a_more(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, &b| (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Goes on hashing a file's bytes, or "missing" if it couldn't be read.
fn file_bytes(hash: u64, bytes: Option<&[u8]>) -> u64 {
    fnv1a_more(hash, bytes.unwrap_or(b"missing"))
}

fn comment(text: &str) -> String {
    if text.is_empty() {
        "#".into()
    } else {
        format!("# {text}")
    }
}

fn write_line(out: &mut String, indent: &str, text: &str, notes: &Notes) {
    for above in &notes.above {
        *out += &format!("{indent}{}\n", comment(above));
    }
    *out += &format!("{indent}{text}");
    if let Some(after) = &notes.after {
        *out += &format!("  {}", comment(after));
    }
    out.push('\n');
}

/// The shortest text that reads back to exactly `v`.
pub(super) fn number(v: f32) -> String {
    format!("{v}")
}

fn vec3(v: Vec3) -> String {
    format!("{} {} {}", number(v.x), number(v.y), number(v.z))
}

/// An angle in radians as degrees that read back (through `f64`) to exactly
/// `radians`: the `f32` form when that is enough, else the longer `f64` form.
pub(super) fn degrees(radians: f32) -> String {
    let d = (radians as f64).to_degrees();
    let short = number(d as f32);
    let back = |s: &str| s.parse::<f64>().map(|d| (d.to_radians() as f32).to_bits());
    if back(&short) == Ok(radians.to_bits()) {
        short
    } else {
        format!("{d}")
    }
}

fn start_text(start: Start) -> String {
    match start {
        Start::Angles { position, yaw, pitch } => {
            format!("start {} {} {}", vec3(position), degrees(yaw), degrees(pitch))
        }
        Start::Look { position, target } => format!("start {} look {}", vec3(position), vec3(target)),
    }
}

fn shape_text(shape: &Shape) -> String {
    match shape {
        Shape::Box => "box".into(),
        Shape::Ball { rings, segments } if (*rings, *segments) == BALL_DETAIL => "ball".into(),
        Shape::Ball { rings, segments } => format!("ball {rings} {segments}"),
        Shape::Ring { thickness, rings, sides } if (*rings, *sides) == RING_DETAIL => {
            if thickness.to_bits() == RING_THICKNESS.to_bits() {
                "ring".into()
            } else {
                format!("ring {}", number(*thickness))
            }
        }
        Shape::Ring { thickness, rings, sides } => format!("ring {} {rings} {sides}", number(*thickness)),
        Shape::Grid { reach, cells } => format!("grid {} {cells}", number(*reach)),
        Shape::Model(path) => format!("model {path}"),
    }
}

/// One object line as a saved file writes it (`at 4 0.4 3`): editors show and change lines through it.
pub fn property_text(p: &Property) -> String {
    let keyword = p.keyword();
    let rest = match p {
        Property::Shape(shape) => shape_text(shape),
        Property::At(v) | Property::Color(v) | Property::Spin(v) => vec3(*v),
        Property::Size(s) if s.x == s.y && s.y == s.z => number(s.x),
        Property::Size(s) => vec3(*s),
        Property::Turn(t) => format!("{} {} {}", degrees(t.x), degrees(t.y), degrees(t.z)),
        Property::Checker { a, b, tile } => format!("{} {} {}", vec3(*a), vec3(*b), number(*tile)),
        Property::Texture(path) => path.clone(),
        Property::Tile { u, v } if u.to_bits() == v.to_bits() => number(*u),
        Property::Tile { u, v } => format!("{} {}", number(*u), number(*v)),
        Property::Shiny { strength, power } => format!("{} {}", number(*strength), number(*power)),
        Property::Reflect(r) => number(*r),
        Property::Shadow(on) => (if *on { "on" } else { "off" }).into(),
        Property::Solid(Solid::Off) => "off".into(),
        Property::Solid(Solid::Box) => "box".into(),
        Property::Mover { to, seconds, waiting } => {
            format!("{} {}{}", vec3(*to), number(*seconds), if *waiting { " waiting" } else { "" })
        }
        Property::Collectible | Property::Kill | Property::Template => return keyword.into(),
        Property::Trigger { action, target } => format!("{} {target}", action.name()),
        Property::Spawner { seconds, max, template } => format!("{} {max} {template}", number(*seconds)),
        Property::Sound(cue) => cue.clone(),
        Property::Emitter(e) => e.text(),
        Property::Layer(names) | Property::Tag(names) => names.join(" "),
        Property::Do(command) => return command.to_string(),
        Property::Body => return keyword.into(),
        Property::Mass(v) | Property::Bounce(v) | Property::Friction(v) => number(*v),
        Property::On(rule) => rule.to_string(),
        Property::Script(path) | Property::Map { path, .. } => path.clone(),
        Property::Light { prop, value }
        | Property::Look { prop, value }
        | Property::Particle { prop, value }
        | Property::Collide { prop, value } => prop.text(value),
        Property::Clip(c) => super::clips::text(c),
        Property::Walker(part) if part.text().is_empty() => return keyword.into(),
        Property::Walker(part) => part.text(),
        Property::Visible(on) => (if *on { "on" } else { "off" }).into(),
        Property::Parent(name) => name.clone(),
        Property::Use(path) => path.clone(),
        Property::Override { path, line } => return format!("{path}.{}", property_text(line)),
    };
    format!("{keyword} {rest}")
}
