//! Reading the values on one line of a UI file: numbers, colors, labels,
//! actions and every property, each checked against its range. A bad value
//! comes back as a [`Bad`]: its problem kind, what is wrong and the fix, as
//! in scene files. Numbers are read straight as `f32`, so written text reads
//! back exactly.

use super::{Action, Align, Anchor, Direction, InputMode, Prop, Scale, Side, TEXT_SIZES, VALUES};

/// Largest size, gap, padding or offset accepted, in pixels at 1920x1080.
const MAX_PIXELS: f32 = 100_000.0;
/// Largest text size accepted, in pixels at 1920x1080.
const MAX_TEXT: f32 = 1000.0;

/// What is wrong with a line: its problem kind, what, and the fix.
pub(super) type Bad = (&'static str, String, String);

pub(super) fn bad(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Bad {
    (kind, what.into(), fix.into())
}

/// How each keyword is written, for error messages.
pub(super) fn usage(keyword: &str) -> &'static str {
    match keyword {
        "anchor" => {
            "anchor POINT or anchor POINT X Y (POINT: top-left, top, top-right, left, center, right, \
                     bottom-left, bottom, bottom-right)"
        }
        "scale" => "scale height, scale width, scale fixed or scale dpi",
        "show-width" => "show-width MIN [MAX] (picture pixels)",
        "scroll" => "scroll on or scroll off",
        "focusable" => "focusable on or focusable off",
        "use" => "use STYLE (a style block's name)",
        "tip" => "tip \"TEXT\" (values like {item} allowed)",
        "tip-delay" => "tip-delay SECONDS (0 to 60)",
        "double-click" => "double-click SECONDS (0 to 10)",
        "hidden" => "hidden on or hidden off (or hidden {NAME})",
        "view" => "view on or view off",
        "edit" => "edit NAME (a value name: letters, digits and _)",
        "repeat" => "repeat LIST or repeat LIST N (a list value's name; N rows at most, 1 to 500, default 50)",
        "window" => "window ROWS HEIGHT (rows the list stands for, each HEIGHT pixels; ROWS may be {NAME})",
        "pin" => "pin OBJECT or pin OBJECT X Y Z (a scene object's name, metres above it)",
        "scrollbar" => "scrollbar R G B [A] (each 0 to 1)",
        "input" => "input ui, input game or input both",
        "pause" => "pause on or pause off",
        "back" | "press" => {
            "an action: show SCREEN, hide SCREEN, toggle SCREEN, back, pause, resume, restart, quit, \
                             scene FILE.scene, text-size N|+N|-N, camera NAME, sensitivity DEGREES, \
                             invert-y on|off, or a command (play-sound CUE, set bus NAME volume V...)"
        }
        "layout" => "layout column or layout row",
        "width" | "height" | "min-width" | "min-height" | "gap" => "a number of pixels, like 24",
        "share" => "share spare or share whole",
        "padding" => "padding N, padding V H or padding T R B L",
        "align" => "align start, center, end or stretch",
        "grow" => "grow N (0 or more)",
        "color" | "focus-color" | "hint-color" | "text-color" => "R G B or R G B A (each 0 to 1)",
        "font" | "hint-font" => "font NAME (a font line's name)",
        "size" => "size PX (above 0, at most 1000)",
        "label" => "label \"TEXT\" (values like {score} allowed)",
        "file" => "file FILE.png",
        "up" | "down" | "left" | "right" => "a button's name or path",
        other => super::look::usage(other).or(super::live::usage(other)).unwrap_or("the keyword alone"),
    }
}

fn wrong(keyword: &str) -> Bad {
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {keyword} {}", usage(keyword)))
}

fn number(s: &str) -> Result<f32, Bad> {
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(bad("syntax", format!("'{s}' is not a number"), "write a number like 24")),
    }
}

