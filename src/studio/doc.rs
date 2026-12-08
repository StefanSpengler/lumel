//! The scene file the studio has open: its lines, every edit through the
//! scene file's own reader (so the studio can never write a line `check`
//! would refuse), undo and redo of whole edits, and saving in the fixed
//! order of `lumel format`.
//!
//! An edit names an object, a keyword and the words after it (`at`, `4 3.6
//! 3`). The line is read as a scene file reads it, put in place of the
//! object's line with that keyword (or added), and the whole file is read
//! again: an edit that makes any error is refused with that error's words.
//! Each edit keeps the file as it was for undo; edits with the same `merge`
//! key in a row (one drag on a number) make one undo step. A save never
//! overwrites a file someone else changed since it was opened.

use lumel::scene_file::{self, Placed, Problem, SceneFile};
use std::path::{Path, PathBuf};

/// Undo steps kept.
const HISTORY: usize = 200;

pub struct Doc {
    /// As given (the output and the title show it).
    pub path: String,
    pub dir: PathBuf,
    pub file: SceneFile,
    undo: Vec<SceneFile>,
    redo: Vec<SceneFile>,
    /// The merge key of the last edit, while the next may join it.
    merge: Option<String>,
    /// Edits since opening, and the count at the last save: unsaved while they differ.
    version: u64,
    saved: u64,
    /// Where Ctrl+S writes (the scene file itself unless a run says otherwise).
    pub save_to: String,
    /// A file and its text as last read or written here: a save there checks nobody else changed it.
    known: (String, Option<String>),
}

impl Doc {
    /// Opens the scene at `path`; `Err` if it can't be read or has errors. The warnings come back.
    pub fn open(path: &str) -> Result<(Doc, Vec<Problem>), String> {
        let (file, problems) = scene_file::read(path)?;
        if let Some(errors) = scene_file::errors(path, &problems) {
            return Err(errors);
        }
        let dir = Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf();
        let doc = Doc {
            path: path.to_string(),
            dir,
            file,
            undo: Vec::new(),
            redo: Vec::new(),
            merge: None,
            version: 0,
            saved: 0,
            save_to: path.to_string(),
            known: (path.to_string(), std::fs::read_to_string(path).ok()),
        };
        Ok((doc, problems))
    }

    /// Changed since the last save (or since opening).
    pub fn dirty(&self) -> bool {
        self.version != self.saved
    }

    /// Goes up with every change (an edit, undo or redo), so views know to refresh.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The words after `keyword` on `object`'s line, if it has that line.
    pub fn line(&self, object: &str, keyword: &str) -> Option<String> {
        line_of(&self.file, object, keyword)
    }

    /// Sets `object`'s `keyword` line to `keyword rest` (empty `rest`: removes
    /// the line). `Err` says why the file refused it; nothing changes then.
    pub fn set(&mut self, object: &str, keyword: &str, rest: &str, merge: Option<&str>) -> Result<(), String> {
        self.set_many(&[(object.to_string(), keyword, rest.to_string())], merge)
    }

    /// Sets several lines as one edit (a handle drag on many objects): all or none.
    pub fn set_many(&mut self, lines: &[(String, &str, String)], merge: Option<&str>) -> Result<(), String> {
        let mut next: Option<SceneFile> = None;
        for (object, keyword, rest) in lines {
            let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
            let now = next.as_ref().unwrap_or(&self.file);
            if line_of(now, object, keyword).as_deref() == Some(rest.as_str()) {
                continue;
            }
            let next = next.get_or_insert_with(|| self.file.clone());
            let Some(o) = next.objects.iter_mut().find(|o| &o.name == object) else {
                return Err(format!("there is no object called '{object}'"));
            };
            let at = o.properties.iter().position(|p| p.value.keyword() == *keyword);
            if rest.is_empty() {
                if let Some(i) = at {
                    o.properties.remove(i);
                }
            } else {
                let value = read_line(keyword, &rest)?;
                let line = at.map_or(0, |i| o.properties[i].line);
                let notes = at.map(|i| o.properties[i].notes.clone()).unwrap_or_default();
                let placed = Placed { line, notes, value };
                match at {
                    Some(i) => o.properties[i] = placed,
                    None => o.properties.push(placed),
                }
            }
        }
        let Some(next) = next else { return Ok(()) };
        // Read the whole file again: lines that depend on others (cones, shadowed spots) are checked too.
        let (checked, problems) = scene_file::parse(&next.to_text());
        if let Some(p) = problems.iter().find(|p| p.error) {
            let (_, keyword, rest) = &lines[0];
            let what = if lines.len() == 1 { format!("{keyword} {rest}") } else { keyword.to_string() };
            return Err(format!("{what}: {} ({})", p.what, p.fix));
        }
        self.keep(merge);
        self.file = checked;
        Ok(())
    }

