//! The studio's per-person state, never in a scene file: the last scene and
//! its view camera, the panel sizes and where Play runs the game. A small
//! text file, one setting a line, in `%APPDATA%\Lumel\studio.txt`
//! (`LUMEL_STUDIO` names another file). Headless commands start from the
//! defaults, so their pictures don't depend on whoever ran the window last.

use lumel::camera::Camera;
use lumel::math::Vec3;
use std::path::PathBuf;

/// Panel sizes: default, least and most (pixels at 100% display scale).
pub const OBJECTS: [f32; 3] = [280.0, 200.0, 440.0];
pub const PROPS: [f32; 3] = [360.0, 300.0, 520.0];
pub const OUTPUT: [f32; 3] = [168.0, 96.0, 480.0];

/// Where Play runs the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayIn {
    /// In the scene view, panels around it.
    View,
    /// Over the whole window; the panels come back on Stop.
    Window,
}

impl PlayIn {
    pub fn name(self) -> &'static str {
        match self {
            PlayIn::View => "view",
            PlayIn::Window => "window",
        }
    }

    pub fn from_name(name: &str) -> Option<PlayIn> {
        [PlayIn::View, PlayIn::Window].into_iter().find(|p| p.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub scene: Option<String>,
    /// The view camera: position, yaw and pitch (radians).
    pub camera: Option<(Vec3, f32, f32)>,
    pub objects_width: f32,
    pub props_width: f32,
    pub output_height: f32,
    pub play_in: PlayIn,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            scene: None,
            camera: None,
            objects_width: OBJECTS[0],
            props_width: PROPS[0],
            output_height: OUTPUT[0],
            play_in: PlayIn::View,
        }
    }
}

impl Prefs {
    /// Where the window keeps them.
    pub fn file() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("LUMEL_STUDIO") {
            return Some(PathBuf::from(path));
        }
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Lumel").join("studio.txt"))
    }

    /// Read from text; lines that don't read are left at their default.
    pub fn read(text: &str) -> Prefs {
        let mut p = Prefs::default();
        for line in text.lines() {
            let (key, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
            let clamp = |v: Option<f32>, [d, lo, hi]: [f32; 3]| v.map_or(d, |v| v.clamp(lo, hi));
            match key {
                "scene" if !rest.is_empty() => p.scene = Some(rest.to_string()),
                "camera" => {
                    let n: Vec<f32> = rest.split_whitespace().filter_map(num).collect();
                    if let [x, y, z, yaw, pitch] = n[..] {
                        p.camera = Some((Vec3::new(x, y, z), yaw.to_radians(), pitch.to_radians()));
                    }
                }
                "objects-width" => p.objects_width = clamp(num(rest), OBJECTS),
                "props-width" => p.props_width = clamp(num(rest), PROPS),
                "output-height" => p.output_height = clamp(num(rest), OUTPUT),
                "play-in" => p.play_in = PlayIn::from_name(rest).unwrap_or(PlayIn::View),
                _ => {}
            }
        }
        p
    }

    pub fn text(&self) -> String {
        let mut out = String::from("# The Lumel studio's own settings (not part of any scene).\n");
        if let Some(scene) = &self.scene {
            out += &format!("scene {scene}\n");
        }
        if let Some((at, yaw, pitch)) = self.camera {
            let round = |v: f32| (v * 1000.0).round() / 1000.0;
            out += &format!(
                "camera {} {} {} {} {}\n",
                round(at.x),
                round(at.y),
                round(at.z),
                round(yaw.to_degrees()),
                round(pitch.to_degrees())
            );
        }
        out += &format!("objects-width {}\n", self.objects_width);
        out += &format!("props-width {}\n", self.props_width);
        out += &format!("output-height {}\n", self.output_height);
        out += &format!("play-in {}\n", self.play_in.name());
        out
    }

    /// The window's settings (defaults if there are none yet).
    pub fn load() -> Prefs {
        Prefs::file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Prefs::default, |t| Prefs::read(&t))
    }

    pub fn save(&self) -> Result<(), String> {
        let file = Prefs::file().ok_or("no folder for the studio's settings (APPDATA is not set)")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
        }
        std::fs::write(&file, self.text()).map_err(|e| format!("can't save {}: {e}", file.display()))
    }

    /// The view camera these say, on top of `start`.
    pub fn view(&self, start: Camera) -> Camera {
        match self.camera {
            Some((position, yaw, pitch)) => Camera { position, yaw, pitch, ..start },
            None => start,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_back_and_bad_lines_fall_back() {
        let p = Prefs {
            scene: Some("scenes/lights.scene".into()),
            camera: Some((Vec3::new(1.0, 2.5, -3.0), 0.5f32.to_radians() * 60.0, -0.2)),
            objects_width: 300.0,
            props_width: 400.0,
            output_height: 200.0,
            play_in: PlayIn::Window,
        };
        let back = Prefs::read(&p.text());
        assert_eq!(back.text(), p.text());
        assert_eq!(back.play_in, PlayIn::Window);
        let odd = Prefs::read("objects-width 9000\nprops-width wide\nplay-in moon\ncamera 1 2\n");
        assert_eq!(odd.objects_width, OBJECTS[2], "kept within its range");
        assert_eq!((odd.props_width, odd.play_in, odd.camera), (PROPS[0], PlayIn::View, None));
    }
}