/// `v` if `ok`, else an out-of-range problem saying what `range` it must be in.
fn limit(v: f32, ok: bool, what: &str, range: &str) -> Result<f32, Bad> {
    if ok {
        Ok(v)
    } else {
        Err(bad("out_of_range", format!("{what} is {v}, but it must be {range}"), format!("use a value {range}")))
    }
}

fn pixels(s: &str, what: &str) -> Result<f32, Bad> {
    number(s).and_then(|v| limit(v, (0.0..=MAX_PIXELS).contains(&v), what, &format!("from 0 to {MAX_PIXELS}")))
}

fn color(args: &[&str], keyword: &str) -> Result<[f32; 4], Bad> {
    let channel = |s: &str| number(s).and_then(|v| limit(v, (0.0..=1.0).contains(&v), "a color", "from 0 to 1"));
    match args {
        [r, g, b] => Ok([channel(r)?, channel(g)?, channel(b)?, 1.0]),
        [r, g, b, a] => Ok([channel(r)?, channel(g)?, channel(b)?, channel(a)?]),
        _ => Err(wrong(keyword)),
    }
}

/// One word from `words`, ignoring case.
fn pick<T: Copy>(word: &str, words: &[(&str, T)], keyword: &str) -> Result<T, Bad> {
    words.iter().find(|(w, _)| w.eq_ignore_ascii_case(word)).map(|&(_, v)| v).ok_or_else(|| wrong(keyword))
}

/// A one-word name (no spaces, no slashes).
fn name(args: &[&str], keyword: &str) -> Result<String, Bad> {
    match args {
        [n] if !n.contains('/') || matches!(keyword, "up" | "down" | "left" | "right") => Ok(n.to_string()),
        _ => Err(wrong(keyword)),
    }
}

