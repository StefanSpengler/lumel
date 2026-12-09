//! The project's files for the Files panel: every folder and file under the
//! open scene's folder, read from disk (never from a list kept elsewhere),
//! each file with its kind by its ending and its size, and the folder tree
//! with how many files each folder holds. Which tiles show: the files under
//! the chosen folder (its subfolders too), of the chosen kinds, whose name
//! holds the search text.

use std::path::{Path, PathBuf};

/// The most files and folders read (a project far bigger lists its first ones).
const MOST: usize = 5000;
/// Folders deeper than this are not read.
const DEEPEST: usize = 8;

/// What a file is, by its ending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Scene,
    Model,
    Picture,
    Sound,
    Script,
    Ui,
    Font,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 8] =
        [Kind::Scene, Kind::Model, Kind::Picture, Kind::Sound, Kind::Script, Kind::Ui, Kind::Font, Kind::Other];

    pub fn of(path: &Path) -> Kind {
        let ending = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match ending.as_str() {
            "scene" => Kind::Scene,
            "gltf" | "glb" | "obj" => Kind::Model,
            "png" | "jpg" | "jpeg" => Kind::Picture,
            "wav" | "qoa" | "ogg" => Kind::Sound,
            "script" => Kind::Script,
            "ui" => Kind::Ui,
            "ttf" | "otf" => Kind::Font,
            _ => Kind::Other,
        }
    }

    /// The kind's name on a filter chip and in the Kind menu.
    pub fn plural(self) -> &'static str {
        ["Scenes", "Models", "Pictures", "Sounds", "Scripts", "UI", "Fonts", "Other"][self as usize]
    }

    /// The icon a tile of this kind shows when it has no picture.
    pub fn icon(self) -> &'static str {
        ["layers", "model", "picture", "sound", "code", "ui", "font", "file"][self as usize]
    }
}

/// One file.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// From the project folder, with `/`.
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub bytes: u64,
    /// When it last changed (nanoseconds since 1970; 0 when the system can't say).
    pub changed: u128,
}

/// One folder of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// From the project folder, with `/` ("" is the project folder itself).
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// Files directly in it.
    pub files: usize,
}

/// Everything under the project folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Project {
    pub root: PathBuf,
    pub folders: Vec<Folder>,
    pub files: Vec<File>,
}

impl Project {
    /// Reads the folder `root` and everything under it (hidden names and the studio's own
    /// cache left out), folders first by name at each level.
    pub fn scan(root: &Path) -> Project {
        // A scene named without a folder (`lumel edit x.scene`) is in the folder lumel runs in.
        let root = if root.as_os_str().is_empty() { Path::new(".") } else { root };
        let name = root.file_name().map_or(".".to_string(), |n| n.to_string_lossy().into_owned());
        let mut p = Project { root: root.to_path_buf(), folders: Vec::new(), files: Vec::new() };
        p.folders.push(Folder { path: String::new(), name, depth: 0, files: 0 });
        p.read(root, "", 0);
        p
    }

