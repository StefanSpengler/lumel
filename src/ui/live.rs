//! Lines that change an element while the game runs: states, live values,
//! transitions and mouse events.
//!
//! - **States**: `hover LINE`, `pressed LINE`, `focused LINE`, `selected
//!   LINE`, `disabled LINE` hold any look, size or text line (`hover color 1
//!   0 0`, `pressed radius 2`, `disabled opacity 0.4`), applied over the
//!   element's own lines while the state holds, in file order. `selected
//!   on|off` and `disabled on|off` set those two (a disabled button can't be
//!   pressed or clicked). Hover covers the element under the mouse and the
//!   ones holding it; pressed, the one the button went down on until it is
//!   let go. Why lines and not a style sheet: every state of an element sits
//!   next to its own lines, `check` reads each with its line number, and any
//!   new property works in a state with no extra code.
//! - **Live values**: any number or on/off line may say `{NAME}` for a word
//!   (`width {bar}`, `opacity {fade}`, `selected {tab_play}`): a script's
//!   named value (`set_value`) fills it in each frame; until it is set, or if
//!   it doesn't read, the line does nothing. `check` reads the line with 1 (or
//!   `on`) in place of each value. Why text substitution: the value goes
//!   through the same reader as a written line, so ranges and errors are the
//!   same and every property is live without a list of live ones.
//! - **Transitions**: `transition SECONDS [linear|in|out|in-out]` blends
//!   every number of the element (sizes, colors, corners, borders, shadows,
//!   opacity, text spacing) when a state starts or ends, counted in the UI's
//!   own fixed steps (60 a second, running while the game is paused), so the
//!   same input gives the same pixels. A state change mid-blend starts the
//!   next blend from the look as it showed then (frozen), so nothing jumps.
//! - **Mouse events**: `on click|double-click|right-click|enter|leave|drag|drop ACTION`
//!   runs an action (several lines run in order) on any element; the step
//!   reports `click PATH`, `drag PATH DX DY` (pixels from where the button
//!   went down) and so on for elements with such a line, so play runs see
//!   them, and scripts too: `on_ui(what, path, data)` hears each at the next
//!   step's start (`ui_run`). `layer N` on a screen keeps it above lower layers
//!   (popups, menus, tooltips over the HUD): drawn later and first to get
//!   the keys and the mouse, whatever order screens were shown in.

use super::build::{Node, Ui};
use super::layout::Values;
use super::props::{bad, Bad};
use super::state::UiState;
use super::{Action, Prop};
use crate::control::object_value::Ease;
use std::sync::{Arc, Mutex};

/// A state an element can be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Hover,
    Pressed,
    Focused,
    Selected,
    Disabled,
}

impl State {
    pub const ALL: [State; 5] = [State::Hover, State::Pressed, State::Focused, State::Selected, State::Disabled];

    pub fn name(self) -> &'static str {
        ["hover", "pressed", "focused", "selected", "disabled"][self as usize]
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// An event an `on` line reacts to: the mouse's, and a text field's change and submit (`field.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Click,
    RightClick,
    Enter,
    Leave,
    Drag,
    Drop,
    Change,
    Submit,
    /// A second click on the same element within [`DOUBLE_STEPS`] (its click runs too).
    DoubleClick,
    /// The focus came to it (keys, the mouse or a script).
    Focus,
}

/// Steps (60 a second) a second click may come after the first to make a
/// double click, unless the element has a `double-click` line.
pub const DOUBLE_STEPS: u64 = 30;

impl Event {
    pub const ALL: [Event; 10] = [
        Event::Click,
        Event::RightClick,
        Event::Enter,
        Event::Leave,
        Event::Drag,
        Event::Drop,
        Event::Change,
        Event::Submit,
        Event::DoubleClick,
        Event::Focus,
    ];

    pub fn name(self) -> &'static str {
        ["click", "right-click", "enter", "leave", "drag", "drop", "change", "submit", "double-click", "focus"]
            [self as usize]
    }
}

/// The lines a state may hold: looks, sizes and text.
const STATEFUL: [&str; 38] = [
    "hidden",
    "file",
    "window",
    "anchor",
    "width",
    "height",
    "min-width",
    "min-height",
    "padding",
    "gap",
    "align",
    "grow",
    "color",
    "focus-color",
    "hint-color",
    "text-color",
    "size",
    "label",
    "line-height",
    "letter-spacing",
    "wrap",
    "max-lines",
    "ellipsis",
    "radius",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "shadow",
    "inner-shadow",
    "line",
    "opacity",
    "clip",
    "fit",
    "tint",
    "slice",
    "layout",
];