/// A property line: its lowercase keyword and the words after it. `quoted`
/// is the text between the line's quotes, for `label`.
pub(super) fn property(keyword: &str, args: &[&str], quoted: Option<&str>) -> Result<Prop, Bad> {
    if let Some(dynamic) = super::live::prop(keyword, args, quoted) {
        return dynamic;
    }
    // Retired for the general lines (refused before the match, so not lines the help lists).
    if keyword == "press-sound" || keyword == "focus-sound" {
        let cue = args.join(" ");
        return Err(match keyword {
            "press-sound" => bad(
                "retired",
                "press-sound is now a press line that runs play-sound",
                format!("write it as press play-sound {cue} (above the button's other press lines)"),
            ),
            _ => bad(
                "retired",
                "focus-sound is now an on focus line that runs play-sound",
                format!("write it as on focus play-sound {cue}"),
            ),
        });
    }
    let alone = |p: Prop| if args.is_empty() { Ok(p) } else { Err(wrong(keyword)) };
    let one = || match args {
        [w] => Ok(*w),
        _ => Err(wrong(keyword)),
    };
    let on_off = || pick(one()?, &[("on", true), ("off", false)], keyword);
    Ok(match keyword {
        "anchor" => {
            let anchors = Anchor::ALL.map(|a| (a.name(), a));
            match args {
                [p] => Prop::Anchor { point: pick(p, &anchors, keyword)?, x: 0.0, y: 0.0 },
                [p, x, y] => {
                    let offset =
                        |s: &str| number(s).and_then(|v| limit(v, v.abs() <= MAX_PIXELS, "an offset", "within 100000"));
                    Prop::Anchor { point: pick(p, &anchors, keyword)?, x: offset(x)?, y: offset(y)? }
                }
                _ => return Err(wrong(keyword)),
            }
        }
        "scale" => Prop::Scale(pick(
            one()?,
            &[("height", Scale::Height), ("width", Scale::Width), ("fixed", Scale::Fixed), ("dpi", Scale::Dpi)],
            keyword,
        )?),
        "input" => Prop::Input(pick(
            one()?,
            &[("ui", InputMode::Ui), ("game", InputMode::Game), ("both", InputMode::Both)],
            keyword,
        )?),
        "pause" => Prop::Pause(on_off()?),
        "shown" => alone(Prop::Shown)?,
        "back" => Prop::Back(action(args)?),
        "press" => Prop::Press(action(args)?),
        "layout" => Prop::Layout(pick(
            one()?,
            &[("column", Direction::Column), ("row", Direction::Row), ("wrap", Direction::Wrap)],
            keyword,
        )?),
        "width" | "height" if one()?.ends_with('%') => {
            let v = number(one()?.trim_end_matches('%'))?;
            let v = limit(v, (0.0..=100.0).contains(&v), &format!("a {keyword}"), "from 0% to 100%")?;
            Prop::Percent(usize::from(keyword == "height"), v)
        }
        "width" => Prop::Width(pixels(one()?, "a width")?),
        "height" => Prop::Height(pixels(one()?, "a height")?),
        "show-width" => {
            let p = |s: &str| pixels(s, "a show-width");
            match args {
                [lo] => Prop::ShowWidth([p(lo)?, MAX_PIXELS]),
                [lo, hi] => Prop::ShowWidth([p(lo)?, p(hi)?]),
                _ => return Err(wrong(keyword)),
            }
        }
        "min-width" => Prop::MinWidth(pixels(one()?, "a min-width")?),
        "min-height" => Prop::MinHeight(pixels(one()?, "a min-height")?),
        "pin" => match args {
            [name] => Prop::Pin(name.to_string(), [0.0; 3]),
            [name, x, y, z] => {
                let m =
                    |s: &str| number(s).and_then(|v| limit(v, v.abs() <= MAX_PIXELS, "a pin offset", "within 100000"));
                Prop::Pin(name.to_string(), [m(x)?, m(y)?, m(z)?])
            }
            _ => return Err(wrong(keyword)),
        },
        "repeat" => {
            let value_name = |n: &str| {
                let ok = !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                ok.then(|| n.to_string()).ok_or_else(|| wrong(keyword))
            };
            let most = |s: &str| {
                s.parse::<u16>().ok().filter(|n| (1..=super::repeat::MOST).contains(n)).ok_or_else(|| {
                    bad("out_of_range", format!("repeat {s} is out of range"), "repeat at most 1 to 500 times")
                })
            };
            match args {
                [name] => Prop::Repeat(value_name(name)?, super::repeat::DEFAULT),
                [name, n] => Prop::Repeat(value_name(name)?, most(n)?),
                _ => return Err(wrong(keyword)),
            }
        }
        "window" => {
            let n = |s: &str, lo: f32, hi: f32| s.parse::<f32>().ok().filter(|v| (lo..=hi).contains(v));
            match args {
                [rows, height] => match (n(rows, 0.0, 1_000_000.0), n(height, 1.0, 1000.0)) {
                    (Some(r), Some(h)) => Prop::Window([r.floor(), h]),
                    _ => {
                        let what = format!("window {rows} {height} is out of range");
                        return Err(bad("out_of_range", what, "rows 0 to 1000000, a row 1 to 1000 pixels high"));
                    }
                },
                _ => return Err(wrong(keyword)),
            }
        }
        "edit" => {
            let name = one()?;
            // In a repeat's row `{index}` is the row's number: `edit size_{index}`.
            let plain = name.replace("{index}", "1");
            let ok = plain.len() <= 64 && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !ok {
                return Err(wrong(keyword));
            }
            Prop::Edit(name.to_string())
        }
        "use" => Prop::Use(name(args, keyword)?),
        "hidden" => Prop::Hidden(on_off()?),
        "view" => Prop::View(on_off()?),
        "scroll" => Prop::Scroll(on_off()?),
        "scrollbar" => Prop::Scrollbar(color(args, keyword)?),
        "focusable" => Prop::Focusable(on_off()?),
        "share" => Prop::ShareWhole(pick(one()?, &[("whole", true), ("spare", false)], keyword)?),
        "gap" => Prop::Gap(pixels(one()?, "a gap")?),
        "padding" => {
            let p = |s: &str| pixels(s, "padding");
            Prop::Padding(match args {
                [a] => [p(a)?; 4],
                [v, h] => [p(v)?, p(h)?, p(v)?, p(h)?],
                [t, r, b, l] => [p(t)?, p(r)?, p(b)?, p(l)?],
                _ => return Err(wrong(keyword)),
            })
        }
        "align" => Prop::Align(pick(
            one()?,
            &[("start", Align::Start), ("center", Align::Center), ("end", Align::End), ("stretch", Align::Stretch)],
            keyword,
        )?),
        "grow" => Prop::Grow(number(one()?).and_then(|v| limit(v, (0.0..=1000.0).contains(&v), "grow", "0 to 1000"))?),
        "color" => Prop::Color(color(args, keyword)?),
        "focus-color" => Prop::FocusColor(color(args, keyword)?),
        "hint-color" => Prop::HintColor(color(args, keyword)?),
        "text-color" => Prop::TextColor(color(args, keyword)?),
        "font" => Prop::Font(name(args, keyword)?),
        "hint-font" => Prop::HintFont(name(args, keyword)?),
        "size" => Prop::Size(
            number(one()?).and_then(|v| limit(v, v > 0.0 && v <= MAX_TEXT, "size", "above 0 and at most 1000"))?,
        ),
        "label" => Prop::Label(label(quoted.ok_or_else(|| wrong(keyword))?)?),
        "tip" => Prop::Tip(label(quoted.ok_or_else(|| wrong(keyword))?)?),
        "tip-delay" => {
            Prop::TipDelay(number(one()?).and_then(|v| limit(v, (0.0..=60.0).contains(&v), keyword, "0 to 60"))?)
        }
        "double-click" => {
            Prop::DoubleClick(number(one()?).and_then(|v| limit(v, (0.0..=10.0).contains(&v), keyword, "0 to 10"))?)
        }
        "file" if !args.is_empty() => Prop::File(args.join(" ")),
        "file" => return Err(wrong(keyword)),
        "up" | "down" | "left" | "right" => {
            let side = Side::ALL.into_iter().find(|s| s.name() == keyword).expect("one of the four");
            Prop::Neighbour(side, name(args, keyword)?)
        }
        other => super::look::look(other, args)?,
    })
}

