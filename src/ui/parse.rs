//! Reading UI files line by line, like scene files: every problem is
//! collected (not only the first), each with its line, what is wrong and the
//! fix, so `check` can list them all. The values on each line are read in
//! `props`; this file owns the structure (header, fonts, elements and their
//! paths, comments) and the checks inside one file (names, parents, fonts,
//! neighbours, labels without a font).

use super::props::{bad, property, Bad};
use super::{Element, FontLine, Kind, Notes, Placed, Problem, Prop, UiFile, VERSION};

/// Reads a UI file. The file holds every line that could be read; it is
/// only usable if none of the problems is an error.
pub fn parse(text: &str) -> (UiFile, Vec<Problem>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = Parser::default();
    for (i, raw) in text.lines().enumerate() {
        parser.line(i + 1, raw);
    }
    parser.finish()
}

/// A line split into its code, its comment and the text between its
/// quotes. A `#` inside quotes, or right before a digit, starts no comment.
pub(super) fn split(raw: &str) -> Result<(String, Option<String>, Option<String>), Bad> {
    let bytes = raw.as_bytes();
    let mut quotes = Vec::new();
    let mut comment = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' {
            quotes.push(i);
        } else if b == b'#' && quotes.len() % 2 == 0 && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            comment = Some(i);
            break;
        }
    }
    let code_end = comment.unwrap_or(raw.len());
    let comment = comment.map(|i| raw[i + 1..].trim().to_string());
    match quotes[..] {
        [] => Ok((raw[..code_end].to_string(), comment, None)),
        [open, close] => {
            let (inside, after) = (&raw[open + 1..close], &raw[close + 1..code_end]);
            if !after.trim().is_empty() {
                return Err(bad("syntax", "nothing may follow a quoted label", "move it to its own line"));
            }
            Ok((raw[..open].to_string(), comment, Some(inside.to_string())))
        }
        [_] => Err(bad("syntax", "a quote is never closed", "end the label with \"")),
        _ => Err(bad("syntax", "a label can't hold a quote mark (\")", "leave the quote marks inside out")),
    }
}

#[derive(Default)]
struct Parser {
    file: UiFile,
    problems: Vec<Problem>,
    pending: Vec<String>,
    header_seen: bool,
}

impl Parser {
    fn report(&mut self, line: usize, (kind, what, fix): Bad, error: bool) {
        self.problems.push(Problem { line, kind, what, fix, error });
    }

    fn line(&mut self, number: usize, raw: &str) {
        let (code, comment, quoted) = match split(raw) {
            Ok(parts) => parts,
            Err(b) => return self.report(number, b, true),
        };
        let words: Vec<&str> = code.split_whitespace().collect();
        if words.is_empty() && quoted.is_none() {
            self.pending.extend(comment);
            return;
        }
        let notes = Notes { above: std::mem::take(&mut self.pending), after: comment };
        if !self.header_seen {
            self.header_seen = true;
            if words.len() >= 2 && words[0].eq_ignore_ascii_case("lumel") && words[1].eq_ignore_ascii_case("ui") {
                self.file.header = notes;
                if let Err(b) = version(&words[2..]) {
                    self.report(number, b, true);
                }
                return;
            }
            self.report(
                number,
                bad("syntax", "a UI file starts with the line 'lumel ui 1'", "add it at the top"),
                true,
            );
        }
        if let Err(b) = self.content(number, &words, quoted.as_deref(), notes) {
            self.report(number, b, true);
        }
    }

