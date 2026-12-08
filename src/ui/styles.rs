//! Styles: named sets of lines an element takes with `use NAME`, and
//! `import FILE.ui`, which brings another file's fonts and styles in. One
//! file can then hold a whole look (colours, type, corners) and every screen
//! that imports it changes when it does: a theme is a one-file swap.
//!
//! ```text
//! import theme.ui              (above the first screen) theme.ui's fonts and styles
//! style heading                (above the first screen) a style block: any element lines
//!   font serif
//!   size 16
//! text menu/title
//!   use heading                the style's lines go on it
//!   size 20                    its own lines win over a style's
//! ```
//!
//! Why lines and not a style sheet: a style is written with the same lines
//! as an element, read by the same reader, so every property (states and
//! live lines too) works in a style with no extra code, and `check` names
//! the style line a problem comes from. Rules: an element's own lines win;
//! of two `use` lines, the first wins a clash; a style's line that doesn't
//! go on the element's kind (a `font` on an image) is left off it; a style
//! can't use another. Styles are put on elements when the UI is built and
//! when it is checked; `format` keeps the `use` lines as written.

use super::parse::{parse, whole_checks};
use super::props::bad;
use super::{Element, Placed, Problem, Prop, UiFile};
use std::path::Path;

/// How deep imports may chain (a file importing a file importing ...).
const DEPTH: usize = 4;

/// `file` with each element's `use` lines replaced by its styles' lines
/// (the file itself when nothing uses a style). A `use` naming no style stays.
pub fn expanded(file: &UiFile) -> std::borrow::Cow<'_, UiFile> {
    let uses = |e: &Element| e.props.iter().any(|p| matches!(p.value, Prop::Use(_)));
    if !file.elements.iter().any(uses) {
        return std::borrow::Cow::Borrowed(file);
    }
    let mut out = file.clone();
    for e in &mut out.elements {
        let mut props: Vec<Placed<Prop>> = Vec::with_capacity(e.props.len());
        let mut used = Vec::new();
        for p in &e.props {
            match &p.value {
                Prop::Use(name) if file.styles.iter().any(|s| &s.path == name) => used.push(name.clone()),
                _ => props.push(p.clone()),
            }
        }
        for name in used {
            let style = file.styles.iter().find(|s| s.path == name).expect("checked above");
            for p in &style.props {
                let fits = p.value.kinds().contains(&e.kind);
                if fits && !props.iter().any(|q| q.value.clashes(&p.value)) {
                    props.push(p.clone());
                }
            }
        }
        e.props = props;
    }
    std::borrow::Cow::Owned(out)
}

/// A problem for each `use` line naming no style of the file (after its imports).
pub(super) fn unknown(file: &UiFile) -> Vec<(usize, super::props::Bad, bool)> {
    let names: Vec<&str> = file.styles.iter().map(|s| s.path.as_str()).collect();
    let mut found = Vec::new();
    for p in file.elements.iter().flat_map(|e| &e.props) {
        if let Prop::Use(name) = &p.value {
            let fix = match names.is_empty() {
                true => "add a 'style NAME' block above the first screen, or import a file with one".to_string(),
                false => format!("use one of: {}", names.join(", ")),
            };
            found.push((p.line, bad("unknown_style", format!("there is no style called '{name}'"), fix), true));
        }
    }
    found
}

/// Reads `file`'s imports (from `dir`, its folder) into it: their fonts
/// (paths made relative to `file`) and styles, a name already there
/// winning. Then the checks that needed them. Problems name the import line.
pub fn import(file: &mut UiFile, dir: &Path) -> Vec<Problem> {
    let mut problems = Vec::new();
    for line in file.imports.clone() {
        let mut seen = Vec::new();
        if let Err((kind, what)) = merge(file, dir, Path::new(""), &line.value, 0, &mut seen) {
            problems.push(Problem {
                line: line.line,
                kind,
                what,
                fix: "fix the imported file or the path".into(),
                error: true,
            });
        }
    }
    if problems.is_empty() {
        problems.extend(whole_checks(file));
    }
    problems
}