/// A label's text: every `{value}` must be one of [`VALUES`] or a name a
/// script may set (`set_value`: letters, digits and `_`), or a list's item
/// (`NAME.K`).
fn label(text: &str) -> Result<String, Bad> {
    // A repeat row's `{index}` may sit inside a name (`{kinds.{index}}`): read as row 1.
    let plain = text.replace("{index}", "1");
    let mut rest = plain.as_str();
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            return Err(bad("syntax", format!("'{{' in \"{text}\" is never closed"), "close it with '}'"));
        };
        let value = &rest[open + 1..open + close];
        let word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let named = match value.split_once('.') {
            Some((list, k)) => word(list) && !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()),
            None => word(value),
        };
        if let Some(pattern) = value.strip_prefix("time:") {
            if pattern.is_empty() {
                let what = format!("'{{time:}}' in \"{text}\" has no pattern");
                return Err(bad("syntax", what, "write a pattern like {time:m:ss.ff} or {time:h:mm:ss}"));
            }
        } else if let Some(hex) = value.strip_prefix("U+") {
            if code_point(hex).is_none() {
                let what = format!("'{{{value}}}' in \"{text}\" is not a character");
                return Err(bad("bad_character", what, "write a code point in hex, like {U+E037} or {U+2713}"));
            }
        } else if !VALUES.contains(&value) && !named {
            let what = format!("unknown value '{{{value}}}' in \"{text}\"");
            let fix = format!("use one of: {{{}}}, or a name a script sets with set_value", VALUES.join("}, {"));
            return Err(bad("unknown_value", what, fix));
        }
        rest = &rest[open + close + 1..];
    }
    if rest.contains('}') {
        return Err(bad("syntax", format!("'}}' in \"{text}\" has no '{{' before it"), "remove it"));
    }
    Ok(text.to_string())
}