    fn content(&mut self, line: usize, words: &[&str], quoted: Option<&str>, notes: Notes) -> Result<(), Bad> {
        let Some(first) = words.first() else {
            return Err(bad("syntax", "a quoted text needs a keyword before it", "write it as label \"TEXT\""));
        };
        let keyword = first.to_ascii_lowercase();
        let args = &words[1..];
        let state_label = super::live::State::ALL.iter().any(|s| s.name() == keyword)
            && args.first().is_some_and(|a| a.eq_ignore_ascii_case("label"));
        if keyword != "label" && keyword != "tip" && !state_label && quoted.is_some() {
            return Err(bad(
                "syntax",
                format!("only a label line takes quoted text, not {keyword}"),
                "remove the quotes",
            ));
        }
        if let Some(kind) = Kind::ALL.into_iter().find(|k| k.name() == keyword) {
            return self.element(kind, line, args, notes);
        }
        match keyword.as_str() {
            "lumel" => Err(bad("syntax", "the 'lumel ui' header can only be the first line", "remove it")),
            // Inside a style block, `font NAME` (one word) is the style's font line.
            "font" if self.file.elements.is_empty() && (self.file.styles.is_empty() || args.len() > 1) => {
                let [name, path @ ..] = args else {
                    return Err(bad("syntax", "this font line doesn't read", "write it as font NAME FILE.ttf"));
                };
                if path.is_empty() || name.contains('/') {
                    return Err(bad("syntax", "this font line doesn't read", "write it as font NAME FILE.ttf"));
                }
                let value = FontLine { name: name.to_string(), path: path.join(" ") };
                self.file.fonts.push(Placed { line, notes, value });
                Ok(())
            }
            "sound" if self.file.elements.is_empty() => {
                let value = crate::audio::read_cue(args)?;
                self.file.sounds.push(Placed { line, notes, value });
                Ok(())
            }
            "bus" if self.file.elements.is_empty() => {
                let value = crate::audio::read_bus(args)?;
                self.file.buses.push(Placed { line, notes, value });
                Ok(())
            }
            "import" if self.file.elements.is_empty() => {
                if args.is_empty() {
                    return Err(bad("syntax", "this import line doesn't read", "write it as import FILE.ui"));
                }
                self.file.imports.push(Placed { line, notes, value: args.join(" ") });
                Ok(())
            }
            "style" if self.file.elements.is_empty() => {
                let [name] = args else {
                    return Err(bad(
                        "syntax",
                        "a style needs one name with no spaces",
                        "write it like 'style heading'",
                    ));
                };
                if name.contains('/') {
                    return Err(bad("syntax", "a style's name has no '/'", "write it like 'style heading'"));
                }
                if let Some(first) = self.file.styles.iter().find(|s| s.path == *name) {
                    let what = format!("two styles are called '{name}' (the other is on line {})", first.line);
                    return Err(bad("duplicate_name", what, "rename one"));
                }
                let style = Element { kind: Kind::Panel, path: name.to_string(), line, notes, props: Vec::new() };
                self.file.styles.push(style);
                Ok(())
            }
            "import" | "style" => {
                let what = format!("'{keyword}' lines go above the first screen");
                Err(bad("syntax", what, "move it up, next to the font lines"))
            }
            _ if self.file.elements.is_empty() && !self.file.styles.is_empty() => {
                let value = property(&keyword, args, quoted)?;
                if matches!(value, Prop::Use(_)) {
                    return Err(bad("syntax", "a style can't use another style", "copy the lines it needs"));
                }
                let style = self.file.styles.last_mut().expect("checked above");
                if let Some(first) = style.props.iter().find(|p| p.value.clashes(&value)) {
                    let what =
                        format!("{keyword} is set twice in style '{}' (first on line {})", style.path, first.line);
                    return Err(bad("duplicate_property", what, format!("keep one {keyword} line")));
                }
                style.props.push(Placed { line, notes, value });
                Ok(())
            }
            _ => {
                let Some(element) = self.file.elements.last_mut() else {
                    let what = format!("'{keyword}' must be inside a screen or element");
                    return Err(bad("syntax", what, "start one above it with 'screen NAME'"));
                };
                let value = property(&keyword, args, quoted)?;
                if !value.kinds().contains(&element.kind) {
                    let kinds: Vec<&str> = value.kinds().iter().map(|k| k.name()).collect();
                    let what = format!("{keyword} doesn't go on a {} ('{}')", element.kind.name(), element.path);
                    return Err(bad("wrong_kind", what, format!("it goes on a {}", kinds.join(" or "))));
                }
                if let Some(first) = element.props.iter().find(|p| p.value.clashes(&value)) {
                    let what = format!("{keyword} is set twice in '{}' (first on line {})", element.path, first.line);
                    return Err(bad("duplicate_property", what, format!("keep one {keyword} line")));
                }
                element.props.push(Placed { line, notes, value });
                Ok(())
            }
        }
    }