/// Whether a script may set line `keyword` on an element (`set_ui`): the
/// lines a state may hold, which change an element while it shows.
pub fn settable(keyword: &str) -> bool {
    STATEFUL.contains(&keyword)
}

/// The line `keyword ARGS` a script sets on an element, read as a .ui file's
/// line is (`quoted`: a label's text).
pub fn script_line(keyword: &str, args: &[String], quoted: Option<&str>) -> Result<Prop, String> {
    if !settable(keyword) {
        let hint = crate::script::did_you_mean(keyword, STATEFUL);
        return Err(format!("a UI element has no line {keyword}{hint} that changes while it shows"));
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    super::props::property(keyword, &words, quoted).map_err(|(_, what, fix)| format!("{what} ({fix})"))
}

/// How the dynamic lines are written, for error messages.
pub(super) fn usage(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "hover" | "pressed" | "focused" => "hover LINE, like hover color 1 0 0 (a look, size or text line)",
        "selected" | "disabled" => "selected on|off, or selected LINE like selected color 1 0 0",
        "transition" => "transition SECONDS [linear|in|out|in-out] (0 to 60 seconds)",
        "on" => "on click|double-click|right-click|enter|leave|drag|drop ACTION",
        "layer" => "layer N (-100 to 100; higher layers draw above and get the mouse first)",
        _ => return None,
    })
}

fn wrong(keyword: &str) -> Bad {
    let how = usage(keyword).unwrap_or("the keyword alone");
    bad("syntax", format!("this {keyword} line doesn't read"), format!("write it as {how}"))
}

/// The `{NAME}` words of a line filled with `with`, or `None` if a brace isn't closed.
fn fill(args: &[&str], with: &dyn Fn(&str) -> Option<String>) -> Option<Vec<String>> {
    args.iter()
        .map(|a| match a.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
            Some(name) if !name.is_empty() && !name.contains(['{', '}']) => with(name),
            _ if a.contains(['{', '}']) => None,
            _ => Some(a.to_string()),
        })
        .collect()
}

/// A line read with `word` for each value: how `check` reads a live line.
/// A repeat's template line may say `{index}` inside a value's name (`{kinds.{index}}`:
/// item K of another list); it is read as row 1.
fn sample(keyword: &str, args: &[String], word: &str) -> Result<Prop, Bad> {
    let args: Vec<String> = args.iter().map(|a| a.replace("{index}", "1")).collect();
    let filled = fill(&args.iter().map(String::as_str).collect::<Vec<_>>(), &|_| Some(word.into()));
    let filled = filled.ok_or_else(|| wrong_value(keyword))?;
    let words: Vec<&str> = filled.iter().flat_map(|w| w.split_whitespace()).collect();
    super::props::property(keyword, &words, None)
}

fn wrong_value(keyword: &str) -> Bad {
    bad(
        "syntax",
        format!("a value in this {keyword} line doesn't read"),
        "write a whole word as {NAME}, like width {bar}",
    )
}

/// A live line read as written now (1, then `on`, for each value).
pub(super) fn sample_of(keyword: &str, args: &[String]) -> Result<Prop, Bad> {
    // A color's value is three words (`color {tint}`), a line's ends four (`line {ends} 2 1 1 1`),
    // or its ends and width five (`line {piece} 1 1 1`).
    sample(keyword, args, "1")
        .or_else(|e| sample(keyword, args, "on").map_err(|_| e))
        .or_else(|e| sample(keyword, args, "1 1 1").map_err(|_| e))
        .or_else(|e| sample(keyword, args, "1 1 1 1").map_err(|_| e))
        .or_else(|e| sample(keyword, args, "1 1 1 1 1").map_err(|_| e))
}