    /// Adds `object NAME` with `lines` (each "keyword words") at the end, as one edit;
    /// `Err` if the name is taken or a line doesn't read.
    pub fn add_object(&mut self, name: &str, lines: &[String]) -> Result<(), String> {
        if self.file.objects.iter().any(|o| o.name == name) {
            return Err(format!("there is already an object called '{name}'"));
        }
        let mut text = self.file.to_text();
        text += &format!("\nobject {name}\n");
        for l in lines {
            text += &format!("  {l}\n");
        }
        let (checked, problems) = scene_file::parse(&text);
        if let Some(p) = problems.iter().find(|p| p.error) {
            return Err(format!("{name}: {} ({})", p.what, p.fix));
        }
        self.keep(None);
        self.file = checked;
        Ok(())
    }

    /// The file as it was before this change, for undo (joined to the last if `merge` matches).
    fn keep(&mut self, merge: Option<&str>) {
        let joins = merge.is_some() && self.merge.as_deref() == merge;
        if !joins {
            self.undo.push(self.file.clone());
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.merge = merge.map(str::to_string);
        self.redo.clear();
        self.version += 1;
    }

    /// Ends a merging edit (a drag let go): the next edit is its own undo step.
    pub fn end_merge(&mut self) {
        self.merge = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.file, before));
        (self.merge, self.version) = (None, self.version + 1);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.file, after));
        (self.merge, self.version) = (None, self.version + 1);
        true
    }

    /// Writes the file in the fixed order to [`Doc::save_to`]; the bytes written.
    /// Refused if the file there changed since it was read or last saved (another
    /// program or agent edited it): the edits stay here. The text goes to a file
    /// beside it first and then takes its place, so a failed write never leaves
    /// half a scene.
    pub fn save(&mut self) -> Result<usize, String> {
        let text = self.file.to_text();
        let to = self.save_to.clone();
        if to == self.known.0 && std::fs::read_to_string(&to).ok() != self.known.1 {
            return Err(format!(
                "{to} changed on disk since it was opened, so it was not saved; your edits are still here"
            ));
        }
        let beside = format!("{to}.saving");
        let written = std::fs::write(&beside, &text).and_then(|_| std::fs::rename(&beside, &to));
        if let Err(e) = written {
            std::fs::remove_file(&beside).ok();
            return Err(format!("can't save {to}: {e}"));
        }
        self.known = (to, Some(text.clone()));
        self.saved = self.version;
        Ok(text.len())
    }
}

/// The words after `keyword` on `object`'s line in `file`, if it has that line.
fn line_of(file: &SceneFile, object: &str, keyword: &str) -> Option<String> {
    let o = file.objects.iter().find(|o| o.name == object)?;
    let p = o.properties.iter().find(|p| p.value.keyword() == keyword)?;
    let text = scene_file::property_text(&p.value);
    Some(text[keyword.len()..].trim().to_string())
}