    fn element(&mut self, kind: Kind, line: usize, args: &[&str], notes: Notes) -> Result<(), Bad> {
        let example = if kind == Kind::Screen { "screen menu" } else { "button menu/list/play" };
        let [path] = args else {
            let what = format!("{} needs one path with no spaces", kind.name());
            return Err(bad("syntax", what, format!("write it like '{example}'")));
        };
        let parts: Vec<&str> = path.split('/').collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(bad("syntax", format!("'{path}' has an empty part"), format!("write it like '{example}'")));
        }
        match (kind, parts.len()) {
            (Kind::Screen, 1) => {}
            (Kind::Screen, _) => {
                return Err(bad("syntax", "a screen's name has no '/'", "write it like 'screen menu'"))
            }
            (_, 1) => {
                let what = format!("'{path}' needs its screen and parents before its name");
                return Err(bad("syntax", what, format!("write it like '{} menu/{path}'", kind.name())));
            }
            _ => {
                let parent = &path[..path.rfind('/').expect("two parts or more")];
                match self.file.elements.iter().find(|e| e.path == parent) {
                    Some(p) if p.kind.holds() => {}
                    Some(p) => {
                        let what = format!("'{parent}' is a {}, which can't hold '{path}'", p.kind.name());
                        return Err(bad("bad_parent", what, "put it in a screen or a panel"));
                    }
                    None => {
                        let what = format!("'{path}' needs '{parent}' above it, but there is none");
                        return Err(bad("bad_parent", what, format!("add '{parent}' above, or fix the path")));
                    }
                }
            }
        }
        self.file.elements.push(Element { kind, path: path.to_string(), line, notes, props: Vec::new() });
        Ok(())
    }

    /// The checks across lines, then every problem in line order.
    fn finish(mut self) -> (UiFile, Vec<Problem>) {
        if !self.header_seen {
            let b = bad("syntax", "the file is empty; a UI file starts with 'lumel ui 1'", "add that line");
            self.report(1, b, true);
        }
        self.file.tail = std::mem::take(&mut self.pending);
        // With imports, fonts and styles are only known once those are read (`styles::import`).
        let whole = self.file.imports.is_empty();
        let found = checks(&super::styles::expanded(&self.file), whole);
        for (line, b, error) in found {
            self.report(line, b, error);
        }
        self.problems.sort_by_key(|p| p.line);
        (self.file, self.problems)
    }
}

/// The checks that need every font and style: after a file's imports are read in.
pub(super) fn whole_checks(file: &UiFile) -> Vec<Problem> {
    let found = checks(&super::styles::expanded(file), true);
    let font_or_style = |b: &Bad| matches!(b.0, "unknown_font" | "no_font" | "unknown_style");
    let found = found.into_iter().filter(|(_, b, _)| font_or_style(b));
    found.map(|(line, (kind, what, fix), error)| Problem { line, kind, what, fix, error }).collect()
}