/// The character with code point `hex` (1 to 6 hex digits), if there is one.
pub(super) fn code_point(hex: &str) -> Option<char> {
    let ok = (1..=6).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| u32::from_str_radix(hex, 16).ok()).flatten().and_then(char::from_u32)
}

/// A label with every `{U+HEX}` turned into its character (any glyph of any font: icons).
pub(super) fn characters(label: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(label.len()), label);
    while let Some(open) = rest.find("{U+") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 3..];
        match after.split_once('}').and_then(|(hex, tail)| code_point(hex).map(|c| (c, tail))) {
            Some((c, tail)) => (out.push(c), rest = tail),
            None => (out.push_str("{U+"), rest = after),
        };
    }
    out.push_str(rest);
    out
}

/// A command action (`control::command`).
fn command(word: &str, rest: &[&str]) -> Result<Action, Bad> {
    Ok(Action::Do(crate::control::command::Command::parse(word, rest)?))
}

/// The words of an action (after `press` or `back`).
pub(super) fn action(args: &[&str]) -> Result<Action, Bad> {
    let unknown = |what: String| bad("unknown_action", what, format!("use {}", usage("press")));
    let Some((word, rest)) = args.split_first() else { return Err(unknown("an action is missing".into())) };
    let word = word.to_ascii_lowercase();
    // The old name, refused before the match (so not an action the help lists).
    if word == "level" {
        return Err(bad("syntax", "levels are now scenes: this action is scene FILE", "write it as scene FILE.scene"));
    }
    // Retired for the commands every file shares (`control::command`).
    if word == "play" {
        let fix = format!("write it as play-sound {}", rest.join(" "));
        return Err(bad("retired", "the play action is now the play-sound command", fix.trim_end().to_string()));
    }
    if word == "volume" {
        let general = "write it as set bus NAME volume V (0 to 1) or add bus NAME volume -0.1";
        let fix = match rest {
            [bus, n] => match n.parse::<f32>() {
                Ok(p) if n.starts_with(['+', '-']) => format!("write it as add bus {bus} volume {}", p / 100.0),
                Ok(p) => format!("write it as set bus {bus} volume {}", p / 100.0),
                Err(_) => general.into(),
            },
            _ => general.into(),
        };
        return Err(bad("retired", "the volume action is now the set bus and add bus commands (volume 0 to 1)", fix));
    }
    let screen = |make: fn(String) -> Action| match rest {
        [s] if !s.contains('/') => Ok(make(s.to_string())),
        _ => Err(bad("syntax", format!("{word} needs one screen name"), format!("write it as {word} SCREEN"))),
    };
    let alone = |a: Action| match rest {
        [] => Ok(a),
        _ => Err(bad("syntax", format!("{word} takes nothing after it"), format!("write it as {word} alone"))),
    };
    match word.as_str() {
        "set" | "add" | "play-track" | "stop-track" => command(&word, rest),
        "spawn" | "destroy" | "attach" | "detach" => command(&word, rest),
        "start" | "stop" | "use-camera" | "emit" => command(&word, rest),
        "play-sound" | "stop-sound" => command(&word, rest),
        "show" => screen(Action::Show),
        "hide" => screen(Action::Hide),
        "toggle" => screen(Action::Toggle),
        "back" => alone(Action::Back),
        "pause" => alone(Action::Pause),
        "resume" => alone(Action::Resume),
        "restart" => alone(Action::Restart),
        "quit" => alone(Action::Quit),
        "scene" if !rest.is_empty() => Ok(Action::Scene(rest.join(" "))),
        "scene" => Err(bad("syntax", "scene needs a scene file", "write it as scene FILE.scene")),
        "text-size" => {
            let [n] = rest else {
                return Err(bad("syntax", "text-size needs a percent", "write it as text-size 150, +25 or -25"));
            };
            let relative = n.starts_with('+') || n.starts_with('-');
            let percent: i32 =
                n.parse().map_err(|_| bad("syntax", format!("'{n}' is not a whole number"), "use 150, +25 or -25"))?;
            let (lo, hi) = TEXT_SIZES;
            let ok = if relative { percent.abs() <= hi - lo } else { (lo..=hi).contains(&percent) };
            if !ok {
                let what = format!("text-size {n} is out of range");
                return Err(bad("out_of_range", what, format!("set {lo} to {hi}, or change by at most {}", hi - lo)));
            }
            Ok(Action::TextSize { percent, relative })
        }
        "ui-scale" => {
            let usage = "write it as ui-scale 125, +25 or -25 (percent, 50 to 300)";
            let [n] = rest else { return Err(bad("syntax", "ui-scale needs a percent", usage)) };
            let relative = n.starts_with('+') || n.starts_with('-');
            let percent: i32 = n.parse().map_err(|_| bad("syntax", format!("'{n}' is not a whole number"), usage))?;
            let (lo, hi) = super::UI_SCALES;
            if !(if relative { percent.abs() <= hi - lo } else { (lo..=hi).contains(&percent) }) {
                return Err(bad("out_of_range", format!("ui-scale {n} is out of range"), usage));
            }
            Ok(Action::UiScale { percent, relative })
        }
        "camera" => match rest {
            [name] => Ok(Action::Camera(name.to_string())),
            _ => Err(bad("syntax", "camera needs one camera name", "write it as camera NAME")),
        },
        "sensitivity" => {
            let degrees = match rest {
                [n] => n.parse::<f32>().ok().filter(|v| v.is_finite()),
                _ => None,
            };
            let degrees = degrees.ok_or_else(|| {
                bad("syntax", "sensitivity needs degrees per mouse count", "write it as sensitivity 0.3")
            })?;
            if !(degrees > 0.0 && degrees <= 100.0) {
                return Err(bad(
                    "out_of_range",
                    format!("sensitivity {degrees} is out of range"),
                    "use above 0, up to 100",
                ));
            }
            Ok(Action::Sensitivity(degrees))
        }
        "invert-y" => match rest {
            [on] if on.eq_ignore_ascii_case("on") => Ok(Action::InvertY(true)),
            [off] if off.eq_ignore_ascii_case("off") => Ok(Action::InvertY(false)),
            _ => Err(bad("syntax", "invert-y needs on or off", "write it as invert-y on or invert-y off")),
        },
        other => Err(unknown(format!("unknown action '{other}'"))),
    }
}

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Action::Show(s) => write!(f, "show {s}"),
            Action::Hide(s) => write!(f, "hide {s}"),
            Action::Toggle(s) => write!(f, "toggle {s}"),
            Action::Back => write!(f, "back"),
            Action::Pause => write!(f, "pause"),
            Action::Resume => write!(f, "resume"),
            Action::Restart => write!(f, "restart"),
            Action::Quit => write!(f, "quit"),
            Action::Scene(path) => write!(f, "scene {path}"),
            Action::TextSize { percent, relative: true } => write!(f, "text-size {percent:+}"),
            Action::TextSize { percent, relative: false } => write!(f, "text-size {percent}"),
            Action::UiScale { percent, relative: true } => write!(f, "ui-scale {percent:+}"),
            Action::UiScale { percent, relative: false } => write!(f, "ui-scale {percent}"),
            Action::Camera(name) => write!(f, "camera {name}"),
            Action::Sensitivity(degrees) => write!(f, "sensitivity {degrees}"),
            Action::InvertY(on) => write!(f, "invert-y {}", if *on { "on" } else { "off" }),
            Action::Do(command) => write!(f, "{command}"),
        }
    }
}