/// The dynamic lines, read before any other: `None` when `keyword` is not one.
pub(super) fn prop(keyword: &str, args: &[&str], quoted: Option<&str>) -> Option<Result<Prop, Bad>> {
    let state = State::ALL.into_iter().find(|s| s.name() == keyword);
    let on_off = |w: &str| w.eq_ignore_ascii_case("on") || w.eq_ignore_ascii_case("off");
    Some(match (state, keyword, args) {
        // `selected {picked} = 3`: on while the two read the same (as numbers if both are);
        // `!=` while they differ. `hidden` reads the same way.
        (_, "selected" | "disabled" | "hidden", [a, op @ ("=" | "!="), b]) => {
            if a.contains('{') || b.contains('{') {
                live(keyword, args)
            } else {
                let same = match (a.parse::<f64>(), b.parse::<f64>()) {
                    (Ok(x), Ok(y)) => x == y,
                    _ => a == b,
                };
                let on = same == (*op == "=");
                Ok(match keyword {
                    "selected" => Prop::Selected(on),
                    "disabled" => Prop::Disabled(on),
                    _ => Prop::Hidden(on),
                })
            }
        }
        (Some(State::Selected | State::Disabled), _, [w]) if on_off(w) || w.starts_with('{') => {
            if w.starts_with('{') {
                live(keyword, args)
            } else {
                let on = w.eq_ignore_ascii_case("on");
                Ok(if keyword == "selected" { Prop::Selected(on) } else { Prop::Disabled(on) })
            }
        }
        (Some(state), _, [inner, rest @ ..]) => {
            let inner = inner.to_ascii_lowercase();
            if !STATEFUL.contains(&inner.as_str()) {
                let what = format!("a {keyword} line can't change {inner}");
                return Some(Err(bad("not_stateful", what, format!("use one of: {}", STATEFUL.join(", ")))));
            }
            super::props::property(&inner, rest, quoted).map(|p| Prop::When(state, Box::new(p)))
        }
        (Some(_), _, []) => Err(wrong(keyword)),
        (None, "transition", [s, ease @ ..]) => {
            let seconds = s.parse::<f32>().ok().filter(|v| (0.0..=60.0).contains(v));
            let ease = match ease {
                [] => Some(Ease::Linear),
                [e] => Ease::from_name(e),
                _ => None,
            };
            match (seconds, ease) {
                (Some(s), Some(e)) => Ok(Prop::Transition(s, e)),
                _ => Err(wrong(keyword)),
            }
        }
        (None, "on", [event, action @ ..]) => match Event::ALL.into_iter().find(|e| e.name() == *event) {
            Some(e) if !action.is_empty() => super::props::action(action).map(|a| Prop::On(e, a)),
            _ => Err(wrong(keyword)),
        },
        (None, "layer", [n]) => match n.parse::<f32>().ok().filter(|v| (-100.0..=100.0).contains(v)) {
            Some(v) => Ok(Prop::Layer(v.round())),
            None => Err(wrong(keyword)),
        },
        (None, "transition" | "on" | "layer", _) => Err(wrong(keyword)),
        _ if args.iter().any(|a| a.contains('{')) && STATEFUL.contains(&keyword) && keyword != "label" => {
            live(keyword, args)
        }
        _ => return None,
    })
}

fn live(keyword: &str, args: &[&str]) -> Result<Prop, Bad> {
    let word = Prop::KEYWORDS.iter().copied().find(|k| *k == keyword).ok_or_else(|| wrong(keyword))?;
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    sample_of(word, &args)?;
    Ok(Prop::Live(word, args))
}

/// A live line with the named values now, or `None` until they read.
fn resolve(keyword: &str, args: &[String], values: &Values) -> Option<Prop> {
    let value = |name: &str| values.text(name).map(str::to_string);
    let words = fill(&args.iter().map(String::as_str).collect::<Vec<_>>(), &value)?;
    let read = |words: &[String]| {
        super::props::property(keyword, &words.iter().map(String::as_str).collect::<Vec<_>>(), None).ok()
    };
    // A value of several words stands for them all (`color {tint}` with tint "1 0.5 0").
    let split = || -> Vec<String> { words.iter().flat_map(|w| w.split_whitespace()).map(String::from).collect() };
    read(&words).or_else(|| words.iter().any(|w| w.contains(' ')).then(|| read(&split())).flatten()).or_else(|| {
        // A number standing for on (not 0) or off, as scripts set flags.
        let flags: Vec<String> = words
            .iter()
            .map(|w| match w.parse::<f32>() {
                Ok(v) => (if v != 0.0 { "on" } else { "off" }).to_string(),
                Err(_) => w.clone(),
            })
            .collect();
        read(&flags)
    })
}