/// Puts the fonts and styles of `path` (relative to `under`, itself relative to `dir`) into `file`.
fn merge(
    file: &mut UiFile,
    dir: &Path,
    under: &Path,
    path: &str,
    depth: usize,
    seen: &mut Vec<String>,
) -> Result<(), (&'static str, String)> {
    let relative = under.join(path);
    let full = dir.join(&relative);
    let key = full.to_string_lossy().into_owned();
    if depth >= DEPTH || seen.contains(&key) {
        return Err(("bad_import", format!("import {path} goes round in a circle or more than {DEPTH} deep")));
    }
    seen.push(key.clone());
    let text = crate::assets::read_to_string(&full).map_err(|e| ("missing_file", format!("can't read {key}: {e}")))?;
    let (other, problems) = parse(&text);
    if let Some(p) = problems.iter().find(|p| p.error) {
        return Err(("bad_import", format!("{key} line {}: {}", p.line, p.what)));
    }
    let folder = relative.parent().unwrap_or(Path::new("")).to_path_buf();
    for font in other.fonts {
        if !file.fonts.iter().any(|f| f.value.name == font.value.name) {
            let path = folder.join(&font.value.path).to_string_lossy().replace('\\', "/");
            file.fonts.push(Placed { value: super::FontLine { path, ..font.value }, ..font });
        }
    }
    for style in other.styles {
        if !file.styles.iter().any(|s| s.path == style.path) {
            file.styles.push(style);
        }
    }
    for next in other.imports {
        merge(file, dir, &folder, &next.value, depth + 1, seen)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
lumel ui 1
font body body.ttf
style quiet
  size 13
  text-color 0.5 0.5 0.5
  font body
style loud
  size 20
  color 1 0 0
screen s
  text s/a
    use quiet
    use loud
    size 16
    label \"A\"
  image s/b
    use quiet
";

    #[test]
    fn own_lines_win_then_the_first_style() {
        let (file, problems) = parse(FILE);
        assert!(problems.is_empty(), "{problems:?}");
        let out = expanded(&file);
        let a = &out.elements[1];
        let size = a.get(|p| if let Prop::Size(v) = p { Some(*v) } else { None });
        assert_eq!(size, Some(16.0));
        assert!(a.props.iter().any(|p| p.value == Prop::Color([1.0, 0.0, 0.0, 1.0])));
        assert!(a.props.iter().any(|p| matches!(p.value, Prop::TextColor(_))));
        // A font line doesn't go on an image: left off it.
        assert!(!out.elements[2].props.iter().any(|p| matches!(p.value, Prop::Font(_) | Prop::Size(_))));
    }

    #[test]
    fn format_keeps_use_lines_and_styles() {
        let (file, _) = parse(FILE);
        let text = file.to_text();
        assert!(text.contains("\nstyle quiet\n  text-color 0.5 0.5 0.5\n  font body\n"), "{text}");
        assert!(text.contains("    use quiet\n    use loud\n"), "{text}");
        assert_eq!(parse(&text).0.to_text(), text);
    }

    #[test]
    fn unknown_styles_and_misplaced_lines_are_errors() {
        let (_, problems) = parse("lumel ui 1\nscreen s\n  panel s/p\n    use nothing\n");
        assert!(problems.iter().any(|p| p.kind == "unknown_style" && p.line == 4), "{problems:?}");
        let (_, problems) = parse("lumel ui 1\nscreen s\nstyle late\n");
        assert!(problems.iter().any(|p| p.line == 3 && p.error), "{problems:?}");
        let (_, problems) = parse("lumel ui 1\nstyle a\n  use b\n");
        assert!(problems.iter().any(|p| p.line == 3 && p.error), "{problems:?}");
    }

    #[test]
    fn imports_bring_fonts_and_styles() {
        let dir = std::env::temp_dir().join(format!("lumel-styles-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("theme")).unwrap();
        std::fs::write(dir.join("theme/t.ui"), "lumel ui 1\nfont serif serif.ttf\nstyle h\n  font serif\n  size 18\n")
            .unwrap();
        let main = "lumel ui 1\nimport theme/t.ui\nscreen s\n  text s/t\n    use h\n    label \"T\"\n";
        let (mut file, problems) = parse(main);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(import(&mut file, &dir).is_empty());
        assert_eq!(file.fonts[0].value.path, "theme/serif.ttf");
        let out = expanded(&file);
        assert!(out.elements[1].props.iter().any(|p| p.value == Prop::Size(18.0)));
        let (mut broken, _) = parse("lumel ui 1\nimport nope.ui\nscreen s\n");
        assert_eq!(import(&mut broken, &dir)[0].line, 2);
        std::fs::remove_dir_all(&dir).ok();
    }
}