/// One object line read as a scene file reads it.
fn read_line(keyword: &str, rest: &str) -> Result<scene_file::Property, String> {
    let text = format!("lumel scene 1\nobject x\n  {keyword} {rest}\n");
    let (file, problems) = scene_file::parse(&text);
    let property = file.objects.first().and_then(|o| o.properties.first()).map(|p| p.value.clone());
    match (property, problems.iter().find(|p| p.error && p.line == 3)) {
        (Some(p), None) if p.keyword() == keyword => Ok(p),
        (_, Some(p)) => Err(format!("{keyword} {rest}: {} ({})", p.what, p.fix)),
        _ => Err(format!("'{keyword} {rest}' is not an object line")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lights() -> Doc {
        Doc::open("scenes/lights.scene").expect("lights.scene opens").0
    }

    #[test]
    fn an_edit_changes_one_line_and_undo_brings_it_back() {
        let mut doc = lights();
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 0.4 3"));
        doc.set("table", "at", "4  1 3", None).unwrap();
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 1 3"));
        assert!(doc.dirty());
        assert!(doc.undo());
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 0.4 3"));
        assert!(doc.redo());
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 1 3"));
        // A line the object didn't have is added; an empty one removes it.
        doc.set("table", "reflect", "0.2", None).unwrap();
        assert_eq!(doc.line("table", "reflect").as_deref(), Some("0.2"));
        doc.set("table", "reflect", "", None).unwrap();
        assert_eq!(doc.line("table", "reflect"), None);
    }

    #[test]
    fn many_lines_are_one_edit_all_or_none_and_objects_can_be_added() {
        let mut doc = lights();
        let lines =
            [("table".to_string(), "at", "1 2 3".to_string()), ("plate".to_string(), "at", "4 5 6".to_string())];
        doc.set_many(&lines, Some("handle")).unwrap();
        doc.set_many(&[("table".to_string(), "at", "1 2 4".to_string())], Some("handle")).unwrap();
        doc.end_merge();
        assert_eq!(doc.line("plate", "at").as_deref(), Some("4 5 6"));
        assert!(doc.undo(), "one step takes both back");
        assert_eq!(
            (doc.line("table", "at").as_deref(), doc.line("plate", "at").as_deref()),
            (Some("4 0.4 3"), Some("0 0.05 0"))
        );
        let bad =
            [("table".to_string(), "at", "9 9 9".to_string()), ("sweeper".to_string(), "cone", "16 95".to_string())];
        assert!(doc.set_many(&bad, None).is_err());
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 0.4 3"), "none of it kept");
        doc.add_object("crate", &["shape box".into(), "at 1 0.5 2".into()]).unwrap();
        assert_eq!(doc.line("crate", "at").as_deref(), Some("1 0.5 2"));
        assert!(doc.add_object("crate", &[]).is_err(), "the name is taken");
        assert!(doc.add_object("crate 2", &["shape blob".into()]).is_err());
        assert!(doc.undo());
        assert!(!doc.file.objects.iter().any(|o| o.name == "crate"));
    }

    #[test]
    fn a_bad_line_is_refused_with_the_readers_words() {
        let mut doc = lights();
        let e = doc.set("sweeper", "cone", "16 95", None).unwrap_err();
        assert!(e.starts_with("cone 16 95: "), "{e}");
        assert_eq!(doc.line("sweeper", "cone").as_deref(), Some("16 24"));
        assert!(!doc.dirty());
        assert!(doc.set("table", "at", "1 2", None).is_err());
        assert!(doc.set("nobody", "at", "1 2 3", None).is_err());
    }

    #[test]
    fn a_drag_is_one_undo_step_and_save_writes_the_fixed_order() {
        let mut doc = lights();
        for y in ["0.5", "0.6", "0.7"] {
            doc.set("table", "at", &format!("4 {y} 3"), Some("table at")).unwrap();
        }
        doc.end_merge();
        assert!(doc.undo());
        assert_eq!(doc.line("table", "at").as_deref(), Some("4 0.4 3"));
        let out = std::env::temp_dir().join(format!("lumel-doc-{}.scene", std::process::id()));
        doc.save_to = out.to_string_lossy().into_owned();
        doc.set("table", "color", "0.5 0.32 0.22", None).unwrap();
        doc.save().unwrap();
        assert!(!doc.dirty());
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(text, scene_file::parse(&text).0.to_text(), "saved in the fixed order");
        assert!(text.contains("  color 0.5 0.32 0.22\n"));
        std::fs::remove_file(out).ok();
    }
}