/// Puts one line onto `node`, over what it had.
pub(super) fn apply(node: &mut Node, p: &Prop, values: &Values) {
    match p {
        Prop::Width(v) => (node.width, node.percent[0]) = (Some(*v), None),
        Prop::Height(v) => (node.height, node.percent[1]) = (Some(*v), None),
        Prop::Percent(axis, v) => node.percent[*axis] = Some(*v),
        Prop::MinWidth(v) => node.min[0] = *v,
        Prop::MinHeight(v) => node.min[1] = *v,
        Prop::Padding(v) => node.padding = *v,
        Prop::Gap(v) => node.gap = *v,
        Prop::Align(a) => node.align = Some(*a),
        Prop::Grow(v) => node.grow = *v,
        Prop::Layout(d) => node.layout = *d,
        Prop::Color(c) => node.color = Some(*c),
        Prop::FocusColor(c) => node.focus_color = Some(*c),
        Prop::HintColor(c) => node.hint_color = Some(*c),
        Prop::TextColor(c) => node.text_color = Some(*c),
        Prop::Size(v) => node.size = *v,
        Prop::Label(l) => node.label = Some(super::props::characters(l)),
        Prop::LineHeight(v) => node.line_height = Some(*v),
        Prop::LetterSpacing(v) => node.letter_spacing = *v,
        Prop::Wrap(on) => node.wrap = *on,
        Prop::MaxLines(v) => node.max_lines = Some(*v as u32),
        Prop::Ellipsis(on) => node.ellipsis = *on,
        Prop::Selected(on) => node.selected = *on,
        Prop::Disabled(on) => node.disabled = *on,
        Prop::Hidden(on) => node.hidden = *on,
        Prop::Window(w) => node.window = Some(*w),
        Prop::File(f) => node.live_file = Some(f.clone()),
        Prop::Anchor { point, x, y } => node.anchor = (*point, *x, *y),
        Prop::Live(k, args) => {
            if let Some(p) = resolve(k, args, values) {
                apply(node, &p, values);
            }
        }
        other => node.look.apply(other),
    }
}

/// Whether `node` changes while running: it has live, state or transition lines.
pub fn moves(node: &Node) -> bool {
    !node.live.is_empty() || !node.when.is_empty()
}

/// The state bits of node `i` now (its live `selected` and `disabled` from `base`).
fn bits(ui: &Ui, state: &UiState, i: usize, base: &Node) -> u8 {
    let holds = |at: Option<usize>| {
        let mut at = at;
        while let Some(n) = at {
            if n == i {
                return true;
            }
            at = ui.nodes[n].parent;
        }
        false
    };
    let mut out = 0;
    if holds(state.under) {
        out |= State::Hover.bit();
    }
    if holds(state.down.map(|d| d.0)) {
        out |= State::Pressed.bit();
    }
    if state.focus.get(ui.nodes[i].screen).copied().flatten() == Some(i) {
        out |= State::Focused.bit();
    }
    if base.selected {
        out |= State::Selected.bit();
    }
    if base.disabled {
        out |= State::Disabled.bit();
    }
    out
}

/// Node `i` with its live lines filled in, then the lines of the states in `bits`.
fn with_states(ui: &Ui, i: usize, bits: u8, values: &Values) -> Arc<Node> {
    let lines = || ui.nodes[i].when.iter().filter(|(s, _)| bits & s.bit() != 0).map(|(_, p)| p);
    let key = format!("{bits}\u{1f}{}", filled(lines(), values));
    let base = live_only(ui, i, values);
    let mut made = ui.looks.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Some(m)) = made.get(i) {
        if Arc::ptr_eq(&m.base, &base) && m.shown.as_ref().is_some_and(|s| s.0 == key) {
            return m.shown.as_ref().unwrap().1.clone();
        }
    }
    let mut node = (*base).clone();
    for p in lines() {
        apply(&mut node, p, values);
    }
    let node = Arc::new(node);
    if let Some(Some(m)) = made.get_mut(i) {
        if Arc::ptr_eq(&m.base, &base) {
            m.shown = Some((key, node.clone()));
        }
    }
    node
}

/// Node `i` with its live lines filled in.
fn live_only(ui: &Ui, i: usize, values: &Values) -> Arc<Node> {
    let key = filled(ui.nodes[i].live.iter(), values);
    let mut made = ui.looks.0.lock().unwrap_or_else(|e| e.into_inner());
    if made.len() != ui.nodes.len() {
        *made = vec![None; ui.nodes.len()];
    }
    if let Some(m) = made[i].as_ref().filter(|m| m.key == key) {
        return m.base.clone();
    }
    let mut node = ui.nodes[i].clone();
    for p in &ui.nodes[i].live {
        apply(&mut node, p, values);
    }
    let base = Arc::new(node);
    made[i] = Some(Made { key, base: base.clone(), shown: None });
    base
}

/// The values the live lines among `lines` read now, in order: a line's look is a
/// matter of these alone, so equal texts mean the same look.
fn filled<'a>(lines: impl Iterator<Item = &'a Prop>, values: &Values) -> String {
    let mut out = String::new();
    for p in lines {
        if let Prop::Live(_, args) = p {
            for a in args {
                if let Some(name) = a.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
                    // A missing value reads differently from any text (`\u{0}` is in no value).
                    out.push_str(values.text(name).unwrap_or("\u{0}"));
                }
                out.push('\u{1f}');
            }
        }
    }
    out
}