/// Names, fonts, styles, neighbours and screens named by actions, inside
/// one file (with its styles' lines put on its elements); `whole`: every
/// font and style is known (else those are checked after the imports).
fn checks(file: &UiFile, whole: bool) -> Vec<(usize, Bad, bool)> {
    let mut found = sound_checks(file);
    if whole {
        found.extend(super::styles::unknown(file));
    }
    for (i, font) in file.fonts.iter().enumerate() {
        if let Some(first) = file.fonts[..i].iter().find(|f| f.value.name == font.value.name) {
            let what = format!("two fonts are called '{}' (the other is on line {})", font.value.name, first.line);
            found.push((font.line, bad("duplicate_name", what, "rename one"), true));
        }
    }
    for (i, e) in file.elements.iter().enumerate() {
        let same_name = |o: &&Element| o.screen() == e.screen() && o.name() == e.name();
        if let Some(first) = file.elements[..i].iter().find(same_name) {
            let what =
                format!("'{}' and '{}' (line {}) have the same name in one screen", e.path, first.path, first.line);
            found.push((e.line, bad("duplicate_name", what, "rename one: names are unique within a screen"), true));
        }
        for p in &e.props {
            match &p.value {
                Prop::Font(name) | Prop::HintFont(name)
                    if whole && !file.fonts.iter().any(|f| &f.value.name == name) =>
                {
                    let names: Vec<&str> = file.fonts.iter().map(|f| f.value.name.as_str()).collect();
                    let fix = match names.is_empty() {
                        true => "declare it at the top: font NAME FILE.ttf".to_string(),
                        false => format!("use one of: {}, or declare it at the top", names.join(", ")),
                    };
                    found.push((p.line, bad("unknown_font", format!("there is no font called '{name}'"), fix), true));
                }
                Prop::Neighbour(side, name) => match find(file, e.screen(), name) {
                    Some(target) if target.screen() != e.screen() => {
                        let what = format!(
                            "{} names '{}', in another screen; focus stays inside '{}'",
                            side.name(),
                            target.path,
                            e.screen()
                        );
                        found.push((p.line, bad("bad_neighbour", what, "name a button in this screen"), true));
                    }
                    Some(target) if target.kind == super::Kind::Button => {}
                    Some(target) => {
                        let what = format!(
                            "{} names '{}', a {}; focus only goes to buttons",
                            side.name(),
                            target.path,
                            target.kind.name()
                        );
                        found.push((p.line, bad("bad_neighbour", what, "name a button"), true));
                    }
                    None => {
                        let what =
                            format!("{} names '{name}', but '{}' has no element by that name", side.name(), e.screen());
                        found.push((
                            p.line,
                            bad("bad_neighbour", what, "write the name of a button in this screen"),
                            true,
                        ));
                    }
                },
                Prop::Press(a) | Prop::Back(a) => {
                    if let Some(screen) = named_screen(a).filter(|s| !has_screen(file, s)) {
                        let what = format!("'{a}' names the screen '{screen}', which is not in this file");
                        let fix = "it must be in another UI file of the scene, or fix the name";
                        found.push((p.line, bad("unknown_screen", what, fix), false));
                    }
                }
                _ => {}
            }
        }
        let stops: Vec<usize> = e.props.iter().filter(|p| matches!(p.value, Prop::Stop(..))).map(|p| p.line).collect();
        let gradient = e.props.iter().find(|p| matches!(p.value, Prop::Gradient(_)));
        match (gradient, stops.len()) {
            (None, 0) => {}
            (None, _) => found.push((
                stops[0],
                bad(
                    "lonely_stop",
                    format!("'{}' has stop lines but no gradient line", e.path),
                    "add gradient ANGLE above them",
                ),
                true,
            )),
            (Some(g), n) if !(2..=super::shape::STOPS).contains(&n) => found.push((
                g.line,
                bad(
                    "gradient_stops",
                    format!(
                        "the gradient of '{}' has {n} stop lines, but it needs 2 to {}",
                        e.path,
                        super::shape::STOPS
                    ),
                    "write stop AT R G B [A] lines after it, 2 to 8 of them",
                ),
                true,
            )),
            _ => {}
        }
        let labelled = e.get(|p| if let Prop::Label(l) = p { Some(l.clone()) } else { None }).is_some();
        if whole && e.kind.says() && labelled && font_of(file, e).is_none() {
            let what = format!("'{}' has a label but no font: none is set on it or above it", e.path);
            let fix = "add 'font NAME' to it or to its screen (fonts are declared at the top)";
            found.push((e.line, bad("no_font", what, fix), true));
        }
    }
    found
}