    fn read(&mut self, dir: &Path, rel: &str, depth: usize) {
        let me = self.folders.len() - 1;
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut all: Vec<(bool, String, PathBuf, u64, u128)> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let meta = e.metadata().ok()?;
                let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let changed = changed.map_or(0, |d| d.as_nanos());
                (!name.starts_with('.')).then(|| (meta.is_dir(), name, e.path(), meta.len(), changed))
            })
            .collect();
        // Its own files first, then its folders, each by name (the same order on
        // every PC): a big folder (a build's target/) can't use up MOST before them.
        all.sort_by_key(|a| (a.0, a.1.to_lowercase()));
        for (is_dir, name, full, bytes, changed) in all {
            if self.folders.len() + self.files.len() >= MOST {
                return;
            }
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if is_dir {
                if depth + 1 < DEEPEST {
                    self.folders.push(Folder { path: path.clone(), name, depth: depth + 1, files: 0 });
                    self.read(&full, &path, depth + 1);
                }
            } else {
                self.folders[me].files += 1;
                self.files.push(File { kind: Kind::of(&full), path, name, bytes, changed });
            }
        }
    }

    /// The files of `folder`: those right in it, or (finding: `kinds` or `search` given) every one
    /// under it (by name), of `kinds` (none: every kind) whose name holds `search`.
    /// Their places in [`Project::files`].
    pub fn shown(&self, folder: &str, kinds: &[Kind], search: &str) -> Vec<usize> {
        let search = search.trim().to_lowercase();
        let deep = !kinds.is_empty() || !search.is_empty();
        let parent = |f: &File| f.path.rsplit_once('/').map_or("", |(p, _)| p).to_string();
        let under = |f: &File| match deep {
            true => folder.is_empty() || f.path.starts_with(&format!("{folder}/")),
            false => parent(f) == folder,
        };
        let kind = |f: &File| kinds.is_empty() || kinds.contains(&f.kind);
        let named = |f: &File| search.is_empty() || f.name.to_lowercase().contains(&search);
        let files = &self.files;
        let mut found: Vec<usize> =
            (0..files.len()).filter(|&i| under(&files[i]) && kind(&files[i]) && named(&files[i])).collect();
        // Found across folders: by name, so the same name from two folders sits side by side.
        found.sort_by_key(|&i| (files[i].name.to_lowercase(), files[i].path.to_lowercase()));
        found
    }

    /// The folders shown with `folded` folders' insides hidden: their places in [`Project::folders`].
    pub fn tree(&self, folded: &[String]) -> Vec<usize> {
        let inside = |f: &Folder, by: &String| f.path.starts_with(&format!("{by}/")) || (by.is_empty() && f.depth > 0);
        (0..self.folders.len()).filter(|&i| !folded.iter().any(|by| inside(&self.folders[i], by))).collect()
    }

    /// Whether folder `path` has folders in it.
    pub fn has_folders(&self, path: &str) -> bool {
        self.folders.iter().any(|f| f.depth > 0 && f.path.rsplit_once('/').map_or("", |(p, _)| p) == path)
    }

    pub fn full(&self, file: &File) -> PathBuf {
        self.root.join(&file.path)
    }
}

/// A size as people read it: 896 B, 3.1 KB, 2.4 MB.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_project_is_read_with_kinds_sizes_and_folders() {
        let p = Project::scan(Path::new("scenes"));
        let crate_ = p.files.iter().find(|f| f.path == "models/crate.gltf").expect("models/crate.gltf");
        assert_eq!((crate_.kind, crate_.bytes), (Kind::Model, 896));
        let models = p.folders.iter().find(|f| f.path == "models").unwrap();
        assert_eq!((models.depth, models.files), (1, 5));
        let shown = |folder: &str, kinds: &[Kind], search: &str| -> Vec<&File> {
            p.shown(folder, kinds, search).into_iter().map(|i| &p.files[i]).collect()
        };
        let pictures = shown("", &[Kind::Picture], "");
        assert!(pictures.iter().any(|f| f.name == "bricks.png") && pictures.iter().all(|f| f.kind == Kind::Picture));
        let found: Vec<&str> = shown("models", &[], "CRATE").iter().map(|f| f.name.as_str()).collect();
        assert_eq!(found, ["crate.bin", "crate.gltf", "crate.jpg"], "any case, by name");
        assert!(shown("", &[], "").iter().all(|f| !f.path.contains('/')), "a folder shows the files right in it");
        assert!(shown("", &[Kind::Model], "").iter().any(|f| f.path == "models/crate.gltf"), "finding looks deeper");
        assert!(p.tree(&["".to_string()]).len() == 1, "the root folded shows only itself");
        assert!(p.has_folders("") && !p.has_folders("models"));
        assert_eq!(
            (size_text(896), size_text(3168), size_text(5 << 20)),
            ("896 B".into(), "3.1 KB".into(), "5.0 MB".into())
        );
    }

    #[test]
    fn a_folder_too_big_to_list_still_leaves_the_files_beside_it() {
        let dir = std::env::temp_dir().join(format!("lumel_files_big_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("aaa")).unwrap();
        for i in 0..MOST {
            std::fs::write(dir.join("aaa").join(format!("{i}.txt")), "").unwrap();
        }
        std::fs::write(dir.join("zzz.scene"), "").unwrap();
        let p = Project::scan(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(p.files.iter().any(|f| f.path == "zzz.scene"), "the root's file is listed");
        assert_eq!(p.folders.len() + p.files.len(), MOST, "and the list still stops at MOST");
    }

    #[test]
    fn a_missing_folder_is_an_empty_project() {
        let p = Project::scan(Path::new("no/such/folder"));
        assert_eq!((p.folders.len(), p.files.len()), (1, 0));
        // A scene with no folder in its path: the folder lumel runs in.
        assert!(Project::scan(Path::new("")).files.iter().any(|f| f.name == "Cargo.toml"));
    }
}