/// One moving node as last worked out: the values its live lines read, the node
/// with them, and the same with its states' lines (the values those read, too).
#[derive(Clone)]
struct Made {
    key: String,
    base: Arc<Node>,
    shown: Option<(String, Arc<Node>)>,
}

/// Each node's look as last worked out, so the UI laid out several times a frame
/// reads and applies its live lines only when the values they read change. Each
/// [`Ui`] has its own; a copy starts empty.
#[derive(Default)]
pub struct Looks(Mutex<Vec<Option<Made>>>);

impl Clone for Looks {
    fn clone(&self) -> Looks {
        Looks::default()
    }
}

impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Looks")
    }
}

/// The state bits of every moving node now (0 for the others).
pub fn all_bits(ui: &Ui, state: &UiState, values: &Values) -> Vec<u8> {
    (0..ui.nodes.len())
        .map(|i| match moves(&ui.nodes[i]) {
            true => bits(ui, state, i, &live_only(ui, i, values)),
            false => 0,
        })
        .collect()
}

/// How strong an empty field's hint (its `label`) is drawn, of its text color.
pub const PLACEHOLDER: f32 = 0.6;

/// Every node as it is now, `None` for one that is exactly as written (most:
/// a UI without these lines costs nothing more).
pub fn nodes(ui: &Ui, state: &UiState, values: &Values) -> Vec<Option<Arc<Node>>> {
    // A repeat's rows past the end of its list don't show, nor does anything inside a hidden
    // element or a screen not shown: their lines aren't worked out (layout never reaches them).
    let mut unused = vec![false; ui.nodes.len()];
    let mut hidden = vec![false; ui.nodes.len()];
    (0..ui.nodes.len())
        .map(|i| {
            let node = &ui.nodes[i];
            let past = node.row.as_ref().is_some_and(|(list, k)| super::repeat::count(values, list) < *k);
            let off = node.parent.is_none() && !state.stack.contains(&node.screen);
            unused[i] = past || off || node.parent.is_some_and(|p| unused[p] || hidden[p]);
            if unused[i] {
                return None;
            }
            let now = node_now(ui, state, i, values);
            hidden[i] = now.as_deref().unwrap_or(node).hidden;
            now
        })
        .collect()
}

/// Node `i` with its states, live values and field text, if any of them change it.
fn node_now(ui: &Ui, state: &UiState, i: usize, values: &Values) -> Option<Arc<Node>> {
    let node = &ui.nodes[i];
    let mut now = moves(node).then(|| shown(ui, state, i, values));
    // Lines scripts set (`set_ui`), over the element's own and its states'.
    if state.lines.iter().any(|l| l.0 == i) {
        let mut set = now.map_or_else(|| node.clone(), |n| (*n).clone());
        for (_, keyword, args, quoted) in state.lines.iter().filter(|l| l.0 == i) {
            if let Ok(p) = script_line(keyword, args, quoted.as_deref()) {
                apply(&mut set, &p, values);
            }
        }
        now = Some(Arc::new(set));
    }
    if node.edit.is_some() {
        // A field shows its value, or what is being typed into it.
        let mut field = now.map_or_else(|| node.clone(), |n| (*n).clone());
        let text = super::field::shown_text(ui, state, i, values);
        let editing = state.fields.iter().any(|(n, _)| *n == i);
        if text.is_empty() && !editing && field.label.is_some() {
            // An empty field shows its label as a hint, fainter.
            match (field.hint_color, &mut field.text_color) {
                (Some(h), c) => *c = Some(h),
                (None, Some(c)) => c[3] *= PLACEHOLDER,
                (None, None) => {}
            }
            field.font = field.hint_font.or(field.font);
            // The hint reads values like any label (what is typed is shown as it is).
            field.label = field.label.map(|l| super::layout::fill(&l, values, state.text_size));
        } else {
            field.label = Some(text);
        }
        now = Some(Arc::new(field));
    }
    now
}

/// Node `i` as it shows now: blending from its blend's frozen look to the
/// states it blends to, or in its states.
fn shown(ui: &Ui, state: &UiState, i: usize, values: &Values) -> Arc<Node> {
    let blend = ui.nodes[i].transition.and_then(|(seconds, ease)| {
        let b = state.blends.iter().find(|b| b.node == i)?;
        let total = (seconds * crate::control::STEPS_PER_SECOND as f32).round().max(1.0);
        let u = (state.steps.saturating_sub(b.start) as f32 / total).min(1.0);
        Some((b, ease.apply(u)))
    });
    match blend {
        Some((b, t)) if t < 1.0 => Arc::new(mix(&b.from.0, &with_states(ui, i, b.to, values), t)),
        Some((b, _)) => with_states(ui, i, b.to, values),
        None => with_states(ui, i, bits(ui, state, i, &live_only(ui, i, values)), values),
    }
}

