//! Writing UI files in one fixed order: the header, the fonts, then the
//! elements in file order (a blank line before each screen, each element
//! indented by its depth), their lines in [`Prop::rank`] order, comments kept
//! with their lines. Numbers are Rust's shortest text that reads back to the
//! same `f32`, so writing what was read from a written file gives the same bytes.

use super::{Align, Direction, InputMode, Kind, Notes, Prop, Scale, UiFile, VERSION};

impl UiFile {
    /// The file as text, in the fixed order (what `lumel format` saves).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        line(&mut out, "", &format!("lumel ui {VERSION}"), &self.header);
        for import in &self.imports {
            line(&mut out, "", &format!("import {}", import.value), &import.notes);
        }
        for font in &self.fonts {
            line(&mut out, "", &format!("font {} {}", font.value.name, font.value.path), &font.notes);
        }
        for bus in &self.buses {
            line(&mut out, "", &format!("bus {}", bus.value.text()), &bus.notes);
        }
        for cue in &self.sounds {
            line(&mut out, "", &format!("sound {}", cue.value.text()), &cue.notes);
        }
        for style in &self.styles {
            out.push('\n');
            line(&mut out, "", &format!("style {}", style.path), &style.notes);
            let mut props: Vec<_> = style.props.iter().collect();
            props.sort_by_key(|p| p.value.rank());
            for p in props {
                line(&mut out, "  ", &prop_text(&p.value), &p.notes);
            }
        }
        for e in &self.elements {
            if e.kind == Kind::Screen {
                out.push('\n');
            }
            let indent = "  ".repeat(e.depth());
            line(&mut out, &indent, &format!("{} {}", e.kind.name(), e.path), &e.notes);
            let mut props: Vec<_> = e.props.iter().collect();
            props.sort_by_key(|p| p.value.rank()); // stable: press lines keep their order
            let indent = "  ".repeat(e.depth() + 1);
            for p in props {
                line(&mut out, &indent, &prop_text(&p.value), &p.notes);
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
}

fn comment(text: &str) -> String {
    if text.is_empty() {
        "#".into()
    } else {
        format!("# {text}")
    }
}

fn line(out: &mut String, indent: &str, text: &str, notes: &Notes) {
    for above in &notes.above {
        *out += &format!("{indent}{}\n", comment(above));
    }
    *out += &format!("{indent}{text}");
    if let Some(after) = &notes.after {
        *out += &format!("  {}", comment(after));
    }
    out.push('\n');
}

fn color(c: &[f32; 4]) -> String {
    match c[3] == 1.0 {
        true => format!("{} {} {}", c[0], c[1], c[2]),
        false => format!("{} {} {} {}", c[0], c[1], c[2], c[3]),
    }
}

pub(super) fn prop_text(p: &Prop) -> String {
    let rest = match p {
        Prop::Anchor { point, x, y } if x.to_bits() == 0 && y.to_bits() == 0 => point.name().to_string(),
        Prop::Anchor { point, x, y } => format!("{} {x} {y}", point.name()),
        Prop::Scale(Scale::Width) => "width".into(),
        Prop::Scale(Scale::Height) => "height".into(),
        Prop::Scale(Scale::Fixed) => "fixed".into(),
        Prop::Scale(Scale::Dpi) => "dpi".into(),
        Prop::Percent(_, v) => format!("{v}%"),
        Prop::ShowWidth([lo, hi]) if *hi >= 100_000.0 => format!("{lo}"),
        Prop::ShowWidth([lo, hi]) => format!("{lo} {hi}"),
        Prop::Input(InputMode::Ui) => "ui".into(),
        Prop::Input(InputMode::Game) => "game".into(),
        Prop::Input(InputMode::Both) => "both".into(),
        Prop::Pause(true) => "on".into(),
        Prop::Pause(false) => "off".into(),
        Prop::Shown => return "shown".into(),
        Prop::Back(a) | Prop::Press(a) => a.to_string(),
        Prop::Layout(Direction::Column) => "column".into(),
        Prop::Layout(Direction::Row) => "row".into(),
        Prop::Layout(Direction::Wrap) => "wrap".into(),
        Prop::Width(v)
        | Prop::Height(v)
        | Prop::MinWidth(v)
        | Prop::MinHeight(v)
        | Prop::Gap(v)
        | Prop::Grow(v)
        | Prop::Size(v) => format!("{v}"),
        Prop::ShareWhole(true) => "whole".into(),
        Prop::ShareWhole(false) => "spare".into(),
        Prop::Padding([t, r, b, l]) if t == r && r == b && b == l => format!("{t}"),
        Prop::Padding([t, r, b, l]) if t == b && r == l => format!("{t} {r}"),
        Prop::Padding([t, r, b, l]) => format!("{t} {r} {b} {l}"),
        Prop::Align(a) => match a {
            Align::Start => "start",
            Align::Center => "center",
            Align::End => "end",
            Align::Stretch => "stretch",
        }
        .into(),
        Prop::Color(c) | Prop::FocusColor(c) | Prop::HintColor(c) | Prop::TextColor(c) | Prop::Scrollbar(c) => color(c),
        Prop::Pin(name, [0.0, 0.0, 0.0]) => name.clone(),
        Prop::Pin(name, [x, y, z]) => format!("{name} {x} {y} {z}"),
        Prop::Repeat(name, n) if *n == super::repeat::DEFAULT => name.clone(),
        Prop::Repeat(name, n) => format!("{name} {n}"),
        Prop::Window([rows, height]) => format!("{rows} {height}"),
        Prop::Scroll(true) | Prop::Hidden(true) | Prop::View(true) | Prop::Focusable(true) => "on".into(),
        Prop::Scroll(false) | Prop::Hidden(false) | Prop::View(false) | Prop::Focusable(false) => "off".into(),
        Prop::Use(name) => name.clone(),
        Prop::Font(name) | Prop::HintFont(name) | Prop::Neighbour(_, name) | Prop::File(name) | Prop::Edit(name) => {
            name.clone()
        }
        Prop::Label(text) | Prop::Tip(text) => format!("\"{text}\""),
        Prop::TipDelay(seconds) | Prop::DoubleClick(seconds) => format!("{seconds}"),
        other => super::look::text(other)
            .or_else(|| super::live::text(other))
            .expect("every other line is a look or dynamic line"),
    };
    format!("{} {rest}", p.keyword())
}