/// Cue names inside one file: unique, and every sound or `play` naming one of them.
fn sound_checks(file: &UiFile) -> Vec<(usize, Bad, bool)> {
    let mut found = crate::scene_file::bus_checks(&file.buses, file.sounds.iter().map(|c| (c.line, &c.value)));
    let has = |name: &str| file.sounds.iter().any(|c| c.value.name.eq_ignore_ascii_case(name));
    for (i, cue) in file.sounds.iter().enumerate() {
        if let Some(first) = file.sounds[..i].iter().find(|c| c.value.name.eq_ignore_ascii_case(&cue.value.name)) {
            let what = format!("two cues are called '{}' (the other is on line {})", cue.value.name, first.line);
            found.push((cue.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
    }
    for p in file.elements.iter().flat_map(|e| &e.props) {
        use crate::control::command::Command;
        let (Prop::Press(super::Action::Do(c)) | Prop::Back(super::Action::Do(c)) | Prop::On(_, super::Action::Do(c))) =
            &p.value
        else {
            continue;
        };
        let cue = match c {
            Command::PlaySound(s) => &s.cue,
            Command::StopSound { cue, .. } => cue,
            _ => continue,
        };
        if !has(cue) {
            let names: Vec<&str> = file.sounds.iter().map(|c| c.value.name.as_str()).collect();
            let hint = crate::script::did_you_mean(cue, names.iter().copied());
            let fix = match names.is_empty() {
                true => "declare it at the top of this file: sound NAME FILE.wav".to_string(),
                false => format!("use one of: {}, or declare it at the top of this file", names.join(", ")),
            };
            let what = format!("there is no cue called '{cue}' in this file{hint}");
            found.push((p.line, bad("unknown_cue", what, fix), true));
        }
    }
    found
}

/// The screen an action shows, hides or toggles.
pub(super) fn named_screen(action: &super::Action) -> Option<&str> {
    match action {
        super::Action::Show(s) | super::Action::Hide(s) | super::Action::Toggle(s) => Some(s),
        _ => None,
    }
}

pub(super) fn has_screen(file: &UiFile, name: &str) -> bool {
    file.elements.iter().any(|e| e.kind == Kind::Screen && e.path == name)
}

/// The element `name` names from inside `screen`: a whole path, or a name in that screen.
pub(super) fn find<'a>(file: &'a UiFile, screen: &str, name: &str) -> Option<&'a Element> {
    match name.contains('/') {
        true => file.elements.iter().find(|e| e.path == name),
        false => file.elements.iter().find(|e| e.screen() == screen && e.name() == name),
    }
}

/// The font name an element uses: its own `font` line or the nearest above it.
pub(super) fn font_of<'a>(file: &'a UiFile, e: &'a Element) -> Option<&'a str> {
    inherited(file, e, |p| if let Prop::Font(f) = p { Some(f.as_str()) } else { None })
}

/// The first value `pick` finds on `e` or on its parents, nearest first.
pub(super) fn inherited<'a, T>(file: &'a UiFile, e: &'a Element, pick: impl Fn(&'a Prop) -> Option<T>) -> Option<T> {
    let mut at = Some(e);
    while let Some(element) = at {
        if let Some(v) = element.props.iter().find_map(|p| pick(&p.value)) {
            return Some(v);
        }
        at = element.parent().and_then(|parent| file.elements.iter().find(|o| o.path == parent));
    }
    None
}

fn version(args: &[&str]) -> Result<(), Bad> {
    match args {
        [n] => match n.parse::<u32>() {
            Ok(VERSION) => Ok(()),
            Ok(v) if v > VERSION => Err(bad(
                "version",
                format!("this is a version {v} UI file, but this lumel reads version {VERSION}"),
                "update lumel",
            )),
            _ => Err(bad("version", format!("'{n}' is not a UI version"), format!("write 'lumel ui {VERSION}'"))),
        },
        _ => Err(bad("version", "the header needs one version number", format!("write 'lumel ui {VERSION}'"))),
    }
}