/// A transition under way: node, the look it starts from (frozen as it
/// showed when its states changed, so a change mid-blend never jumps), the
/// states it blends to, and the UI step it started on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blend {
    pub node: usize,
    pub from: Frozen,
    pub to: u8,
    pub start: u64,
}

/// A look kept for a blend (compared by its values).
#[derive(Clone, Debug, PartialEq)]
pub struct Frozen(pub Box<Node>);

impl Eq for Frozen {}

/// Starts a transition for every node whose states changed this step.
pub fn step_blends(ui: &Ui, state: &mut UiState, values: &Values) {
    let bits = all_bits(ui, state, values);
    for (i, node) in ui.nodes.iter().enumerate() {
        if node.transition.is_none() || !moves(node) {
            continue;
        }
        let at = state.blends.iter().position(|b| b.node == i);
        if at.is_some_and(|k| state.blends[k].to == bits[i]) {
            continue;
        }
        // Where it shows now (none yet: already in its states, nothing to blend).
        let from: Arc<Node> = match at {
            Some(_) => shown(ui, state, i, values),
            None => with_states(ui, i, bits[i], values),
        };
        let from = Frozen(Box::new((*from).clone()));
        let blend = Blend { node: i, from, to: bits[i], start: state.steps };
        match at {
            Some(k) => state.blends[k] = blend,
            None => state.blends.push(blend),
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|k| lerp(a[k], b[k], t))
}

fn lerp_opt(a: Option<f32>, b: Option<f32>, t: f32) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(lerp(a, b, t)),
        _ => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

fn lerp_color(a: Option<[f32; 4]>, b: Option<[f32; 4]>, t: f32) -> Option<[f32; 4]> {
    match (a, b) {
        (Some(a), Some(b)) => Some(lerp4(a, b, t)),
        // From or to nothing: the same color fading in or out.
        (Some(a), None) => Some([a[0], a[1], a[2], a[3] * (1.0 - t)]),
        (None, Some(b)) => Some([b[0], b[1], b[2], b[3] * t]),
        (None, None) => None,
    }
}

fn lerp_shadow(a: Option<super::look::Shadow>, b: Option<super::look::Shadow>, t: f32) -> Option<super::look::Shadow> {
    use super::look::Shadow;
    let clear = |s: Shadow| Shadow { color: [s.color[0], s.color[1], s.color[2], 0.0], ..s };
    let (a, b) = match (a, b) {
        (None, None) => return None,
        (Some(a), None) => (a, clear(a)),
        (None, Some(b)) => (clear(b), b),
        (Some(a), Some(b)) => (a, b),
    };
    Some(Shadow {
        x: lerp(a.x, b.x, t),
        y: lerp(a.y, b.y, t),
        blur: lerp(a.blur, b.blur, t),
        spread: lerp(a.spread, b.spread, t),
        color: lerp4(a.color, b.color, t),
    })
}

/// `a` blended `t` of the way to `b`: every number; words (labels, fonts,
/// layout) switch half way.
fn mix(a: &Node, b: &Node, t: f32) -> Node {
    let mut out = if t < 0.5 { a.clone() } else { b.clone() };
    out.width = lerp_opt(a.width, b.width, t);
    out.height = lerp_opt(a.height, b.height, t);
    out.min = [lerp(a.min[0], b.min[0], t), lerp(a.min[1], b.min[1], t)];
    out.padding = lerp4(a.padding, b.padding, t);
    out.gap = lerp(a.gap, b.gap, t);
    out.grow = lerp(a.grow, b.grow, t);
    out.color = lerp_color(a.color, b.color, t);
    out.focus_color = lerp_color(a.focus_color, b.focus_color, t);
    out.text_color = lerp_color(a.text_color, b.text_color, t);
    out.size = lerp(a.size, b.size, t);
    out.line_height = lerp_opt(a.line_height, b.line_height, t);
    out.letter_spacing = lerp(a.letter_spacing, b.letter_spacing, t);
    let (la, lb, lo) = (&a.look, &b.look, &mut out.look);
    lo.radius = lerp4(la.radius, lb.radius, t);
    for k in 0..4 {
        let (wa, ca) = la.border[k];
        let (wb, cb) = lb.border[k];
        lo.border[k] = (lerp(wa, wb, t), lerp4(ca, cb, t));
    }
    lo.shadow = lerp_shadow(la.shadow, lb.shadow, t);
    lo.inner_shadow = lerp_shadow(la.inner_shadow, lb.inner_shadow, t);
    lo.opacity = lerp(la.opacity, lb.opacity, t);
    lo.tint = lerp4(la.tint, lb.tint, t);
    out
}

/// What a step's mouse did to the elements under it: hover moves, enter and
/// leave, clicks, drags and drops, with the `on` lines they run.
pub(super) fn mouse(
    ui: &Ui,
    state: &mut UiState,
    input: &crate::control::Input,
    laid: &[super::Laid],
    out: &mut Vec<(usize, Event, String)>,
) {
    use crate::control::UiKey;
    let before = state.pointer;
    if let Some(at) = input.pointer {
        state.pointer = Some(at);
    }
    let under = state.pointer.and_then(|at| top_under(ui, state, laid, at));
    let pressed = input.is_ui_pressed(UiKey::Click) || input.is_ui_pressed(UiKey::RightClick);
    state.resting = match under {
        Some(_) if under == state.under && !pressed => state.resting.saturating_add(1),
        _ => 0,
    };
    if input.wheel != 0 {
        if let Some(u) = under {
            scroll_by(ui, state, laid, u, -(input.wheel as f32) * WHEEL_PIXELS, None);
        }
    }
    if under != state.under {
        let chain = |from: Option<usize>| {
            let mut v = Vec::new();
            let mut at = from;
            while let Some(n) = at {
                v.push(n);
                at = ui.nodes[n].parent;
            }
            v
        };
        let (old, new) = (chain(state.under), chain(under));
        for &n in old.iter().filter(|n| !new.contains(n)) {
            out.push((n, Event::Leave, String::new()));
        }
        for &n in new.iter().rev().filter(|n| !old.contains(n)) {
            out.push((n, Event::Enter, String::new()));
        }
        state.under = under;
    }
    let target = |event: Event| {
        let mut at = under;
        while let Some(n) = at {
            if ui.nodes[n].on.iter().any(|(e, _)| *e == event) {
                return Some(n);
            }
            at = ui.nodes[n].parent;
        }
        None
    };
    if input.is_ui_pressed(UiKey::Click) {
        if let (Some(u), Some(at)) = (under, state.pointer) {
            state.down = Some((u, at, false));
        }
        if let Some(n) = target(Event::Click) {
            out.push((n, Event::Click, String::new()));
        }
        let twice = target(Event::DoubleClick);
        let again = matches!(state.last_click, Some((k, at)) if Some(k) == twice && state.steps <= at + ui.nodes[k].double_click);
        match (twice, again) {
            (Some(n), true) => {
                out.push((n, Event::DoubleClick, String::new()));
                state.last_click = None;
            }
            _ => state.last_click = twice.map(|n| (n, state.steps)),
        }
    }
    if input.is_ui_pressed(UiKey::RightClick) {
        if let Some(n) = target(Event::RightClick) {
            out.push((n, Event::RightClick, String::new()));
        }
    }
    let Some((n, from, dragged)) = state.down else { return };
    let distance = |at: [i16; 2]| format!("{} {}", at[0] as i32 - from[0] as i32, at[1] as i32 - from[1] as i32);
    let on_drag = |event: Event| {
        let mut at = Some(n);
        while let Some(k) = at {
            if ui.nodes[k].on.iter().any(|(e, _)| *e == event) {
                return Some(k);
            }
            at = ui.nodes[k].parent;
        }
        None
    };
    // The mouse moved this step with the button down: a drag (once it left where it went down).
    if let Some(at) = input.pointer.filter(|&at| at != from || dragged) {
        state.down = Some((n, from, true));
        match on_drag(Event::Drag) {
            Some(k) => out.push((k, Event::Drag, distance(at))),
            // No drag line: the drag scrolls what holds it, following the mouse.
            None => {
                let last = before.unwrap_or(from);
                let moved = [at[0] as f32 - last[0] as f32, at[1] as f32 - last[1] as f32];
                scroll_by(ui, state, laid, n, 0.0, Some(moved));
            }
        }
    }
    if input.is_ui_pressed(UiKey::Release) {
        if let (Some(k), Some(true), Some(at)) = (on_drag(Event::Drop), state.down.map(|d| d.2), state.pointer) {
            out.push((k, Event::Drop, distance(at)));
        }
        state.down = None;
    }
}

/// 1920x1080 pixels one wheel notch scrolls.
pub const WHEEL_PIXELS: f32 = 48.0;

/// The first scrolling element holding `n` (or `n`) that can scroll.
fn scroller(ui: &Ui, laid: &[super::Laid], n: usize) -> Option<usize> {
    let mut at = Some(n);
    while let Some(k) = at {
        if ui.nodes[k].scroll && laid[k].scroll_max > 0.0 {
            return Some(k);
        }
        at = ui.nodes[k].parent;
    }
    None
}

/// Scrolls what holds `n` by `pixels` (1920x1080), or against a drag of
/// `moved` picture pixels along its layout, kept within its range.
fn scroll_by(ui: &Ui, state: &mut UiState, laid: &[super::Laid], n: usize, pixels: f32, moved: Option<[f32; 2]>) {
    let Some(k) = scroller(ui, laid, n) else { return };
    let column = ui.nodes[k].layout != super::Direction::Row;
    let by = match moved {
        Some(m) => -(if column { m[1] } else { m[0] }) / laid[k].scale,
        None => pixels,
    };
    set_scroll(state, k, laid[k].scrolled + by, laid[k].scroll_max);
}

/// Sets how far `k` is scrolled, kept from 0 to `max`.
pub(super) fn set_scroll(state: &mut UiState, k: usize, to: f32, max: f32) {
    let to = to.clamp(0.0, max).round() as i32;
    match state.scroll.iter_mut().find(|s| s.0 == k) {
        Some(s) => s.1 = to,
        None => state.scroll.push((k, to)),
    }
}

/// Scrolls every element holding `n` so that `n` is in view.
pub(super) fn reveal(ui: &Ui, state: &mut UiState, laid: &[super::Laid], n: usize) {
    let mut at = ui.nodes[n].parent;
    while let Some(k) = at {
        if ui.nodes[k].scroll && laid[k].scroll_max > 0.0 {
            let column = ui.nodes[k].layout != super::Direction::Row;
            let (a, b) = if column { (1, 3) } else { (0, 2) };
            let (view, item) = (laid[k].rect, laid[n].rect);
            let f = laid[k].scale;
            let by = if item[a] < view[a] {
                (item[a] - view[a]) as f32 / f
            } else if item[b] > view[b] {
                ((item[b] - view[b]) as f32 / f).min((item[a] - view[a]) as f32 / f)
            } else {
                0.0
            };
            if by != 0.0 {
                set_scroll(state, k, laid[k].scrolled + by, laid[k].scroll_max);
            }
        }
        at = ui.nodes[k].parent;
    }
}

/// The deepest element under `at` on the top shown screen that has one there.
fn top_under(ui: &Ui, state: &UiState, laid: &[super::Laid], at: [i16; 2]) -> Option<usize> {
    let inside = |i: usize| {
        let [x0, y0, x1, y1] = laid[i].rect;
        laid[i].visible && (x0..x1).contains(&(at[0] as i32)) && (y0..y1).contains(&(at[1] as i32))
    };
    for &s in state.stack.iter().rev() {
        let root = ui.screens[s];
        if !inside(root) {
            continue;
        }
        let mut at = root;
        // Later children draw on top: the last one under the point wins.
        while let Some(&c) = ui.nodes[at].children.iter().rev().find(|&&c| inside(c)) {
            at = c;
        }
        return Some(at);
    }
    None
}

/// Whether node `i` is disabled now.
pub fn disabled(ui: &Ui, i: usize, values: &Values) -> bool {
    match ui.nodes[i].live.is_empty() {
        true => ui.nodes[i].disabled,
        false => live_only(ui, i, values).disabled,
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;

/// The words after the keyword of a dynamic line, or `None` for another line.
pub(super) fn text(p: &Prop) -> Option<String> {
    let on = |b: &bool| if *b { "on" } else { "off" }.to_string();
    Some(match p {
        Prop::When(_, inner) => super::write::prop_text(inner),
        Prop::Live(_, args) => args.join(" "),
        Prop::Selected(b) | Prop::Disabled(b) => on(b),
        Prop::Transition(s, Ease::Linear) => format!("{s}"),
        Prop::Transition(s, e) => format!("{s} {}", e.name()),
        Prop::On(e, a) => format!("{} {a}", e.name()),
        Prop::Layer(v) => format!("{v}"),
        _ => return None,
    })
}

/// The action lines `event` runs on node `i`.
pub fn actions(ui: &Ui, i: usize, event: Event) -> impl Iterator<Item = &Action> {
    ui.nodes[i].on.iter().filter(move |(e, _)| *e == event).map(|(_, a)| a)
}
